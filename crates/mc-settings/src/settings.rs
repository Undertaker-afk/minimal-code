//! Typed user preferences stored in `config.toml` (PLAN.md §23.3).

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::credential::CredentialRef;
use crate::error::{Result, SettingsError};

/// Revision of a never-written document; the first successful save writes revision 1.
pub const DEFAULT_REVISION: u64 = 0;

/// The complete user preference document.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    /// Monotonic revision used for stale-writer detection.
    pub revision: u64,
    /// Whether `run` commands execute inside an OS sandbox. Absent means [`SandboxMode::Unsandboxed`].
    /// User document only: `.mc/config.toml` cannot set it. See `docs/sandbox.md`.
    pub sandbox_mode: SandboxMode,
    /// Hosts a sandboxed command may reach without asking: exact names or `*.example.com` (subdomains only,
    /// not the apex). Added to the built-in default list. Persisted by "always allow" answers.
    pub network_allow: Vec<String>,
    /// Hosts a sandboxed command may never reach, in the same syntax. Deny wins over every allow.
    /// Persisted by "always deny" answers.
    pub network_deny: Vec<String>,
    /// Seconds a sandboxed connection waits for the user's answer to an unknown host before it is denied
    /// (1 to 3600). `None` means [`DEFAULT_NETWORK_ASK_TIMEOUT_SECS`].
    pub network_ask_timeout_secs: Option<u64>,
    /// General defaults.
    pub general: GeneralSettings,
    /// Default sampling/limit values for models.
    pub models: ModelDefaults,
    /// Global request retry policy; provider overrides replace only fields they specify.
    pub retry: RetryPolicy,
    /// Optional model ids for background roles (PLAN.md §21.9).
    pub roles: RoleSettings,
    /// Provider definitions. Keys are treated as trusted provider ids.
    pub providers: BTreeMap<String, ProviderDefinition>,
    /// Theme selection.
    pub theme: ThemeSettings,
    /// Key chord to command name.
    pub keybindings: BTreeMap<String, String>,
    /// User-granted capabilities; project defaults cannot set these.
    pub permissions: PermissionSettings,
    /// Exact shell commands the user has remembered for a workspace.
    ///
    /// Keys come from [`project_key`]. This is a user grant: `.mc/config.toml` cannot set it
    /// (PLAN.md §19, §23.3). Matching is the exact command string.
    pub command_allowlists: BTreeMap<String, Vec<String>>,
}

/// A rule is a host name or `*.suffix`: no scheme, path, port, whitespace or empty label.
fn validate_network_rules(rules: &[String], field: &str) -> Result<()> {
    for rule in rules {
        let host = rule.strip_prefix("*.").unwrap_or(rule);
        let bad = host.is_empty()
            || host.starts_with('.')
            || host.contains("..")
            || host.contains(|c: char| c.is_whitespace() || matches!(c, '/' | '\\' | '*' | '@' | '?' | '#'))
            || host.contains(':') && !host.starts_with('[');
        if bad {
            return Err(SettingsError::Validation(format!(
                "{field} entry `{rule}` must be a host name or `*.suffix`"
            )));
        }
    }
    Ok(())
}

/// Where `run` commands execute.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SandboxMode {
    /// Commands run as the user, as before. Approval rules only (`rules_only`).
    #[default]
    Unsandboxed,
    /// Commands run inside the OS sandbox (`jailed`); a sandbox that cannot start fails the command.
    Sandboxed,
}

impl SandboxMode {
    /// The serialized spelling, `sandboxed` or `unsandboxed`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unsandboxed => "unsandboxed",
            Self::Sandboxed => "sandboxed",
        }
    }
}

/// Default of [`Settings::network_ask_timeout_secs`] when unset.
pub const DEFAULT_NETWORK_ASK_TIMEOUT_SECS: u64 = 120;

impl Settings {
    /// The effective wait for the user's answer to an unknown host.
    pub fn network_ask_timeout_secs(&self) -> u64 {
        self.network_ask_timeout_secs
            .unwrap_or(DEFAULT_NETWORK_ASK_TIMEOUT_SECS)
    }

