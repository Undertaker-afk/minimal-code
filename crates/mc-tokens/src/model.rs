//! Model registry and pricing.
//!
//! The registry is loaded from TOML (PLAN.md §9.6). It is the single source of
//! truth for context windows, pricing, tokenizer selection and per-model routing
//! knobs. Code must not hardcode model prices.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::sync::Arc;

use mc_settings::{RetryPolicy, RetryPolicyOverrides};
use serde::{Deserialize, Serialize};

use crate::error::{Result, TokenError};
use crate::tokenizer::{ClaudeEstimator, TiktokenEncoding, TiktokenTokenizer, Tokenizer};

/// Per-million-token price in USD.
pub type PricePerMillionTokens = f64;

/// Model pricing in USD per million tokens.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ModelPrice {
    /// Normal input tokens.
    pub input: PricePerMillionTokens,
    /// Generated output tokens.
    pub output: PricePerMillionTokens,
    /// Cache write tokens.
    pub cache_write: PricePerMillionTokens,
    /// Cache read tokens.
    pub cache_read: PricePerMillionTokens,
}

impl ModelPrice {
    /// Cost in USD for a usage breakdown.
    pub fn cost_usd(&self, usage: &crate::ledger::Usage) -> f64 {
        usd(usage.input, self.input)
            + usd(usage.cache_write, self.cache_write)
            + usd(usage.cache_read, self.cache_read)
            + usd(usage.output, self.output)
    }
}

fn usd(tokens: u32, price_per_mtok: PricePerMillionTokens) -> f64 {
    (tokens as f64) * price_per_mtok / 1_000_000.0
}

/// Tokenizer selection for a model.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TokenizerKind {
    /// Exact local tiktoken encoding.
    Tiktoken(TiktokenEncoding),
    /// Claude estimator calibrated from o200k counts.
    Claude,
}

impl TokenizerKind {
    /// Parse a registry tokenizer string.
    pub fn parse(s: &str) -> Result<Self> {
        let raw = s.trim().to_ascii_lowercase();
        if raw == "claude" {
            return Ok(Self::Claude);
        }
        if let Some(enc) = TiktokenEncoding::parse(&raw) {
            return Ok(Self::Tiktoken(enc));
        }
        Err(TokenError::UnsupportedTokenizer(s.to_owned()))
    }

    /// Canonical name used in ledgers/config.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Tiktoken(TiktokenEncoding::O200kBase) => "o200k_base",
            Self::Tiktoken(TiktokenEncoding::Cl100kBase) => "cl100k_base",
            Self::Claude => "claude",
        }
    }

    /// Builds the tokenizer a configured model uses, shared behind an `Arc`.
    pub fn build(&self) -> Result<Arc<dyn Tokenizer>> {
        match self {
            Self::Tiktoken(enc) => Ok(Arc::new(TiktokenTokenizer::new(*enc)?)),
            Self::Claude => Ok(Arc::new(ClaudeEstimator::new()?)),
        }
    }
}

/// A model entry from `models.toml`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ModelSpec {
    /// Provider identifier, e.g. `anthropic`, `openai`, `tnt-flo`.
    pub provider: String,
    /// Maximum context window in tokens.
    #[serde(default)]
    pub context: Option<u32>,
    /// Maximum output tokens.
    #[serde(default)]
    pub max_output: Option<u32>,
    /// Pricing; optional because some proxies/models may omit it.
    #[serde(default)]
    pub price: Option<ModelPrice>,
    /// Tokenizer selection; defaults to o200k estimator if missing.
    #[serde(default = "default_tokenizer")]
    pub tokenizer: String,
    /// Default edit format name.
    #[serde(default)]
    pub edit_format: Option<String>,
    /// Prompt variant name.
    #[serde(default)]
    pub prompt_variant: Option<String>,
    /// Whether provider supports freeform/custom tools.
    #[serde(default)]
    pub freeform_tools: Option<bool>,
    /// Whether eager input streaming should be enabled.
    #[serde(default)]
    pub eager_input_streaming: Option<bool>,
    /// Default reasoning/thinking effort.
    #[serde(default)]
    pub effort: Option<String>,
    /// Default read window in lines.
    #[serde(default)]
    pub read_window: Option<u32>,
    /// Default summary threshold in lines.
    #[serde(default)]
    pub summary_min_lines: Option<u32>,
    /// Provider/model quirks.
    #[serde(default)]
    pub quirks: Vec<String>,
}

