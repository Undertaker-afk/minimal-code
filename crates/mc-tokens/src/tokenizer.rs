//! Token counting.
//!
//! - [`TiktokenTokenizer`] provides exact local counting for OpenAI tokenizers
//!   (`o200k_base`, `cl100k_base`).
//! - [`ClaudeEstimator`] calibrates Claude counts from an o200k count using
//!   configurable per-content-type multipliers (PLAN.md §10.6).

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tiktoken_rs::CoreBPE;

use crate::error::{Result, TokenError};

/// Counts tokens for a text payload.
pub trait Tokenizer: Send + Sync {
    /// Returns the token count for `text`.
    fn count(&self, text: &str) -> usize;

    /// A stable name for ledgers/config.
    fn name(&self) -> &str;
}

/// Supported tiktoken encodings.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TiktokenEncoding {
    /// OpenAI o200k_base (GPT-4o/4.1/o-series family).
    O200kBase,
    /// OpenAI cl100k_base (GPT-4/3.5-turbo family).
    Cl100kBase,
}

impl TiktokenEncoding {
    /// Parse a registry/tokenizer string.
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "o200k" | "o200k_base" | "o200k-base" => Some(Self::O200kBase),
            "cl100k" | "cl100k_base" | "cl100k-base" => Some(Self::Cl100kBase),
            _ => None,
        }
    }

    /// Canonical registry name.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::O200kBase => "o200k_base",
            Self::Cl100kBase => "cl100k_base",
        }
    }
}

/// Exact local tokenizer backed by `tiktoken-rs`.
#[derive(Clone)]
pub struct TiktokenTokenizer {
    encoding: TiktokenEncoding,
    bpe: Arc<CoreBPE>,
}

impl std::fmt::Debug for TiktokenTokenizer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TiktokenTokenizer")
            .field("encoding", &self.encoding)
            .finish_non_exhaustive()
    }
}

impl TiktokenTokenizer {
    /// Construct a tokenizer for the given encoding.
    pub fn new(encoding: TiktokenEncoding) -> Result<Self> {
        let bpe = match encoding {
            TiktokenEncoding::O200kBase => tiktoken_rs::o200k_base(),
            TiktokenEncoding::Cl100kBase => tiktoken_rs::cl100k_base(),
        }
        .map_err(|e| TokenError::InvalidRegistry(format!("failed to load tokenizer: {e}")))?;
        Ok(Self {
            encoding,
            bpe: Arc::new(bpe),
        })
    }

    /// Parse a tokenizer name (`o200k_base`, `cl100k_base`, aliases).
    pub fn from_name(name: &str) -> Result<Self> {
        let encoding = TiktokenEncoding::parse(name)
            .ok_or_else(|| TokenError::UnsupportedTokenizer(name.to_owned()))?;
        Self::new(encoding)
    }

    /// The encoding used by this tokenizer.
    pub fn encoding(&self) -> TiktokenEncoding {
        self.encoding
    }
}

impl Tokenizer for TiktokenTokenizer {
    fn count(&self, text: &str) -> usize {
        self.bpe.encode_with_special_tokens(text).len()
    }

    fn name(&self) -> &str {
        self.encoding.as_str()
    }
}

/// Content classes used by the Claude estimator.
///
/// Claude tokenization differs by content; we estimate as
/// `ceil(o200k_count(text) * multiplier(kind))`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClaudeContentKind {
    /// Source code / diffs / tool args containing code.
    Code,
    /// Natural-language prose / markdown.
    Prose,
    /// Structured JSON / TOML-like machine payloads.
    Json,
}

/// Per-content-type multipliers for Claude estimation.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClaudeMultipliers {
    /// Multiplier for code content.
    pub code: f64,
    /// Multiplier for prose content.
    pub prose: f64,
    /// Multiplier for JSON/structured content.
    pub json: f64,
}

impl Default for ClaudeMultipliers {
    fn default() -> Self {
        Self {
            code: 1.25,
            prose: 1.25,
            json: 1.25,
        }
    }
}

impl ClaudeMultipliers {
    /// Returns the multiplier for a content kind.
    pub fn for_kind(self, kind: ClaudeContentKind) -> f64 {
        match kind {
            ClaudeContentKind::Code => self.code,
            ClaudeContentKind::Prose => self.prose,
            ClaudeContentKind::Json => self.json,
        }
    }
}

