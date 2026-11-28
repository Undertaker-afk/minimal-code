use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use mc_core::PathKey;

use crate::error::FsError;
use crate::generated::normalize_glob_pattern;

/// Configuration for paths that cannot be written/edited by the agent.
#[derive(Clone, Debug)]
pub struct ProtectedConfig {
    /// Directory/file prefixes with their refusal reasons: `(prefix, reason)`.
    pub prefixes: Vec<(String, String)>,
    /// Glob patterns with their refusal reasons: `(glob, reason)`.
    pub globs: Vec<(String, String)>,
    /// Match paths ASCII case-insensitively (defaults to `true` on Windows).
    pub case_insensitive: bool,
}

impl Default for ProtectedConfig {
    fn default() -> Self {
        Self {
            prefixes: vec![
                (
                    ".git".to_owned(),
                    "git repository internals (modify only via git)".to_owned(),
                ),
                (".mc".to_owned(), "minimal code configuration and hooks".to_owned()),
            ],
            globs: vec![
                (
                    "**/.git".to_owned(),
                    "git repository internals (modify only via git)".to_owned(),
                ),
                (
                    "**/.git/**".to_owned(),
                    "git repository internals (modify only via git)".to_owned(),
                ),
            ],
            case_insensitive: cfg!(windows),
        }
    }
}

impl ProtectedConfig {
    /// Create an empty configuration with no protected paths.
    pub fn empty() -> Self {
        Self {
            prefixes: Vec::new(),
            globs: Vec::new(),
            case_insensitive: cfg!(windows),
        }
    }

    /// Add a protected workspace-relative prefix (e.g. `.github/workflows`).
    pub fn with_prefix(mut self, prefix: impl Into<String>, reason: impl Into<String>) -> Self {
        self.prefixes.push((prefix.into(), reason.into()));
        self
    }

    /// Add a protected glob pattern (e.g. `**/*.pem`).
    pub fn with_glob(mut self, pattern: impl Into<String>, reason: impl Into<String>) -> Self {
        self.globs.push((pattern.into(), reason.into()));
        self
    }
}

/// Compiled protected-path matcher.
#[derive(Clone, Debug)]
pub(crate) struct ProtectedMatcher {
    prefixes: Vec<(String, String)>,
    glob_set: GlobSet,
    glob_reasons: Vec<String>,
    case_insensitive: bool,
}

impl ProtectedMatcher {
    pub(crate) fn compile(config: &ProtectedConfig) -> Result<Self, FsError> {
        let prefixes = config
            .prefixes
            .iter()
            .map(|(p, r)| {
                let norm = p
                    .replace('\\', "/")
                    .trim_start_matches("./")
                    .trim_matches('/')
                    .to_owned();
                let key = if config.case_insensitive {
                    norm.to_ascii_lowercase()
                } else {
                    norm
                };
                (key, r.clone())
            })
            .filter(|(p, _)| !p.is_empty())
            .collect();

        let mut builder = GlobSetBuilder::new();
        let mut glob_reasons = Vec::with_capacity(config.globs.len());
        for (pattern, reason) in &config.globs {
            let effective = normalize_glob_pattern(pattern);
            let glob = GlobBuilder::new(&effective)
                .literal_separator(true)
                .case_insensitive(config.case_insensitive)
                .build()
                .map_err(|source| FsError::InvalidGlob {
                    pattern: pattern.clone(),
                    source,
                })?;
            builder.add(glob);
            glob_reasons.push(reason.clone());
        }
        let glob_set = builder.build().map_err(|source| FsError::InvalidGlob {
            pattern: "<globset>".to_owned(),
            source,
        })?;

        Ok(Self {
            prefixes,
            glob_set,
            glob_reasons,
            case_insensitive: config.case_insensitive,
        })
    }

    /// Return the protection reason if `key` is protected for writes.
    pub(crate) fn check(&self, key: &PathKey) -> Option<&str> {
        let normalized = if self.case_insensitive {
            key.0.to_ascii_lowercase()
        } else {
            key.0.clone()
        };

        for (prefix, reason) in &self.prefixes {
            if normalized == *prefix
                || (normalized.len() > prefix.len()
                    && normalized.starts_with(prefix)
                    && normalized.as_bytes()[prefix.len()] == b'/')
            {
                return Some(reason.as_str());
            }
        }

        if let Some(idx) = self.glob_set.matches(&key.0).into_iter().next() {
            return self.glob_reasons.get(idx).map(String::as_str);
        }

        None
    }
}