fn default_tokenizer() -> String {
    "o200k_base".to_owned()
}

impl ModelSpec {
    /// Parses the configured tokenizer.
    pub fn tokenizer_kind(&self) -> Result<TokenizerKind> {
        TokenizerKind::parse(&self.tokenizer)
    }
}

/// Endpoint and credentials for one provider id, from a `[providers."<id>"]` table.
///
/// The key is never serialized and never shown by `Debug`.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ProviderEntry {
    /// Base URL, e.g. `https://host/v1`.
    #[serde(default)]
    pub base_url: Option<String>,
    /// API key in plain text. Keep it in a git-ignored file such as `models.local.toml`.
    #[serde(default, skip_serializing)]
    pub api_key: Option<String>,
    /// Whether this endpoint sends an API key. Missing values retain the historical keyed behavior.
    #[serde(default)]
    pub auth: Option<ProviderAuth>,
    /// Optional per-provider retry fields, applied over the global settings policy.
    #[serde(default)]
    pub retry: Option<RetryPolicyOverrides>,
}

/// Provider authentication policy.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderAuth {
    #[default]
    Key,
    None,
}

impl std::fmt::Debug for ProviderEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProviderEntry")
            .field("base_url", &self.base_url)
            .field("api_key", &self.api_key.as_ref().map(|_| "<redacted>"))
            .field("auth", &self.auth)
            .finish()
    }
}

/// TOML registry root.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ModelRegistry {
    /// Models keyed by registry id.
    #[serde(default)]
    pub models: BTreeMap<String, ModelSpec>,
    /// Provider endpoints and keys keyed by provider id (the `provider` field of a model).
    #[serde(default)]
    pub providers: BTreeMap<String, ProviderEntry>,
}

impl ModelRegistry {
    /// Loads a registry from a TOML file.
    pub fn load(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let text = fs::read_to_string(path).map_err(|e| TokenError::io(path, e))?;
        Self::from_toml_str(&text)
    }

    /// Overlays `other`: its models replace same-id models, and its provider fields fill or replace ours.
    pub fn merge(&mut self, other: ModelRegistry) {
        self.models.extend(other.models);
        for (id, entry) in other.providers {
            let slot = self.providers.entry(id).or_default();
            if entry.base_url.is_some() {
                slot.base_url = entry.base_url;
            }
            if entry.api_key.is_some() {
                slot.api_key = entry.api_key;
            }
            if entry.auth.is_some() {
                slot.auth = entry.auth;
            }
            if let Some(retry) = entry.retry {
                slot.retry
                    .get_or_insert_with(RetryPolicyOverrides::default)
                    .merge(retry);
            }
        }
    }

    /// Parses a registry from TOML text.
    pub fn from_toml_str(text: &str) -> Result<Self> {
        let registry: Self = toml::from_str(text)?;
        registry.validate()?;
        Ok(registry)
    }

    /// Looks up a model by id.
    pub fn get(&self, id: &str) -> Option<&ModelSpec> {
        self.models.get(id)
    }

    /// Resolve a model key, optionally qualified as `provider/model`. A configured provider id is
    /// matched first so model ids that themselves contain `/` remain unambiguous.
    pub fn resolve_id(&self, id: &str) -> Option<&str> {
        if let Some((provider, model)) = id.split_once('/')
            && self.providers.contains_key(provider)
            && self.models.get(model).is_some_and(|spec| spec.provider == provider)
        {
            return self.models.get_key_value(model).map(|(key, _)| key.as_str());
        }
        self.models.get_key_value(id).map(|(key, _)| key.as_str())
    }

    /// Returns a model or an unknown-model error.
    pub fn require(&self, id: &str) -> Result<&ModelSpec> {
        self.get(id).ok_or_else(|| TokenError::UnknownModel(id.to_owned()))
    }

