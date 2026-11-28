//! Frozen system prompt (PLAN.md §9.7): small, RFC-keyed, byte-stable for the whole session.

/// Prompt size variant (`prompt_variant` in `models.toml`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PromptVariant {
    Full,
    /// Unknown models default to this.
    #[default]
    Compact,
}

impl PromptVariant {
    /// Parses the `models.toml` string; unknown values fall back to [`PromptVariant::Compact`].
    pub fn parse(s: &str) -> Self {
        if s.eq_ignore_ascii_case("full") {
            Self::Full
        } else {
            Self::Compact
        }
    }
}

const ROLE: &str = "You are minimal code, a coding agent working in the user's workspace. \
Finish the task with the fewest tokens. The words MUST, SHOULD and MUST NOT are used as in RFC 2119.";

const TOOLS_FULL: &str = "Tools: use `read` and `search` for files, never the shell. \
Batch independent calls in ONE turn. Send ONE `edit` per coherent change set across files. \
MUST NOT re-read a file only to refresh line numbers: edit results carry them. \
MUST NOT repeat a call that failed; change approach.";

const TOOLS_COMPACT: &str = "Use `read`/`search` for files, not the shell. Batch independent calls in one turn. \
One `edit` per change set. Do not re-read just for fresh line numbers. Do not repeat failed calls.";

const STYLE_FULL: &str = "Style: terse progress notes; MUST NOT echo code in prose; final answer states what changed.";
const STYLE_COMPACT: &str = "Terse notes; no code echoes in prose.";

/// Ingredients of the session's system prompt.
#[derive(Clone, Debug, Default)]
pub struct PromptParts {
    pub variant: PromptVariant,
    /// AGENTS.md / CLAUDE.md content found at start.
    pub project_instructions: Option<String>,
    /// Hard size cap for the project instructions in bytes.
    pub max_project_bytes: usize,
}

impl PromptParts {
    pub fn new(variant: PromptVariant) -> Self {
        Self {
            variant,
            project_instructions: None,
            max_project_bytes: 8 * 1024,
        }
    }

    pub fn with_project_instructions(mut self, text: impl Into<String>) -> Self {
        self.project_instructions = Some(text.into());
        self
    }
}

/// Builds the prompt. Contains nothing volatile (no time, no git state): those go in mid-conversation notes.
pub fn build_system_prompt(parts: &PromptParts) -> String {
    let (tools, style) = match parts.variant {
        PromptVariant::Full => (TOOLS_FULL, STYLE_FULL),
        PromptVariant::Compact => (TOOLS_COMPACT, STYLE_COMPACT),
    };
    let mut out = format!("{ROLE}\n\n{tools}\n\n{style}");
    if let Some(text) = parts
        .project_instructions
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
    {
        out.push_str("\n\nProject instructions:\n");
        out.push_str(truncate_at_boundary(text, parts.max_project_bytes));
        if text.len() > parts.max_project_bytes {
            out.push_str("\n[truncated]");
        }
    }
    out
}

fn truncate_at_boundary(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompt_is_deterministic_and_variant_sensitive() {
        let full = PromptParts::new(PromptVariant::Full);
        assert_eq!(build_system_prompt(&full), build_system_prompt(&full));
        assert!(
            build_system_prompt(&full).len() > build_system_prompt(&PromptParts::new(PromptVariant::Compact)).len()
        );
    }

    #[test]
    fn project_instructions_are_capped_on_a_char_boundary() {
        let mut parts = PromptParts::new(PromptVariant::Compact).with_project_instructions("é".repeat(100));
        parts.max_project_bytes = 11;
        let text = build_system_prompt(&parts);
        assert!(text.ends_with("[truncated]"));
        assert!(text.contains(&"é".repeat(5)));
        assert!(!text.contains(&"é".repeat(6)));
    }

    #[test]
    fn variant_parse_defaults_to_compact() {
        assert_eq!(PromptVariant::parse("full"), PromptVariant::Full);
        assert_eq!(PromptVariant::parse("???"), PromptVariant::Compact);
    }
}