    /// Validate semantic constraints before serializing or after parsing.
    pub fn validate(&self) -> Result<()> {
        if let Some(provider) = &self.general.default_provider
            && !self.providers.contains_key(provider)
        {
            return Err(SettingsError::Validation(format!(
                "default provider `{provider}` is not defined"
            )));
        }
        self.models.validate()?;
        self.roles.validate()?;
        self.retry
            .validate()
            .map_err(|error| SettingsError::Validation(format!("retry policy: {error}")))?;
        for (id, provider) in &self.providers {
            if id.trim().is_empty() || id == "." || id == ".." || id.contains('/') || id.contains('\\') {
                return Err(SettingsError::Validation(format!("invalid provider id `{id}`")));
            }
            if let Some(url) = &provider.base_url
                && !(url.starts_with("http://") || url.starts_with("https://"))
            {
                return Err(SettingsError::Validation(format!(
                    "provider `{id}` base_url must be an http(s) URL"
                )));
            }
            if let Some(key) = &provider.api_key {
                key.validate()?;
            }
            if let Some(retry) = &provider.retry {
                retry
                    .apply_to(&self.retry)
                    .validate()
                    .map_err(|error| SettingsError::Validation(format!("provider `{id}` retry policy: {error}")))?;
            }
        }
        self.theme.validate()?;
        validate_network_rules(&self.network_allow, "network_allow")?;
        validate_network_rules(&self.network_deny, "network_deny")?;
        if let Some(secs) = self.network_ask_timeout_secs
            && !(1..=3600).contains(&secs)
        {
            return Err(SettingsError::Validation(
                "network_ask_timeout_secs must be between 1 and 3600".into(),
            ));
        }
        for (root, commands) in &self.command_allowlists {
            if root.trim().is_empty() {
                return Err(SettingsError::Validation(
                    "command allowlist keys must be project paths".into(),
                ));
            }
            if commands.iter().any(|command| command.trim().is_empty()) {
                return Err(SettingsError::Validation(
                    "command allowlist entries must be non-empty".into(),
                ));
            }
        }
        for (chord, action) in &self.keybindings {
            if chord.trim().is_empty() || action.trim().is_empty() {
                return Err(SettingsError::Validation(
                    "keybindings need a chord and an action".into(),
                ));
            }
        }
        Ok(())
    }

    /// Serialize to the canonical TOML form used by [`crate::SettingsStore`].
    pub fn to_toml(&self) -> Result<String> {
        Ok(toml::to_string_pretty(self)?)
    }

    /// Exact commands remembered for `root`, in insertion order.
    pub fn commands_for(&self, root: &Path) -> Vec<String> {
        self.command_allowlists
            .get(&project_key(root))
            .cloned()
            .unwrap_or_default()
    }

    /// Remember `command` for `root` if it is not already listed. The stored text is exact.
    pub fn remember_command(&mut self, root: &Path, command: &str) -> Result<()> {
        if command.trim().is_empty() {
            return Err(SettingsError::Validation(
                "command allowlist entries must be non-empty".into(),
            ));
        }
        let list = self.command_allowlists.entry(project_key(root)).or_default();
        if !list.iter().any(|existing| existing == command) {
            list.push(command.to_owned());
        }
        Ok(())
    }

    /// Drop `command` from `root`'s list. `false` when it was not there.
    pub fn forget_command(&mut self, root: &Path, command: &str) -> bool {
        let key = project_key(root);
        let Some(list) = self.command_allowlists.get_mut(&key) else {
            return false;
        };
        let before = list.len();
        list.retain(|existing| existing != command);
        let removed = list.len() != before;
        if list.is_empty() {
            self.command_allowlists.remove(&key);
        }
        removed
    }
}

/// Longest accepted delay setting: 24 hours in milliseconds.
pub const MAX_DELAY_MS: u64 = 86_400_000;

