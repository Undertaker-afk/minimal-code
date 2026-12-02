//! Words and display limits for the backend's tool rows and finish reasons.

use std::time::SystemTime;

use mc_runtime::{BudgetKind, DisplayRow, FinishReason, ToolRow, ToolRowState};
use serde_json::Value;

use crate::activity::Activity;

/// Streaming its arguments or executing: the step is not done yet.
pub fn is_running(tool: &ToolRow) -> bool {
    matches!(tool.state, ToolRowState::Streaming | ToolRowState::Running)
}

/// What a tool call works on, read from its arguments: a path, a command or a
/// pattern. Empty while the arguments are still streaming.
pub fn summary(name: &str, arguments: &str) -> String {
    let Ok(args) = serde_json::from_str::<Value>(arguments) else {
        return String::new();
    };
    let field = |key: &str| args.get(key).and_then(Value::as_str);
    let target = match name {
        "run" => field("cmd"),
        "search" => field("pattern"),
        // A LinePatch starts with its file: `[src/parser.rs#7C1E]`.
        "edit" => field("input").and_then(|input| input.strip_prefix('[')?.split(['#', ']']).next()),
        _ => field("path"),
    };
    target.unwrap_or_default().to_owned()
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

pub fn work_summary<'a>(calls: impl Iterator<Item = &'a ToolRow>) -> Option<String> {
    let mut counts = std::collections::BTreeMap::new();
    for call in calls.filter(|call| call.state == ToolRowState::Succeeded) {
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

pub fn finish_label(reason: &FinishReason) -> &'static str {
    match reason {
        FinishReason::Done => "Finished",
        FinishReason::Interrupted => "Stopped by user",
        FinishReason::Budget(BudgetKind::Usd) => "Cost budget reached",
        FinishReason::Budget(BudgetKind::Tokens) => "Token budget reached",
        FinishReason::Budget(BudgetKind::Turns) => "Turn limit reached",
        FinishReason::Refused => "Refused",
        FinishReason::Truncated => "Output limit reached",
        FinishReason::NeedsUser(_) => "Blocked — needs your input",
        // The backend also uses Error for unrecoverable guard failures.
        FinishReason::Error(_) => "Provider or agent error",
    }
}

/// The backend's `finish_can_continue` rule.
pub fn can_resume(reason: &FinishReason) -> bool {
    matches!(
        reason,
        FinishReason::Interrupted
            | FinishReason::Budget(_)
            | FinishReason::Truncated
            | FinishReason::NeedsUser(_)
            | FinishReason::Error(_)
    )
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

/// A command the agent ran since the person last wrote, and whether it passed.
#[derive(Debug, PartialEq, Eq)]
pub struct Check {
    pub command: String,
    pub passed: bool,
}

/// The evidence under a run's changes: each command of the latest turn that
/// finished, by its exit code, so a failing test never shows as passed. A
/// command run again counts with its last result, at its last place.
pub fn checks(rows: &[DisplayRow]) -> Vec<Check> {
    let start = rows
        .iter()
        .rposition(|row| matches!(row, DisplayRow::User { .. }))
        .map_or(0, |index| index + 1);
    let mut found: Vec<Check> = Vec::new();
    for row in &rows[start..] {
        let DisplayRow::Tool(call) = row else { continue };
        if ToolKind::from_name(&call.name) != ToolKind::Run
            || !matches!(call.state, ToolRowState::Succeeded | ToolRowState::Failed)
        {
            continue;
        }
        let command = call
            .executed
            .clone()
            .unwrap_or_else(|| summary(&call.name, &call.arguments));
        if command.is_empty() {
            continue;
        }
        let passed = call.state == ToolRowState::Succeeded && !call.is_error && call.exit_code == Some(0);
        found.retain(|check| check.command != command);
        found.push(Check { command, passed });
    }
    found
}

#[cfg(test)]
mod tests {
    use super::{Check, bounded, can_resume, checks, end_time, finish_label, split_path, summary, work_summary};
    use mc_runtime::{BudgetKind, DisplayRow, FinishReason, ToolRow, ToolRowState, UserKind};
    use std::time::{Duration, SystemTime};

    fn call(name: &str, state: ToolRowState) -> ToolRow {
        ToolRow {
            call_id: format!("call-{name}"),
            name: name.to_owned(),
            state,
            arguments: String::new(),
            output: String::new(),
            is_error: false,
            exit_code: None,
            elapsed: None,
            command_state: None,
            executed: None,
            truncated: false,
            tokens: None,
            preview: None,
        }
    }

    #[test]
    fn the_work_summary_counts_only_finished_calls_by_kind_with_the_right_plural() {
        let done = ToolRowState::Succeeded;
        assert_eq!(work_summary([].iter()), None);
        assert_eq!(
            work_summary([call("read", done)].iter()).as_deref(),
            Some("Worked: read 1 path")
        );
        assert_eq!(
            work_summary([call("read", done), call("read", done), call("run", done)].iter()).as_deref(),
            Some("Worked: read 2 paths, ran 1 command")
        );
        // "search" is the one noun that takes "es".
        assert_eq!(
            work_summary([call("search", done), call("search", done)].iter()).as_deref(),
            Some("Worked: ran 2 searches")
        );
        // A call that is still running or failed is not work done.
        assert_eq!(work_summary([call("read", ToolRowState::Running)].iter()), None);
        assert_eq!(
            work_summary([call("read", done), call("run", ToolRowState::Running)].iter()).as_deref(),
            Some("Worked: read 1 path")
        );
    }

    #[test]
    fn every_ending_has_a_label_and_only_the_right_ones_can_resume() {
        let endings = [
            (FinishReason::Done, "Finished", false),
            (FinishReason::Interrupted, "Stopped by user", true),
            (FinishReason::Budget(BudgetKind::Usd), "Cost budget reached", true),
            (FinishReason::Budget(BudgetKind::Tokens), "Token budget reached", true),
            (FinishReason::Budget(BudgetKind::Turns), "Turn limit reached", true),
            (FinishReason::Refused, "Refused", false),
            (FinishReason::Truncated, "Output limit reached", true),
            (
                FinishReason::NeedsUser("why".into()),
                "Blocked — needs your input",
                true,
            ),
            (FinishReason::Error("boom".into()), "Provider or agent error", true),
        ];
        for (reason, label, resumable) in endings {
            assert_eq!(finish_label(&reason), label, "{reason:?}");
            assert_eq!(can_resume(&reason), resumable, "{reason:?}");
        }
    }

    #[test]
    fn the_summary_is_the_path_command_or_pattern_from_the_arguments() {
        assert_eq!(summary("read", r#"{"path":"src/a.rs"}"#), "src/a.rs");
        assert_eq!(summary("write", r#"{"path":"b.txt","content":"x"}"#), "b.txt");
        assert_eq!(summary("run", r#"{"cmd":"cargo test"}"#), "cargo test");
        assert_eq!(summary("search", r#"{"pattern":"fn main"}"#), "fn main");
        assert_eq!(
            summary("edit", r#"{"input":"[src/p.rs#7C1E]\nPUT 1.=1:\n+x\n"}"#),
            "src/p.rs"
        );
        // Still streaming, or not what the tool expects.
        assert_eq!(summary("read", r#"{"path":"src/a"#), "");
        assert_eq!(summary("edit", r#"{"input":"PUT"}"#), "");
    }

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

    #[test]
    fn checks_follow_exit_codes_and_only_the_latest_turn() {
        let ran = |cmd: &str, code: Option<i32>, state| {
            let mut row = call("run", state);
            row.arguments = format!(r#"{{"cmd":"{cmd}"}}"#);
            row.exit_code = code;
            DisplayRow::Tool(row)
        };
        let user = || DisplayRow::User {
            text: "go".into(),
            kind: UserKind::Prompt,
        };
        let rows = vec![
            ran("old", Some(0), ToolRowState::Succeeded),
            user(),
            ran("cargo test", Some(101), ToolRowState::Succeeded),
            DisplayRow::Tool(call("read", ToolRowState::Succeeded)),
            ran("cargo clippy", Some(0), ToolRowState::Succeeded),
            ran("cargo test", Some(0), ToolRowState::Succeeded),
            ran("still running", None, ToolRowState::Running),
        ];
        assert_eq!(
            checks(&rows),
            vec![
                Check {
                    command: "cargo clippy".into(),
                    passed: true
                },
                Check {
                    command: "cargo test".into(),
                    passed: true
                },
            ]
        );
        // A non-zero exit code fails even when the tool call itself succeeded.
        assert_eq!(
            checks(&[ran("cargo test", Some(1), ToolRowState::Succeeded)]),
            vec![Check {
                command: "cargo test".into(),
                passed: false
            }]
        );
    }
}
