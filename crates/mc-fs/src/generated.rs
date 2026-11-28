use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use mc_core::PathKey;

use crate::error::FsError;

/// Known lockfile names detected when `detect_lockfiles` is enabled.
const LOCKFILE_NAMES: &[&str] = &[
    "Cargo.lock",
    "package-lock.json",
    "yarn.lock",
    "pnpm-lock.yaml",
    "bun.lock",
    "bun.lockb",
    "poetry.lock",
    "Pipfile.lock",
    "uv.lock",
    "Gemfile.lock",
    "composer.lock",
    "go.sum",
    "go.work.sum",
    "flake.lock",
    "Podfile.lock",
    "Package.resolved",
    "mix.lock",
    "pubspec.lock",
    "deno.lock",
    "pdm.lock",
    "npm-shrinkwrap.json",
];

/// Max bytes scanned from the head of a file for content markers.
pub(crate) const GENERATED_HEADER_MAX_BYTES: usize = 4096;

/// Reason a file was classified as generated.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GeneratedReason {
    Lockfile { filename: String },
    Glob { pattern: String },
    ContentMarker { marker: String, line: usize },
}

/// Configuration for generated-file detection.
#[derive(Clone, Debug)]
pub struct GeneratedConfig {
    /// Flag well-known lockfile names (e.g. `Cargo.lock`, `package-lock.json`). Default: `true`.
    pub detect_lockfiles: bool,
    /// Additional glob patterns matched against workspace-relative paths (e.g. `*.pb.go`).
    pub globs: Vec<String>,
    /// Number of leading lines to scan for `@generated` / `DO NOT EDIT` markers. Default: `10`.
    pub header_lines: usize,
    /// Match globs ASCII case-insensitively (defaults to `true` on Windows).
    pub case_insensitive: bool,
}

impl Default for GeneratedConfig {
    fn default() -> Self {
        Self {
            detect_lockfiles: true,
            globs: Vec::new(),
            header_lines: 10,
            case_insensitive: cfg!(windows),
        }
    }
}

impl GeneratedConfig {
    /// Add a glob pattern for generated files.
    pub fn with_glob(mut self, pattern: impl Into<String>) -> Self {
        self.globs.push(pattern.into());
        self
    }
}

/// Compiled generated-file detector.
#[derive(Clone, Debug)]
pub struct GeneratedDetector {
    detect_lockfiles: bool,
    globs: Vec<String>,
    glob_set: GlobSet,
    header_lines: usize,
}

impl GeneratedDetector {
    /// Compile a [`GeneratedConfig`] into a reusable detector.
    pub fn new(config: &GeneratedConfig) -> Result<Self, FsError> {
        let mut builder = GlobSetBuilder::new();
        for pattern in &config.globs {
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
        }
        let glob_set = builder.build().map_err(|source| FsError::InvalidGlob {
            pattern: "<globset>".to_owned(),
            source,
        })?;

        Ok(Self {
            detect_lockfiles: config.detect_lockfiles,
            globs: config.globs.clone(),
            glob_set,
            header_lines: config.header_lines,
        })
    }

    /// Detect generated status from the path alone (lockfiles + configured globs).
    pub fn detect_path(&self, path: &PathKey) -> Option<GeneratedReason> {
        if self.detect_lockfiles {
            let filename = path.0.rsplit('/').next().unwrap_or(&path.0);
            if LOCKFILE_NAMES.iter().any(|known| known.eq_ignore_ascii_case(filename)) {
                return Some(GeneratedReason::Lockfile {
                    filename: filename.to_owned(),
                });
            }
        }

        if let Some(idx) = self.glob_set.matches(&path.0).into_iter().next() {
            return Some(GeneratedReason::Glob {
                pattern: self.globs[idx].clone(),
            });
        }

        None
    }

    /// Detect generated status from header text (`@generated` or `DO NOT EDIT` in first `header_lines`).
    pub fn detect_content(&self, text: &str) -> Option<GeneratedReason> {
        let mut scanned = 0usize;
        for (idx, line) in text.lines().take(self.header_lines).enumerate() {
            scanned = scanned.saturating_add(line.len() + 1);
            if line.contains("@generated") {
                return Some(GeneratedReason::ContentMarker {
                    marker: "@generated".to_owned(),
                    line: idx + 1,
                });
            }
            if line.to_ascii_lowercase().contains("do not edit") {
                return Some(GeneratedReason::ContentMarker {
                    marker: "DO NOT EDIT".to_owned(),
                    line: idx + 1,
                });
            }
            if scanned >= GENERATED_HEADER_MAX_BYTES {
                break;
            }
        }
        None
    }

    /// Detect generated status from both path and optional file header text.
    pub fn detect(&self, path: &PathKey, header_text: Option<&str>) -> Option<GeneratedReason> {
        self.detect_path(path)
            .or_else(|| header_text.and_then(|text| self.detect_content(text)))
    }
}

/// Patterns without `/` match at any depth (like `.gitignore` basename patterns).
pub(crate) fn normalize_glob_pattern(pattern: &str) -> String {
    let slash_pat = pattern.replace('\\', "/");
    let trimmed = slash_pat.trim_start_matches("./").trim_start_matches('/');
    if trimmed.contains('/') {
        trimmed.to_owned()
    } else {
        format!("**/{trimmed}")
    }
}