/// Retry timing and retryable-failure policy shared by all HTTP model providers (OpenAI-compatible, OpenAI
/// Responses, Anthropic). Local Ollama requests are not retried.
///
/// A request is retried on HTTP 408, 429 and 5xx, and (when `retry_on_network_errors`) on timeouts and other
/// transport errors. Other statuses, 400 and 401 included, fail at once. The wait before retry `n` (1-based) is
/// `min(initial_backoff_ms * multiplier^(n-1), max_backoff_ms)` plus up to 50% jitter, or the server's
/// `Retry-After` if that is longer. See `docs/retry-settings.md`.
///
/// Durations are milliseconds. Defaults preserve the clients' existing behavior: three retries,
/// 200 ms initial backoff, doubling up to 6.4 s before jitter, up to 50% positive jitter, and
/// `Retry-After` honored as a minimum. The default `Retry-After` ceiling is 24 hours (the largest accepted
/// value, so effectively unbounded like before); set it lower, for example 60000, to give up instead of
/// waiting when a server asks for a long pause.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RetryPolicy {
    /// Number of retries after the initial request, 0 to 100. Zero disables retries: exactly one request is sent.
    /// Default 3.
    pub max_retries: u32,
    /// Delay before the first retry, in milliseconds (0 to 86 400 000). Default 200.
    pub initial_backoff_ms: u64,
    /// Backoff growth factor per retry; finite and at least 1 (1 = constant delay). Default 2.
    pub multiplier: f64,
    /// Ceiling of the computed backoff before jitter, in milliseconds; at least `initial_backoff_ms`, at most
    /// 86 400 000. Default 6 400.
    pub max_backoff_ms: u64,
    /// Add random positive jitter of up to 50% of the computed backoff. Default true.
    pub jitter: bool,
    /// Use a server's `Retry-After` header (seconds or HTTP date) as a minimum delay. Default true.
    pub respect_retry_after: bool,
    /// Give up at once, returning the error response, when `Retry-After` exceeds this many milliseconds, instead of
    /// waiting. At most 86 400 000 (24 h, also the default, i.e. never give up). Ignored when
    /// `respect_retry_after` is false.
    pub max_retry_after_ms: u64,
    /// Retry request timeouts, connection failures and other transport errors. Default true.
    pub retry_on_network_errors: bool,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_retries: 3,
            initial_backoff_ms: 200,
            multiplier: 2.0,
            max_backoff_ms: 6_400,
            jitter: true,
            respect_retry_after: true,
            max_retry_after_ms: MAX_DELAY_MS,
            retry_on_network_errors: true,
        }
    }
}

impl RetryPolicy {
    /// Rejects values that could overflow timers or create an invalid backoff sequence.
    pub fn validate(&self) -> std::result::Result<(), String> {
        if self.max_retries > 100 {
            return Err("max_retries must be between 0 and 100".into());
        }
        if self.initial_backoff_ms > MAX_DELAY_MS {
            return Err("initial_backoff_ms must not exceed 86400000".into());
        }
        if !self.multiplier.is_finite() || self.multiplier < 1.0 {
            return Err("multiplier must be finite and at least 1".into());
        }
        if self.max_backoff_ms < self.initial_backoff_ms {
            return Err("max_backoff_ms must be at least initial_backoff_ms".into());
        }
        if self.max_backoff_ms > MAX_DELAY_MS {
            return Err("max_backoff_ms must not exceed 86400000".into());
        }
        if self.max_retry_after_ms > MAX_DELAY_MS {
            return Err("max_retry_after_ms must not exceed 86400000".into());
        }
        Ok(())
    }
}

/// Per-provider retry fields: `retry = { max_retries = 5 }` under a provider in `config.toml` or `models.toml`.
/// Every field is optional and means the same as the field of [`RetryPolicy`] of the same name; an unset field
/// inherits the layer below (global settings, then `models.toml`, then the settings provider, last wins).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RetryPolicyOverrides {
    /// See [`RetryPolicy::max_retries`].
    pub max_retries: Option<u32>,
    /// See [`RetryPolicy::initial_backoff_ms`].
    pub initial_backoff_ms: Option<u64>,
    /// See [`RetryPolicy::multiplier`].
    pub multiplier: Option<f64>,
    /// See [`RetryPolicy::max_backoff_ms`].
    pub max_backoff_ms: Option<u64>,
    /// See [`RetryPolicy::jitter`].
    pub jitter: Option<bool>,
    /// See [`RetryPolicy::respect_retry_after`].
    pub respect_retry_after: Option<bool>,
    /// See [`RetryPolicy::max_retry_after_ms`].
    pub max_retry_after_ms: Option<u64>,
    /// See [`RetryPolicy::retry_on_network_errors`].
    pub retry_on_network_errors: Option<bool>,
}

