//! Language registry mapping file extensions and paths to statically linked tree-sitter grammars.

use std::path::Path;

use tree_sitter::Language;

/// Supported languages with statically linked tree-sitter grammars (all MIT-licensed).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Lang {
    Rust,
    TypeScript,
    Tsx,
    JavaScript,
    Python,
    Go,
    Json,
    Toml,
    Markdown,
    Bash,
    C,
    Cpp,
    Yaml,
}

impl Lang {
    /// All supported languages in deterministic order.
    pub fn all() -> &'static [Lang] {
        &[
            Lang::Rust,
            Lang::TypeScript,
            Lang::Tsx,
            Lang::JavaScript,
            Lang::Python,
            Lang::Go,
            Lang::Json,
            Lang::Toml,
            Lang::Markdown,
            Lang::Bash,
            Lang::C,
            Lang::Cpp,
            Lang::Yaml,
        ]
    }

    /// Look up a language by file extension (leading `.` optional, ASCII case-insensitive).
    pub fn from_extension(ext: &str) -> Option<Lang> {
        let ext = ext.strip_prefix('.').unwrap_or(ext);
        if ext.is_empty() {
            return None;
        }
        match ext.to_ascii_lowercase().as_str() {
            "rs" => Some(Lang::Rust),
            "ts" | "mts" | "cts" => Some(Lang::TypeScript),
            "tsx" => Some(Lang::Tsx),
            "js" | "mjs" | "cjs" | "jsx" => Some(Lang::JavaScript),
            "py" | "pyi" | "pyw" => Some(Lang::Python),
            "go" => Some(Lang::Go),
            "json" => Some(Lang::Json),
            "toml" => Some(Lang::Toml),
            "md" | "markdown" => Some(Lang::Markdown),
            "sh" | "bash" => Some(Lang::Bash),
            "c" | "h" => Some(Lang::C),
            "cpp" | "cc" | "cxx" | "hpp" | "hh" | "hxx" => Some(Lang::Cpp),
            "yaml" | "yml" => Some(Lang::Yaml),
            _ => None,
        }
    }

    /// Look up a language from a file path's extension.
    pub fn from_path(path: impl AsRef<Path>) -> Option<Lang> {
        path.as_ref()
            .extension()
            .and_then(|e| e.to_str())
            .and_then(Self::from_extension)
    }

    /// Canonical lowercase language identifier.
    pub fn name(self) -> &'static str {
        match self {
            Lang::Rust => "rust",
            Lang::TypeScript => "typescript",
            Lang::Tsx => "tsx",
            Lang::JavaScript => "javascript",
            Lang::Python => "python",
            Lang::Go => "go",
            Lang::Json => "json",
            Lang::Toml => "toml",
            Lang::Markdown => "markdown",
            Lang::Bash => "bash",
            Lang::C => "c",
            Lang::Cpp => "cpp",
            Lang::Yaml => "yaml",
        }
    }

    /// Recognized file extensions (without leading dot).
    pub fn extensions(self) -> &'static [&'static str] {
        match self {
            Lang::Rust => &["rs"],
            Lang::TypeScript => &["ts", "mts", "cts"],
            Lang::Tsx => &["tsx"],
            Lang::JavaScript => &["js", "mjs", "cjs", "jsx"],
            Lang::Python => &["py", "pyi", "pyw"],
            Lang::Go => &["go"],
            Lang::Json => &["json"],
            Lang::Toml => &["toml"],
            Lang::Markdown => &["md", "markdown"],
            Lang::Bash => &["sh", "bash"],
            Lang::C => &["c", "h"],
            Lang::Cpp => &["cpp", "cc", "cxx", "hpp", "hh", "hxx"],
            Lang::Yaml => &["yaml", "yml"],
        }
    }

    /// Statically linked tree-sitter [`Language`] for this language.
    pub fn language(self) -> Language {
        match self {
            Lang::Rust => tree_sitter_rust::LANGUAGE.into(),
            Lang::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            Lang::Tsx => tree_sitter_typescript::LANGUAGE_TSX.into(),
            Lang::JavaScript => tree_sitter_javascript::LANGUAGE.into(),
            Lang::Python => tree_sitter_python::LANGUAGE.into(),
            Lang::Go => tree_sitter_go::LANGUAGE.into(),
            Lang::Json => tree_sitter_json::LANGUAGE.into(),
            Lang::Toml => tree_sitter_toml_ng::LANGUAGE.into(),
            Lang::Markdown => tree_sitter_md::LANGUAGE.into(),
            Lang::Bash => tree_sitter_bash::LANGUAGE.into(),
            Lang::C => tree_sitter_c::LANGUAGE.into(),
            Lang::Cpp => tree_sitter_cpp::LANGUAGE.into(),
            Lang::Yaml => tree_sitter_yaml::LANGUAGE.into(),
        }
    }

    /// Keyword printed in collapsed import lines (`A-B:<kw> … (K lines)`).
    pub(crate) fn import_keyword(self) -> &'static str {
        match self {
            Lang::Rust => "use",
            Lang::C | Lang::Cpp => "#include",
            Lang::Bash => "source",
            _ => "import",
        }
    }
}
