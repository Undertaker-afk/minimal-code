use crate::SearchError;

/// Parsed search options from a comma-separated `opts` string (PLAN.md §7.2.1).
///
/// Supported tokens:
/// - `i`: case-insensitive matching
/// - `F`: fixed string (literal) matching
/// - `w`: whole-word matching
/// - `ctx=N`: include `N` lines of context before and after each match
/// - `files`: return matching file paths only (tree-folded)
/// - `skip=N`: skip the first `N` matches (or files in `files` mode) for pagination
/// - `max=N`: cap results at `N` matches (or files in `files` mode)
/// - `multiline`: allow patterns to match across line boundaries
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchOpts {
    pub ignore_case: bool,
    pub fixed_strings: bool,
    pub word: bool,
    pub ctx: usize,
    pub files: bool,
    pub skip: usize,
    pub max: Option<usize>,
    pub multiline: bool,
}

impl SearchOpts {
    /// Parse a comma-separated option list such as `"i,ctx=2,skip=50"`.
    pub fn parse(raw: &str) -> Result<Self, SearchError> {
        let mut opts = Self::default();
        for token in raw.split(',').map(str::trim).filter(|t| !t.is_empty()) {
            match token {
                "i" => opts.ignore_case = true,
                "F" => opts.fixed_strings = true,
                "w" => opts.word = true,
                "files" => opts.files = true,
                "multiline" => opts.multiline = true,
                _ if token.starts_with("ctx=") => {
                    opts.ctx = parse_usize_opt(token, "ctx=")?;
                }
                _ if token.starts_with("skip=") => {
                    opts.skip = parse_usize_opt(token, "skip=")?;
                }
                _ if token.starts_with("max=") => {
                    let n = parse_usize_opt(token, "max=")?;
                    if n == 0 {
                        return Err(SearchError::InvalidOption("max must be >= 1".to_string()));
                    }
                    opts.max = Some(n);
                }
                _ => {
                    return Err(SearchError::InvalidOption(format!(
                        "unknown option '{token}'"
                    )));
                }
            }
        }
        Ok(opts)
    }
}

fn parse_usize_opt(token: &str, prefix: &str) -> Result<usize, SearchError> {
    let val = token.strip_prefix(prefix).unwrap_or("");
    if val.is_empty() {
        return Err(SearchError::InvalidOption(format!(
            "missing integer value for '{prefix}'"
        )));
    }
    val.parse::<usize>()
        .map_err(|_| SearchError::InvalidOption(format!("invalid integer in '{token}'")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_empty_and_all_flags() {
        assert_eq!(SearchOpts::parse("").unwrap(), SearchOpts::default());
        assert_eq!(SearchOpts::parse(" , ").unwrap(), SearchOpts::default());

        let parsed =
            SearchOpts::parse("i, F, w, ctx=3, files, skip=20, max=10, multiline").unwrap();
        assert_eq!(
            parsed,
            SearchOpts {
                ignore_case: true,
                fixed_strings: true,
                word: true,
                ctx: 3,
                files: true,
                skip: 20,
                max: Some(10),
                multiline: true,
            }
        );
    }

    #[test]
    fn parse_rejects_invalid_options() {
        assert!(SearchOpts::parse("unknown").is_err());
        assert!(SearchOpts::parse("ctx=abc").is_err());
        assert!(SearchOpts::parse("ctx=").is_err());
        assert!(SearchOpts::parse("skip=-1").is_err());
        assert!(SearchOpts::parse("max=0").is_err());
        assert!(SearchOpts::parse("I").is_err());
    }
}
