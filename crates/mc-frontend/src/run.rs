//! UI-only counterparts of agent tool events and finish reasons. No backend is connected.

use crate::activity::Activity;

#[derive(Debug, PartialEq)]
pub enum ToolState {
    Running,
    Succeeded,
    Failed,
}

#[derive(Debug, PartialEq)]
pub struct ToolCall {
    /// Matches ToolStarted / ToolArgsDelta / ToolResult's id.
    pub id: String,
    pub name: String,
    pub summary: String,
    pub arguments: String,
    pub output: String,
    pub exit_code: Option<i32>,
    pub state: ToolState,
    pub expanded: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ToolKind {
    Read,
    Run,
    Edit,
    Search,
    Delegate,
    Other,
}

impl ToolKind {
    pub fn from_name(name: &str) -> Self {
        match name {
            "read" => Self::Read,
            "run" => Self::Run,
            "edit" | "write" => Self::Edit,
            "search" => Self::Search,
            "delegate" => Self::Delegate,
            _ => Self::Other,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Read => "Read",
            Self::Run => "Ran",
            Self::Edit => "Edited",
            Self::Search => "Searched",
            Self::Delegate => "Delegated",
            Self::Other => "Used",
        }
    }

    pub fn running(self) -> (&'static str, Activity) {
        match self {
            Self::Read => ("Reading", Activity::Searching),
            Self::Run => ("Running", Activity::Thinking),
            Self::Edit => ("Editing", Activity::Editing),
            Self::Search => ("Searching", Activity::Searching),
            Self::Delegate => ("Delegating", Activity::Subagent),
            Self::Other => ("Working with", Activity::Thinking),
        }
    }

    fn summary_words(self) -> (&'static str, &'static str) {
        match self {
            Self::Read => ("read", "path"),
            Self::Run => ("ran", "command"),
            Self::Edit => ("made", "edit"),
            Self::Search => ("ran", "search"),
            Self::Delegate => ("delegated", "task"),
            Self::Other => ("used", "tool call"),
        }
    }
}

pub fn work_summary<'a>(calls: impl Iterator<Item = &'a ToolCall>) -> Option<String> {
    let mut counts = std::collections::BTreeMap::new();
    for call in calls.filter(|call| call.state == ToolState::Succeeded) {
        *counts.entry(ToolKind::from_name(&call.name)).or_insert(0) += 1;
    }
    if counts.is_empty() {
        return None;
    }
    let parts: Vec<_> = counts
        .into_iter()
        .map(|(kind, count)| {
            let (verb, noun) = kind.summary_words();
            let plural = match (kind, count) {
                (_, 1) => "",
                (ToolKind::Search, _) => "es",
                _ => "s",
            };
            format!("{verb} {count} {noun}{plural}")
        })
        .collect();
    Some(format!("Worked: {}", parts.join(", ")))
}

// Keep the real backend's vocabulary, including outcomes not yet in the mock chats.
#[expect(dead_code, reason = "UI mirror of mc_agent::BudgetKind for later event binding")]
#[derive(Debug, PartialEq)]
pub enum BudgetKind {
    Usd,
    Tokens,
    Turns,
}

#[expect(dead_code, reason = "UI mirror of mc_agent::FinishReason for later event binding")]
#[derive(Debug, PartialEq)]
pub enum FinishReason {
    Done,
    Interrupted,
    Budget(BudgetKind),
    Refused,
    Truncated,
    NeedsUser(String),
    Error(String),
}

impl FinishReason {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Done => "Finished",
            Self::Interrupted => "Stopped by user",
            Self::Budget(BudgetKind::Usd) => "Cost budget reached",
            Self::Budget(BudgetKind::Tokens) => "Token budget reached",
            Self::Budget(BudgetKind::Turns) => "Turn limit reached",
            Self::Refused => "Refused",
            Self::Truncated => "Output limit reached",
            Self::NeedsUser(_) => "Blocked — needs your input",
            // The backend also uses Error for unrecoverable guard failures.
            Self::Error(_) => "Provider or agent error",
        }
    }

    pub fn can_resume(&self) -> bool {
        matches!(
            self,
            Self::Interrupted | Self::Budget(_) | Self::Truncated | Self::NeedsUser(_) | Self::Error(_)
        )
    }
}

/// Bound both line count and bytes before layout, including a single huge line.
pub fn bounded(text: &str) -> String {
    const MAX_LINES: usize = 120;
    const MAX_BYTES: usize = 12_000;
    let mut end = text.len().min(MAX_BYTES);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    if let Some((index, _)) = text[..end].match_indices('\n').nth(MAX_LINES - 1) {
        end = index;
    }
    let mut shown = text[..end].to_owned();
    if end < text.len() {
        shown.push_str("\n[truncated for display]");
    }
    shown
}

#[cfg(test)]
mod tests {
    use super::bounded;

    #[test]
    fn output_caps_lines_and_long_unicode_without_losing_short_results() {
        assert_eq!(bounded("exit 0\nall tests passed"), "exit 0\nall tests passed");
        let lines = bounded(&"line\n".repeat(200));
        assert!(lines.lines().count() <= 121);
        assert!(lines.ends_with("[truncated for display]"));
        let unicode = bounded(&"€".repeat(5_000));
        assert!(unicode.starts_with('€'));
        assert!(unicode.ends_with("[truncated for display]"));
        assert!(unicode.len() < 12_100);
    }
}