impl RetryPolicyOverrides {
    /// Apply these supplied fields over `base`.
    pub fn apply_to(&self, base: &RetryPolicy) -> RetryPolicy {
        RetryPolicy {
            max_retries: self.max_retries.unwrap_or(base.max_retries),
            initial_backoff_ms: self.initial_backoff_ms.unwrap_or(base.initial_backoff_ms),
            multiplier: self.multiplier.unwrap_or(base.multiplier),
            max_backoff_ms: self.max_backoff_ms.unwrap_or(base.max_backoff_ms),
            jitter: self.jitter.unwrap_or(base.jitter),
            respect_retry_after: self.respect_retry_after.unwrap_or(base.respect_retry_after),
            max_retry_after_ms: self.max_retry_after_ms.unwrap_or(base.max_retry_after_ms),
            retry_on_network_errors: self.retry_on_network_errors.unwrap_or(base.retry_on_network_errors),
        }
    }

    /// Merge `later` over these overrides, field by field.
    pub fn merge(&mut self, later: Self) {
        macro_rules! merge_field {
            ($field:ident) => {
                if later.$field.is_some() {
                    self.$field = later.$field;
                }
            };
        }
        merge_field!(max_retries);
        merge_field!(initial_backoff_ms);
        merge_field!(multiplier);
        merge_field!(max_backoff_ms);
        merge_field!(jitter);
        merge_field!(respect_retry_after);
        merge_field!(max_retry_after_ms);
        merge_field!(retry_on_network_errors);
    }
}

/// Stable map key for a workspace root: canonical when the directory exists, `/`-separated,
/// without a Windows verbatim prefix.
pub fn project_key(root: &Path) -> String {
    let absolute = if root.is_absolute() {
        root.to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_default().join(root)
    };
    let canonical = std::fs::canonicalize(&absolute).unwrap_or_else(|_| lexical(&absolute));
    strip_verbatim(&canonical).to_string_lossy().replace('\\', "/")
}

fn lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn strip_verbatim(path: &Path) -> PathBuf {
    let Some(raw) = path.to_str() else {
        return path.to_path_buf();
    };
    if let Some(rest) = raw.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{rest}"))
    } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        path.to_path_buf()
    }
}

/// Broad defaults that apply when nothing more specific is set.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GeneralSettings {
    /// Model id used when neither project nor session selects one.
    pub default_model: Option<String>,
    /// Provider id used when neither session nor inference selects one.
    pub default_provider: Option<String>,
    /// Optional UI locale tag.
    pub locale: Option<String>,
}

/// Sampling and limit defaults.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ModelDefaults {
    /// Sampling temperature, 0.0–2.0.
    pub temperature: Option<f64>,
    /// Maximum output tokens.
    pub max_tokens: Option<u64>,
    /// Per-request timeout in milliseconds.
    pub timeout_ms: Option<u64>,
}

impl ModelDefaults {
    /// Overlay fields set in `other` onto `self`.
    pub fn overlay(&mut self, other: &Self) {
        if other.temperature.is_some() {
            self.temperature = other.temperature;
        }
        if other.max_tokens.is_some() {
            self.max_tokens = other.max_tokens;
        }
        if other.timeout_ms.is_some() {
            self.timeout_ms = other.timeout_ms;
        }
    }

    pub(crate) fn validate(&self) -> Result<()> {
        if let Some(temperature) = self.temperature
            && !(0.0..=2.0).contains(&temperature)
        {
            return Err(SettingsError::Validation("temperature must be between 0 and 2".into()));
        }
        if self.max_tokens == Some(0) {
            return Err(SettingsError::Validation("max_tokens must be positive".into()));
        }
        if self.timeout_ms == Some(0) {
            return Err(SettingsError::Validation("timeout_ms must be positive".into()));
        }
        Ok(())
    }
}

/// Model ids for optional background roles (PLAN.md §21.9). A role without a model id is disabled: the
/// host falls back to a local, network-free behaviour and never calls a provider for it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RoleSettings {
    /// Cheap model used to write a chat title from its first turn.
    pub title: Option<String>,
}