/// Calibrated Claude token estimator.
///
/// Uses local o200k counting and applies a per-content-type multiplier.
/// The default multiplier is 1.25 for all content types, matching the plan's
/// current calibration note; callers can override from measurement data.
#[derive(Clone, Debug)]
pub struct ClaudeEstimator {
    base: TiktokenTokenizer,
    multipliers: ClaudeMultipliers,
}

impl ClaudeEstimator {
    /// Creates an estimator with default multipliers.
    pub fn new() -> Result<Self> {
        Self::with_multipliers(ClaudeMultipliers::default())
    }

    /// Creates an estimator with explicit multipliers.
    pub fn with_multipliers(multipliers: ClaudeMultipliers) -> Result<Self> {
        Ok(Self {
            base: TiktokenTokenizer::new(TiktokenEncoding::O200kBase)?,
            multipliers,
        })
    }

    /// Returns the configured multipliers.
    pub fn multipliers(&self) -> ClaudeMultipliers {
        self.multipliers
    }

    /// Count tokens for text classified as `kind`.
    pub fn count_kind(&self, text: &str, kind: ClaudeContentKind) -> usize {
        let base = self.base.count(text);
        scaled_count(base, self.multipliers.for_kind(kind))
    }

    /// Returns the raw o200k count before calibration.
    pub fn base_count(&self, text: &str) -> usize {
        self.base.count(text)
    }
}

impl Default for ClaudeEstimator {
    fn default() -> Self {
        Self::new().expect("o200k tokenizer should load")
    }
}

impl Tokenizer for ClaudeEstimator {
    fn count(&self, text: &str) -> usize {
        self.count_kind(text, ClaudeContentKind::Code)
    }

    fn name(&self) -> &str {
        "claude"
    }
}

fn scaled_count(base: usize, multiplier: f64) -> usize {
    if base == 0 {
        return 0;
    }
    let scaled = (base as f64) * multiplier.max(0.0);
    // Token counts are discrete; round up so we don't under-budget.
    let ceil = scaled.ceil();
    if !ceil.is_finite() || ceil < 0.0 {
        return 0;
    }
    if ceil > usize::MAX as f64 {
        usize::MAX
    } else {
        ceil as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiktoken_encoding_parse_aliases() {
        assert_eq!(
            TiktokenEncoding::parse("o200k"),
            Some(TiktokenEncoding::O200kBase)
        );
        assert_eq!(
            TiktokenEncoding::parse("cl100k_base"),
            Some(TiktokenEncoding::Cl100kBase)
        );
        assert_eq!(TiktokenEncoding::parse("unknown"), None);
    }

    #[test]
    fn o200k_counts_non_empty_text() {
        let tok = TiktokenTokenizer::new(TiktokenEncoding::O200kBase).unwrap();
        let n = tok.count("fn main() { println!(\"hello\"); }\n");
        assert!(n > 0);
    }

    #[test]
    fn cl100k_counts_non_empty_text() {
        let tok = TiktokenTokenizer::new(TiktokenEncoding::Cl100kBase).unwrap();
        let n = tok.count("hello world");
        assert!(n > 0);
    }

    #[test]
    fn claude_estimator_applies_multiplier() {
        let est = ClaudeEstimator::with_multipliers(ClaudeMultipliers {
            code: 1.25,
            prose: 1.0,
            json: 2.0,
        })
        .unwrap();
        let text = "let x = 1;\nlet y = 2;\n";
        let base = est.base_count(text);
        assert_eq!(est.count_kind(text, ClaudeContentKind::Code), scaled_count(base, 1.25));
        assert_eq!(est.count_kind(text, ClaudeContentKind::Prose), base);
        assert_eq!(est.count_kind(text, ClaudeContentKind::Json), scaled_count(base, 2.0));
    }

    #[test]
    fn empty_text_is_zero() {
        let est = ClaudeEstimator::new().unwrap();
        assert_eq!(est.count(""), 0);
        assert_eq!(est.count_kind("", ClaudeContentKind::Json), 0);
    }
}