    /// Validates semantic constraints.
    pub fn validate(&self) -> Result<()> {
        for (id, provider) in &self.providers {
            if let Some(retry) = &provider.retry {
                retry
                    .apply_to(&RetryPolicy::default())
                    .validate()
                    .map_err(|error| TokenError::InvalidRegistry(format!("provider `{id}` retry policy: {error}")))?;
            }
        }
        for (id, spec) in &self.models {
            if id.trim().is_empty() {
                return Err(TokenError::InvalidRegistry("model id must not be empty".to_owned()));
            }
            spec.tokenizer_kind()?;
            if let Some(price) = spec.price {
                for (name, value) in [
                    ("input", price.input),
                    ("output", price.output),
                    ("cache_write", price.cache_write),
                    ("cache_read", price.cache_read),
                ] {
                    if !value.is_finite() || value < 0.0 {
                        return Err(TokenError::InvalidRegistry(format!(
                            "model `{id}` has invalid {name} price"
                        )));
                    }
                }
            }
        }
        Ok(())
    }
}

/// Lifetime cost of a block that stays in context for `remaining_requests`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LifetimeCost {
    /// Total USD cost for an input-side block (tool result, user text).
    pub input_side_usd: f64,
    /// Total USD cost for an output-side block (model-written args/text).
    pub output_side_usd: f64,
}

impl LifetimeCost {
    /// Ratio `output_side / input_side`, or `NaN` when input side is zero.
    pub fn output_over_input(self) -> f64 {
        self.output_side_usd / self.input_side_usd
    }
}

/// Cost function from PLAN.md §2.2.
///
/// ```text
/// input-side  = n * p_in * (w + r*R)
/// output-side = n * p_in * (o + w + r*R)
/// ```
///
/// `o`, `w`, `r` are multipliers relative to input price.
pub fn lifetime_cost(
    tokens: u32,
    input_price_per_mtok: f64,
    remaining_requests: u32,
    output_multiplier: f64,
    cache_write_multiplier: f64,
    cache_read_multiplier: f64,
) -> LifetimeCost {
    let n = tokens as f64;
    let p_in = input_price_per_mtok / 1_000_000.0;
    let r = remaining_requests as f64;
    let base = cache_write_multiplier + cache_read_multiplier * r;
    LifetimeCost {
        input_side_usd: n * p_in * base,
        output_side_usd: n * p_in * (output_multiplier + base),
    }
}