impl RoleSettings {
    pub(crate) fn validate(&self) -> Result<()> {
        if let Some(model) = &self.title {
            validate_role_model("title", model)?;
        }
        Ok(())
    }
}

fn validate_role_model(role: &str, model: &str) -> Result<()> {
    if model.trim().is_empty() {
        return Err(SettingsError::Validation(format!("role `{role}` model is empty")));
    }
    if model.chars().count() > 256 || model.chars().any(char::is_control) {
        return Err(SettingsError::Validation(format!("invalid model id for role `{role}`")));
    }
    Ok(())
}

/// Supported provider families.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    /// OpenAI-compatible chat API.
    OpenAi,
    /// Anthropic Messages API.
    Anthropic,
    /// Local Ollama daemon.
    Ollama,
    /// User-defined custom endpoint.
    Custom,
}

/// Whether requests to a provider include an API key.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderAuth {
    /// Resolve and send a provider credential (the backward-compatible default).
    #[default]
    Key,
    /// Do not resolve credentials and do not send an Authorization header.
    None,
}

/// One configured provider. API keys are references only.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ProviderDefinition {
    /// API family; absent means [`ProviderKind::Custom`].
    pub kind: Option<ProviderKind>,
    /// Authentication policy; absent means `key` for existing settings files.
    pub auth: ProviderAuth,
    /// Optional per-provider retry fields, applied over the global policy.
    pub retry: Option<RetryPolicyOverrides>,
    /// Optional endpoint override.
    pub base_url: Option<String>,
    /// Credential reference — a literal secret cannot be represented here.
    pub api_key: Option<CredentialRef>,
    /// Models offered by this provider.
    pub models: Vec<String>,
    /// Marked trusted by the user; project files cannot change this.
    pub trusted: bool,
}

/// Theme selection and accent colour.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ThemeSettings {
    /// Theme name; `default` when unset.
    pub name: Option<String>,
    /// `#RRGGBB` accent colour.
    pub accent: Option<String>,
}

impl ThemeSettings {
    pub(crate) fn validate(&self) -> Result<()> {
        if let Some(accent) = &self.accent {
            let bytes = accent.as_bytes();
            if bytes.len() != 7 || bytes[0] != b'#' || !bytes[1..].iter().all(|byte| byte.is_ascii_hexdigit()) {
                return Err(SettingsError::Validation(format!("invalid accent colour `{accent}`")));
            }
        }
        Ok(())
    }
}

/// Explicitly user-granted capabilities. Everything defaults to denied.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PermissionSettings {
    /// Allow outbound network access.
    pub allow_network: bool,
    /// Allow shell commands.
    pub allow_shell: bool,
    /// Allow workspace writes.
    pub allow_write: bool,
    /// Cap on shell commands per session.
    pub max_shell_commands: Option<u32>,
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL: &str = r##"
revision = 1

[general]
default_model = "gpt-4o-mini"
default_provider = "openai"

[models]
temperature = 0.2
max_tokens = 4096

[roles]
title = "gpt-4o-mini"

[providers.openai]
kind = "open_ai"
base_url = "https://api.openai.com/v1"
api_key = { env = "OPENAI_API_KEY" }
models = ["gpt-4o-mini"]
trusted = true

[theme]
name = "dark"
accent = "#7C3AED"

[keybindings]
"ctrl+k" = "search"

