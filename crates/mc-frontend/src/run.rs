//! UI-only counterparts of agent tool events and finish reasons. No backend is connected.

use std::time::SystemTime;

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
/// Keeps the start and the end, where errors usually are, and says what is hidden.
pub fn bounded(text: &str) -> String {
    const MAX_LINES: usize = 120;
    const MAX_BYTES: usize = 12_000;
    const HEAD_LINES: usize = 20;
    const HEAD_BYTES: usize = 2_000;
    if text.len() <= MAX_BYTES && text.matches('\n').count() < MAX_LINES {
        return text.to_owned();
    }
    let mut head = text.len().min(HEAD_BYTES);
    while !text.is_char_boundary(head) {
        head -= 1;
    }
    if let Some((index, _)) = text[..head].match_indices('\n').nth(HEAD_LINES - 1) {
        head = index;
    }
    let mut tail = text.len().saturating_sub(MAX_BYTES - head).max(head);
    while !text.is_char_boundary(tail) {
        tail += 1;
    }
    if let Some((index, _)) = text[tail..].rmatch_indices('\n').nth(MAX_LINES - HEAD_LINES - 1) {
        tail += index + 1;
    }
    let note = match text[head..tail].matches('\n').count().saturating_sub(1) {
        0 => "[… part of a long line hidden …]".to_owned(),
        1 => "[… 1 line hidden …]".to_owned(),
        lines => format!("[… {lines} lines hidden …]"),
    };
    format!("{}\n{note}\n{}", &text[..head], &text[tail..])
}

/// "src/parser.rs" → ("parser.rs", "src"): the name to show bright, its folder muted.
pub fn split_path(path: &str) -> (&str, &str) {
    match path.rsplit_once(['/', '\\']) {
        Some((folder, name)) if !name.is_empty() => (name, folder),
        _ => (path, ""),
    }
}

/// When a run ended, in local time; the date only when it was not today.
pub fn end_time(at: SystemTime, now: SystemTime) -> String {
    let at = chrono::DateTime::<chrono::Local>::from(at);
    if at.date_naive() == chrono::DateTime::<chrono::Local>::from(now).date_naive() {
        at.format("%H:%M").to_string()
    } else {
        at.format("%b %-d, %H:%M").to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::{bounded, end_time, split_path};
    use std::time::{Duration, SystemTime};

    #[test]
    fn output_caps_lines_and_long_unicode_without_losing_short_results() {
        assert_eq!(bounded("exit 0\nall tests passed"), "exit 0\nall tests passed");
        let lines = bounded(&"line\n".repeat(200));
        assert!(lines.lines().count() <= 121);
        assert!(lines.contains("\n[… 81 lines hidden …]\n"), "{lines}");
        let unicode = bounded(&"€".repeat(5_000));
        assert!(unicode.starts_with('€'));
        assert!(unicode.ends_with('€'));
        assert!(unicode.contains("[… part of a long line hidden …]"));
        assert!(unicode.len() < 12_100);
    }

    #[test]
    fn output_keeps_the_last_lines_where_errors_are() {
        let shown = bounded(&format!("first\n{}error: boom", "ok\n".repeat(500)));
        assert!(shown.starts_with("first\nok\n"));
        assert!(shown.ends_with("\nok\nerror: boom"), "{shown}");
        assert!(shown.lines().count() <= 121);
    }

    #[test]
    fn paths_split_into_name_and_folder() {
        assert_eq!(split_path("src/parser.rs"), ("parser.rs", "src"));
        assert_eq!(split_path(r"C:\code\main.rs"), ("main.rs", r"C:\code"));
        assert_eq!(split_path("Cargo.toml"), ("Cargo.toml", ""));
    }

    #[test]
    fn end_time_adds_the_date_only_for_other_days() {
        let now = SystemTime::now();
        assert_eq!(end_time(now, now).len(), 5);
        assert!(end_time(now - Duration::from_secs(3 * 24 * 3600), now).contains(", "));
    }
}