/// Convenience: compute request cost from a model spec and usage.
pub fn cost(spec: &ModelSpec, usage: &crate::ledger::Usage) -> Option<f64> {
    spec.price.map(|p| p.cost_usd(usage))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ledger::Usage;

    #[test]
    fn provider_tables_parse_merge_and_hide_the_key() {
        let mut base = ModelRegistry::from_toml_str(
            "[models.m]
provider = \"p\"
[providers.p]
base_url = \"https://a/v1\"
",
        )
        .unwrap();
        let local = ModelRegistry::from_toml_str(
            "[providers.p]
api_key = \"sk-secret\"
",
        )
        .unwrap();
        base.merge(local);
        let entry = &base.providers["p"];
        assert_eq!(entry.base_url.as_deref(), Some("https://a/v1"));
        assert_eq!(entry.api_key.as_deref(), Some("sk-secret"));
        assert!(!format!("{base:?}").contains("sk-secret"));
        assert!(!toml::to_string(&base).unwrap().contains("sk-secret"));
        assert!(base.models.contains_key("m"));
    }

    #[test]
    fn tokenizer_kind_builds_working_tokenizers() {
        let tiktoken = TokenizerKind::Tiktoken(TiktokenEncoding::Cl100kBase).build().unwrap();
        assert_eq!(tiktoken.name(), "cl100k_base");
        assert!(tiktoken.count("hello world") > 0);
        let claude = TokenizerKind::Claude.build().unwrap();
        assert_eq!(claude.name(), "claude");
        assert!(claude.count("hello world") > 0);
    }

    #[test]
    fn parse_registry_toml() {
        let toml = r#"
[models."claude-opus-5-5"]
provider = "anthropic"
context = 1_000_000
max_output = 128_000
price = { input = 4.0, output = 20.0, cache_write = 5.0, cache_read = 0.20 }
tokenizer = "claude"
edit_format = "linepatch"

[models."gpt-6-luna"]
provider = "tnt-flo"
tokenizer = "o200k"
"#;
        let reg = ModelRegistry::from_toml_str(toml).unwrap();
        let opus = reg.require("claude-opus-5-5").unwrap();
        assert_eq!(opus.provider, "anthropic");
        assert_eq!(opus.price.unwrap().input, 4.0);
        assert_eq!(opus.tokenizer_kind().unwrap(), TokenizerKind::Claude);
        let luna = reg.require("gpt-6-luna").unwrap();
        assert_eq!(
            luna.tokenizer_kind().unwrap(),
            TokenizerKind::Tiktoken(TiktokenEncoding::O200kBase)
        );
    }

    #[test]
    fn resolves_provider_qualified_model_ids_before_slash_model_ids() {
        let registry = ModelRegistry::from_toml_str(
            "[providers.kilo]\nbase_url = 'https://api.kilo.ai/api/gateway'\n[models.'nvidia/nemotron-3.5-lightning:free']\nprovider = 'kilo'\n[models.old]\nprovider = 'tnt-flo'\n",
        ).unwrap();
        assert_eq!(
            registry.resolve_id("kilo/nvidia/nemotron-3.5-lightning:free"),
            Some("nvidia/nemotron-3.5-lightning:free")
        );
        assert_eq!(
            registry.resolve_id("nvidia/nemotron-3.5-lightning:free"),
            Some("nvidia/nemotron-3.5-lightning:free")
        );
        assert_eq!(registry.resolve_id("old"), Some("old"));
    }

    #[test]
    fn lifetime_cost_matches_plan_table() {
        // PLAN.md §2.2: Opus 5.5, 1k tokens, o=5,w=1.25,r=0.05
        let c0 = lifetime_cost(1000, 4.0, 0, 5.0, 1.25, 0.05);
        assert!((c0.input_side_usd - 0.0050).abs() < 1e-12);
        assert!((c0.output_side_usd - 0.0250).abs() < 1e-12);

        let c10 = lifetime_cost(1000, 4.0, 10, 5.0, 1.25, 0.05);
        assert!((c10.input_side_usd - 0.0070).abs() < 1e-12);
        assert!((c10.output_side_usd - 0.0270).abs() < 1e-12);

        let c60 = lifetime_cost(1000, 4.0, 60, 5.0, 1.25, 0.05);
        assert!((c60.input_side_usd - 0.0170).abs() < 1e-12);
        assert!((c60.output_side_usd - 0.0370).abs() < 1e-12);
    }

    #[test]
    fn usage_cost() {
        let price = ModelPrice {
            input: 4.0,
            output: 20.0,
            cache_write: 5.0,
            cache_read: 0.20,
        };
        let usage = Usage {
            input: 1000,
            cache_write: 0,
            cache_read: 0,
            output: 1000,
            reasoning: 0,
        };
        let usd = price.cost_usd(&usage);
        // 1000/1e6*4 + 1000/1e6*20 = 0.024
        assert!((usd - 0.024).abs() < 1e-12);
    }

    #[test]
    fn rejects_unknown_tokenizer() {
        let toml = r#"
[models.bad]
provider = "x"
tokenizer = "mystery"
"#;
        let err = ModelRegistry::from_toml_str(toml).unwrap_err();
        assert!(matches!(err, TokenError::UnsupportedTokenizer(_)));
    }

    #[test]
    fn provider_retry_override_parses_validates_and_merges_per_field() {
        let mut base = ModelRegistry::from_toml_str(
            "[models.m]
provider = \"p\"
[providers.p]
base_url = \"http://h/v1\"
retry = { max_retries = 5, jitter = false }
",
        )
        .unwrap();
        let retry = base.providers["p"].retry.clone().unwrap();
        assert_eq!(
            (retry.max_retries, retry.jitter, retry.multiplier),
            (Some(5), Some(false), None)
        );
        let local = ModelRegistry::from_toml_str(
            "[providers.p]
retry = { max_retries = 1, multiplier = 3.0 }
",
        )
        .unwrap();
        base.merge(local);
        let retry = base.providers["p"].retry.clone().unwrap();
        assert_eq!(
            (retry.max_retries, retry.jitter, retry.multiplier),
            (Some(1), Some(false), Some(3.0))
        );
        assert_eq!(base.providers["p"].base_url.as_deref(), Some("http://h/v1"));

        let error = ModelRegistry::from_toml_str(
            "[providers.p]
retry = { multiplier = 0.5 }
",
        )
        .unwrap_err();
        assert!(
            error.to_string().contains("provider `p`") && error.to_string().contains("multiplier"),
            "{error}"
        );
        assert!(
            ModelRegistry::from_toml_str(
                "[providers.p]
retry = { nope = 1 }
"
            )
            .is_err()
        );
    }
}