[permissions]
allow_shell = true
"##;

    #[test]
    fn typed_toml_round_trips() {
        let settings: Settings = toml::from_str(FULL).unwrap();
        settings.validate().unwrap();
        assert_eq!(settings.revision, 1);
        assert_eq!(settings.general.default_model.as_deref(), Some("gpt-4o-mini"));
        assert_eq!(settings.roles.title.as_deref(), Some("gpt-4o-mini"));
        assert_eq!(
            settings.providers["openai"].api_key,
            Some(CredentialRef::env("OPENAI_API_KEY"))
        );
        assert!(settings.permissions.allow_shell);
        assert!(!settings.permissions.allow_network);
        let text = settings.to_toml().unwrap();
        let reparsed: Settings = toml::from_str(&text).unwrap();
        assert_eq!(reparsed, settings);
    }

    #[test]
    fn sandbox_fields_are_optional_and_round_trip() {
        // A document written before the sandbox existed still loads, as unsandboxed.
        let old: Settings = toml::from_str(FULL).unwrap();
        assert_eq!(old.sandbox_mode, SandboxMode::Unsandboxed);
        assert!(old.network_allow.is_empty() && old.network_deny.is_empty());
        assert_eq!(old.network_ask_timeout_secs(), DEFAULT_NETWORK_ASK_TIMEOUT_SECS);

        let text = format!(
            "sandbox_mode = \"sandboxed\"\nnetwork_allow = [\"example.com\", \"*.example.org\"]\n\
             network_deny = [\"evil.test\"]\nnetwork_ask_timeout_secs = 30\n{FULL}"
        );
        let settings: Settings = toml::from_str(&text).unwrap();
        settings.validate().unwrap();
        assert_eq!(settings.sandbox_mode, SandboxMode::Sandboxed);
        assert_eq!(settings.network_allow, ["example.com", "*.example.org"]);
        assert_eq!(settings.network_deny, ["evil.test"]);
        assert_eq!(settings.network_ask_timeout_secs(), 30);
        let reparsed: Settings = toml::from_str(&settings.to_toml().unwrap()).unwrap();
        assert_eq!(reparsed, settings);
        assert_eq!(SandboxMode::Sandboxed.as_str(), "sandboxed");
    }

    #[test]
    fn bad_network_rules_and_timeouts_are_rejected() {
        for bad in [
            "https://x.com",
            "x.com/path",
            "a b.com",
            "*",
            "*.",
            "x.com:443",
            "",
            "a..b",
            "x*.com",
        ] {
            let settings = Settings {
                network_allow: vec![bad.to_owned()],
                ..Settings::default()
            };
            assert!(settings.validate().is_err(), "{bad:?} must be rejected");
        }
        for secs in [0, 3601] {
            let settings = Settings {
                network_ask_timeout_secs: Some(secs),
                ..Settings::default()
            };
            assert!(settings.validate().is_err());
        }
    }

    #[test]
    fn unknown_field_is_rejected() {
        let bad = FULL.replace("trusted = true", "trusted = true\napi_secret = \"literal\"");
        assert!(toml::from_str::<Settings>(&bad).is_err());
    }

    #[test]
    fn literal_secret_in_provider_is_rejected() {
        let bad = FULL.replace("{ env = \"OPENAI_API_KEY\" }", "\"sk-live-key\"");
        assert!(toml::from_str::<Settings>(&bad).is_err());
    }

    #[test]
    fn semantic_validation_catches_unknown_default_provider() {
        let bad = FULL.replace("default_provider = \"openai\"", "default_provider = \"missing\"");
        let settings: Settings = toml::from_str(&bad).unwrap();
        assert!(settings.validate().is_err());
    }

    #[test]
    fn default_document_has_revision_zero() {
        let settings = Settings::default();
        assert_eq!(settings.revision, DEFAULT_REVISION);
        settings.validate().unwrap();
    }

    #[test]
    fn roles_are_optional_and_validated() {
        let settings = Settings::default();
        assert_eq!(settings.roles, RoleSettings::default());
        settings.validate().unwrap();

        let bad = FULL.replace("title = \"gpt-4o-mini\"", "title = \"  \"");
        let settings: Settings = toml::from_str(&bad).unwrap();
        assert!(settings.validate().is_err());
    }

    #[test]
    fn command_allowlist_is_exact_and_keyed_by_project() {
        let dir = tempfile::tempdir().unwrap();
        let mut settings = Settings::default();
        settings.remember_command(dir.path(), "cargo test").unwrap();
        settings.remember_command(dir.path(), "cargo test").unwrap();
        settings.remember_command(dir.path(), "cargo test --all").unwrap();
        assert_eq!(
            settings.commands_for(dir.path()),
            vec!["cargo test".to_owned(), "cargo test --all".to_owned()]
        );
        assert!(settings.forget_command(dir.path(), "cargo test"));
        assert_eq!(settings.commands_for(dir.path()), vec!["cargo test --all".to_owned()]);
        assert!(settings.remember_command(dir.path(), "  ").is_err());
        settings.validate().unwrap();

        let text = settings.to_toml().unwrap();
        let reparsed: Settings = toml::from_str(&text).unwrap();
        assert_eq!(reparsed.commands_for(dir.path()), settings.commands_for(dir.path()));
    }

    #[test]
    fn model_defaults_overlay_only_present_fields() {
        let mut base = ModelDefaults {
            temperature: Some(0.1),
            max_tokens: Some(100),
            timeout_ms: Some(1000),
        };
        base.overlay(&ModelDefaults {
            temperature: Some(0.9),
            ..Default::default()
        });
        assert_eq!(base.temperature, Some(0.9));
        assert_eq!(base.max_tokens, Some(100));
        assert_eq!(base.timeout_ms, Some(1000));
    }

    #[test]
    fn default_retry_policy_is_valid_and_matches_the_old_hard_coded_behaviour() {
        let policy = RetryPolicy::default();
        policy.validate().unwrap();
        assert_eq!(
            (
                policy.max_retries,
                policy.initial_backoff_ms,
                policy.multiplier,
                policy.max_backoff_ms
            ),
            (3, 200, 2.0, 6_400)
        );
        assert!(policy.jitter && policy.respect_retry_after && policy.retry_on_network_errors);
        // Must survive TOML (integers are i64 there).
        let text = toml::to_string(&Settings::default()).unwrap();
        assert_eq!(toml::from_str::<Settings>(&text).unwrap().retry, policy);
    }

    #[test]
    fn retry_policy_validation_names_the_field() {
        let bad = |policy: RetryPolicy, field: &str| {
            let error = policy.validate().unwrap_err();
            assert!(error.contains(field), "{error}");
        };
        bad(
            RetryPolicy {
                multiplier: 0.99,
                ..Default::default()
            },
            "multiplier",
        );
        bad(
            RetryPolicy {
                multiplier: f64::INFINITY,
                ..Default::default()
            },
            "multiplier",
        );
        bad(
            RetryPolicy {
                initial_backoff_ms: 500,
                max_backoff_ms: 100,
                ..Default::default()
            },
            "max_backoff_ms",
        );
        bad(
            RetryPolicy {
                max_retries: 101,
                ..Default::default()
            },
            "max_retries",
        );
        bad(
            RetryPolicy {
                max_retry_after_ms: MAX_DELAY_MS + 1,
                ..Default::default()
            },
            "max_retry_after_ms",
        );
        RetryPolicy {
            max_retries: 0,
            ..Default::default()
        }
        .validate()
        .unwrap();
    }

    #[test]
    fn provider_retry_override_merges_field_by_field_and_is_validated_against_the_global_policy() {
        let overrides = RetryPolicyOverrides {
            max_retries: Some(7),
            jitter: Some(false),
            ..Default::default()
        };
        let merged = overrides.apply_to(&RetryPolicy {
            multiplier: 3.0,
            ..Default::default()
        });
        assert_eq!((merged.max_retries, merged.jitter, merged.multiplier), (7, false, 3.0));
        assert_eq!(merged.initial_backoff_ms, 200);

        let mut settings = Settings::default();
        settings.providers.insert(
            "p".into(),
            ProviderDefinition {
                retry: Some(RetryPolicyOverrides {
                    max_backoff_ms: Some(10),
                    ..Default::default()
                }),
                ..Default::default()
            },
        );
        let error = settings.validate().unwrap_err().to_string();
        assert!(
            error.contains("provider `p`") && error.contains("max_backoff_ms"),
            "{error}"
        );
    }

    #[test]
    fn retry_tables_parse_and_unknown_fields_are_rejected() {
        let settings: Settings = toml::from_str(
            "[retry]
max_retries = 0
[providers.p]
retry = { max_retries = 5, respect_retry_after = false }
",
        )
        .unwrap();
        assert_eq!(settings.retry.max_retries, 0);
        let provider = settings.providers["p"].retry.clone().unwrap();
        assert_eq!(
            (provider.max_retries, provider.respect_retry_after, provider.jitter),
            (Some(5), Some(false), None)
        );
        assert!(
            toml::from_str::<Settings>(
                "[retry]
retries = 1
"
            )
            .is_err()
        );
        assert!(
            toml::from_str::<Settings>(
                "[providers.p]
retry = { retries = 1 }
"
            )
            .is_err()
        );
    }
}
