//! Context compaction policy, boundary planning, summary formatting, and seen-set invalidation (PLAN.md §11, §28.7).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use mc_llm::{ContentBlock, Message};
use serde_json::Value;

use crate::transcript::{AssistantBlock, CompactionRecord, Entry, EvidenceHandle, Transcript, WireFormat};

/// Default context fraction that triggers a ranged-read nudge (PLAN.md §11.1).
pub const DEFAULT_NUDGE_FRACTION: f64 = 0.40;
/// Default context fraction that triggers compaction at a turn boundary (PLAN.md §11.1).
pub const DEFAULT_COMPACT_FRACTION: f64 = 0.80;

const MAX_BULLETS: usize = 8;
const MAX_LINE_CHARS: usize = 160;
const MAX_TASK_CHARS: usize = 400;

/// Thresholds and retention policy for automatic and manual compaction.
#[derive(Clone, Debug, PartialEq)]
pub struct CompactionConfig {
    /// Active model's context window in tokens. `None` disables automatic threshold triggers.
    pub context_window: Option<u32>,
    /// Context fraction at which a one-shot ranged-read nudge is emitted (§11.1: 0.40).
    pub nudge_fraction: f64,
    /// Context fraction at which compaction runs at a turn boundary (§11.1: 0.80).
    pub compact_fraction: f64,
    /// Minimum number of recent user turns (`Entry::User` / `Entry::UserBlocks`) kept uncompacted.
    pub keep_recent_user_turns: usize,
    /// Trailing entries kept uncompacted when compacting inside a single user turn.
    pub keep_recent_entries: usize,
    /// Minimum number of newly compacted entries required before automatic compaction runs.
    pub min_compact_entries: usize,
}

impl Default for CompactionConfig {
    fn default() -> Self {
        Self {
            context_window: None,
            nudge_fraction: DEFAULT_NUDGE_FRACTION,
            compact_fraction: DEFAULT_COMPACT_FRACTION,
            keep_recent_user_turns: 1,
            keep_recent_entries: 4,
            min_compact_entries: 2,
        }
    }
}

/// Outcome of a compaction attempt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CompactionOutcome {
    /// An `Entry::Compaction` record was appended covering `[from, to)`.
    Compacted {
        from: usize,
        to: usize,
        forgotten_evidence: usize,
    },
    /// Threshold was not reached or no valid compactable range met the minimum size.
    NotNeeded,
    /// Compaction was conservatively deferred because a safety invariant could not be enforced.
    Deferred { reason: String },
}

/// Result of enforcing seen-set invalidation in an external snapshot store (PLAN.md §11.3, §28.7).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InvalidationOutcome {
    /// All file evidence leaving the live context is forgotten (or verified absent from the store).
    Enforced,
    /// Invalidation could not be verified or applied; caller must defer compaction.
    Deferred { reason: String },
}

/// Host hook that synchronizes seen-line visibility with compaction (PLAN.md §11.3, §28.7).
pub trait SeenInvalidator: Send + Sync {
    /// Marks `forgotten` file versions as forgotten while preserving or restoring visibility for `still_live`.
    ///
    /// `untracked_file_paths` lists workspace paths touched by file tools in `[from, to)` that did not
    /// attach explicit `EvidenceHandle`s (e.g., after transcript restore or from an untracked tool).
    fn invalidate_compacted(
        &self,
        forgotten: &[EvidenceHandle],
        still_live: &[EvidenceHandle],
        untracked_file_paths: &[String],
    ) -> InvalidationOutcome;
}

/// Per-entry evidence captured from `ToolResult`s at execution time.
#[derive(Clone, Debug, Default)]
pub(crate) struct TrackedEntryEvidence {
    pub handles: Vec<EvidenceHandle>,
    pub untracked_paths: Vec<String>,
}

/// Plans a pair-safe compaction range `[from, to)` that preserves recent user intent.
pub fn plan_compaction_range(
    transcript: &Transcript,
    cfg: &CompactionConfig,
    min_entries: usize,
) -> Option<(usize, usize)> {
    let entries = transcript.entries();
    if entries.len() < 2 {
        return None;
    }

    let live = transcript.live_indices();
    let live_users: Vec<usize> = live
        .iter()
        .copied()
        .filter(|&i| matches!(entries[i], Entry::User(_) | Entry::UserBlocks(_)))
        .collect();

    let (mut from, mut cut) = if live_users.len() > cfg.keep_recent_user_turns && cfg.keep_recent_user_turns > 0 {
        let cut = live_users[live_users.len() - cfg.keep_recent_user_turns];
        (0usize, cut)
    } else {
        let first_user = live_users.first().copied();
        let from = if cfg.keep_recent_user_turns > 0 {
            first_user.map(|u| u + 1).unwrap_or(0)
        } else {
            0
        };
        let cut = entries.len().saturating_sub(cfg.keep_recent_entries);
        (from, cut)
    };

    if from >= cut {
        return None;
    }

    // Never start on an orphaned ToolResults entry.
    while from < cut && matches!(entries[from], Entry::ToolResults { .. }) {
        from += 1;
    }

    // If `from..cut` would overlap an existing active compaction whose `from < from`, adjust `from`
    // backward only if safe, or forward past that compaction entry.
    for (idx, entry) in entries[..cut].iter().enumerate() {
        if idx >= from
            && let Entry::Compaction(inner) = entry
            && inner.from < from
        {
            if inner.from == 0 && cfg.keep_recent_user_turns > 0 && live_users.first() == Some(&0) {
                from = idx + 1;
            } else {
                from = inner.from;
            }
        }
    }

    while cut > from {
        if transcript.validate_compaction_range(from, cut, entries.len()).is_ok() {
            break;
        }
        cut -= 1;
    }

    if cut <= from {
        return None;
    }

    let new_entries = (from..cut)
        .filter(|&i| !transcript.is_compacted(i) && !matches!(entries[i], Entry::Compaction(_)))
        .count();
    if new_entries < min_entries.max(1) {
        return None;
    }

    Some((from, cut))
}

/// Extracted file evidence and untracked file-tool paths for a candidate compaction `[from, to)`.
pub(crate) struct CollectedEvidence {
    /// All handles leaving live context (for `SeenInvalidator`).
    pub forgotten: Vec<EvidenceHandle>,
    /// All handles still live in `[to..)` (for `SeenInvalidator`).
    pub still_live: Vec<EvidenceHandle>,
    /// Handles preserved in `CompactionRecord::evidence` (includes subsumed records).
    pub record_evidence: Vec<EvidenceHandle>,
    /// File paths touched by file tools in `[from, to)` without explicit `EvidenceHandle`s.
    pub untracked_file_paths: Vec<String>,
}

pub(crate) fn collect_evidence(
    transcript: &Transcript,
    from: usize,
    to: usize,
    evidence_by_entry: &HashMap<usize, TrackedEntryEvidence>,
) -> CollectedEvidence {
    let entries = transcript.entries();
    let end = to.min(entries.len());
    let start = from.min(end);

    let mut forgotten = Vec::new();
    let mut record_evidence = Vec::new();
    let mut untracked_paths = BTreeSet::new();

    for idx in start..end {
        match &entries[idx] {
            Entry::Compaction(inner) => {
                record_evidence.extend(inner.evidence.iter().cloned());
            }
            Entry::ToolResults { results, .. } => {
                if transcript.is_compacted(idx) {
                    continue;
                }
                if let Some(tracked) = evidence_by_entry.get(&idx) {
                    forgotten.extend(tracked.handles.iter().cloned());
                    record_evidence.extend(tracked.handles.iter().cloned());
                    untracked_paths.extend(tracked.untracked_paths.iter().cloned());
                    continue;
                }
                if idx > 0
                    && let Entry::Assistant(blocks) = &entries[idx - 1]
                {
                    let calls: Vec<_> = blocks
                        .iter()
                        .filter_map(|b| match b {
                            AssistantBlock::Call(c) => Some(c),
                            _ => None,
                        })
                        .collect();
                    for (call_idx, call) in calls.into_iter().enumerate() {
                        if !is_file_evidence_tool(&call.name) {
                            continue;
                        }
                        let is_err = results.get(call_idx).is_some_and(|r| r.is_error);
                        // `edit` can reveal unseen lines even when returning an error.
                        if is_err && call.name != "edit" {
                            continue;
                        }
                        let paths = extract_paths_from_args(&call.name, &call.args);
                        if paths.is_empty() {
                            untracked_paths.insert("<unknown>".to_owned());
                        } else {
                            untracked_paths.extend(paths);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    let mut still_live = Vec::new();
    for (idx, entry) in entries.iter().enumerate().skip(end) {
        if !transcript.is_compacted(idx)
            && matches!(entry, Entry::ToolResults { .. })
            && let Some(tracked) = evidence_by_entry.get(&idx)
        {
            still_live.extend(tracked.handles.iter().cloned());
        }
    }

    CollectedEvidence {
        forgotten: merge_evidence(forgotten),
        still_live: merge_evidence(still_live),
        record_evidence: merge_evidence(record_evidence),
        untracked_file_paths: untracked_paths.into_iter().collect(),
    }
}

/// Builds a [`CompactionRecord`] for `[from, to)` following PLAN.md §11.4 and §28.7.
pub(crate) fn build_compaction_record(
    transcript: &Transcript,
    from: usize,
    to: usize,
    evidence: Vec<EvidenceHandle>,
    replay_opaque_from: usize,
    wire: WireFormat,
    model: &str,
) -> CompactionRecord {
    let entries = transcript.entries();
    let end = to.min(entries.len());
    let start = from.min(end);

    let mut task_lines = Vec::new();
    let mut done_lines = Vec::new();
    let mut open_lines = Vec::new();
    let mut handles = BTreeSet::new();

    for (idx, entry) in entries.iter().enumerate().take(end).skip(start) {
        if transcript.is_compacted(idx) && !matches!(entry, Entry::Compaction(_)) {
            continue;
        }
        match entry {
            Entry::Compaction(inner) => {
                for handle in &inner.handles {
                    handles.insert(handle.clone());
                }
                if let Some(prev_task) = extract_section(&inner.summary, "## Task") {
                    push_unique(&mut task_lines, &prev_task, MAX_TASK_CHARS);
                }
                if let Some(prev_done) = extract_section(&inner.summary, "## Done") {
                    for line in prev_done.lines() {
                        let trimmed = line.trim().trim_start_matches('-').trim();
                        if !trimmed.is_empty() && done_lines.len() < MAX_BULLETS {
                            push_unique(&mut done_lines, trimmed, MAX_LINE_CHARS);
                        }
                    }
                }
            }
            Entry::User(text) => {
                push_unique(&mut task_lines, text, MAX_TASK_CHARS);
            }
            Entry::UserBlocks(blocks) => {
                for block in blocks {
                    if let ContentBlock::Text(text) = block {
                        push_unique(&mut task_lines, text, MAX_TASK_CHARS);
                    }
                }
            }
            Entry::Assistant(blocks) => {
                let mut call_names = Vec::new();
                let mut text_buf = String::new();
                for block in blocks {
                    match block {
                        AssistantBlock::Text(t) => text_buf.push_str(t),
                        AssistantBlock::Call(c) => call_names.push(c.name.as_str()),
                        AssistantBlock::Thinking(_) => {}
                    }
                }
                if !text_buf.trim().is_empty() && done_lines.len() < MAX_BULLETS {
                    push_unique(&mut done_lines, text_buf.trim(), MAX_LINE_CHARS);
                }
                if !call_names.is_empty() && done_lines.len() < MAX_BULLETS {
                    let summary = format!("called {}", call_names.join(", "));
                    push_unique(&mut done_lines, &summary, MAX_LINE_CHARS);
                }
            }
            Entry::ToolResults { results, notes } => {
                for r in results {
                    extract_handles(&r.text, &mut handles);
                    if r.is_error && open_lines.len() < MAX_BULLETS {
                        push_unique(
                            &mut open_lines,
                            &format!("error ({}): {}", r.id, r.text),
                            MAX_LINE_CHARS,
                        );
                    }
                }
                for note in notes {
                    if open_lines.len() < MAX_BULLETS {
                        push_unique(&mut open_lines, &format!("steer: {note}"), MAX_LINE_CHARS);
                    }
                }
            }
            Entry::System(note) => {
                if open_lines.len() < MAX_BULLETS {
                    push_unique(&mut open_lines, note, MAX_LINE_CHARS);
                }
            }
        }
    }

    if task_lines.is_empty() {
        // Single-user-turn compaction: reference the preserved user intent before `from` without duplicating
        // huge prompts.
        for idx in (0..start).rev() {
            if !transcript.is_compacted(idx) {
                match &entries[idx] {
                    Entry::User(text) => {
                        push_unique(&mut task_lines, text, MAX_TASK_CHARS);
                        break;
                    }
                    Entry::UserBlocks(blocks) => {
                        if let Some(ContentBlock::Text(text)) =
                            blocks.iter().find(|b| matches!(b, ContentBlock::Text(_)))
                        {
                            push_unique(&mut task_lines, text, MAX_TASK_CHARS);
                            break;
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    let mut summary = String::new();
    summary.push_str("## Task\n");
    if task_lines.is_empty() {
        summary.push_str("Continue active session task.");
    } else {
        summary.push_str(&task_lines.join("\n"));
    }

    summary.push_str("\n## Done\n");
    if done_lines.is_empty() {
        summary.push_str("- Prior turns summarized.");
    } else {
        for line in &done_lines {
            summary.push_str("- ");
            summary.push_str(line);
            summary.push('\n');
        }
        summary.pop();
    }

    summary.push_str("\n## Open\n");
    if open_lines.is_empty() {
        summary.push_str("- Continue with remaining work.");
    } else {
        for line in &open_lines {
            summary.push_str("- ");
            summary.push_str(line);
            summary.push('\n');
        }
        summary.pop();
    }

    if !evidence.is_empty() {
        summary.push_str("\n## Files in play\n");
        for (i, e) in evidence.iter().enumerate() {
            if i > 0 {
                summary.push('\n');
            }
            summary.push_str(&format!("{}#{}", e.path, e.format_tag()));
            if !e.ranges.is_empty() {
                let ranges = e
                    .ranges
                    .iter()
                    .map(|(a, b)| if a == b { a.to_string() } else { format!("{a}-{b}") })
                    .collect::<Vec<_>>()
                    .join(", ");
                summary.push_str(&format!("  · relevant: {ranges}"));
            }
        }
    }

    let retained_opaque = transcript.collect_opaque_for(start, end, replay_opaque_from, wire, Some(model));
    let retained_format = (!retained_opaque.is_empty()).then_some(wire);
    let retained_model = (!retained_opaque.is_empty()).then(|| model.to_owned());

    CompactionRecord {
        from: start,
        to: end,
        summary,
        evidence,
        handles: handles.into_iter().collect(),
        retained_opaque,
        retained_format,
        retained_model,
    }
}

/// Estimates the token count of the live lowered transcript plus `preamble_tokens`.
pub(crate) fn estimate_live_tokens(
    transcript: &Transcript,
    wire: WireFormat,
    replay_opaque_from: usize,
    model: Option<&str>,
    preamble_tokens: u32,
    count: impl Fn(&str) -> u32,
) -> u32 {
    let mut total = preamble_tokens;
    for msg in transcript.lower_for(wire, replay_opaque_from, model) {
        match msg {
            Message::User { content } | Message::Assistant { content } => {
                for block in content {
                    total = total.saturating_add(count_block(&block, &count));
                }
            }
            Message::ToolResult { content, .. } | Message::System { content } => {
                total = total.saturating_add(count(&content));
            }
            Message::ToolResults { results, content } => {
                for r in results {
                    total = total.saturating_add(count(&r.content));
                }
                for block in content {
                    total = total.saturating_add(count_block(&block, &count));
                }
            }
        }
    }
    total
}

fn count_block(block: &ContentBlock, count: &impl Fn(&str) -> u32) -> u32 {
    match block {
        ContentBlock::Text(t) => count(t),
        ContentBlock::ToolUse { name, input, .. } => count(name).saturating_add(count(&input.to_string())),
        ContentBlock::Image { .. } => 256,
        ContentBlock::Opaque(o) => count(&o.value.to_string()),
    }
}

pub(crate) fn is_file_evidence_tool(name: &str) -> bool {
    matches!(name, "read" | "search" | "edit" | "write")
}

pub(crate) fn extract_paths_from_args(tool_name: &str, args: &Value) -> Vec<String> {
    match tool_name {
        "read" | "write" | "search" => {
            let Some(raw) = args.get("path").and_then(Value::as_str) else {
                return Vec::new();
            };
            raw.split(';')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|part| {
                    // Strip `:1-10`, `:outline`, `:sym:...` suffix when present.
                    part.split(':').next().unwrap_or(part).trim().to_owned()
                })
                .filter(|s| !s.is_empty())
                .collect()
        }
        "edit" => {
            let Some(input) = args.get("input").and_then(Value::as_str) else {
                return Vec::new();
            };
            let patch = mc_patch::parse(input);
            patch.sections.into_iter().map(|s| s.path).collect()
        }
        _ => Vec::new(),
    }
}

fn merge_evidence(handles: Vec<EvidenceHandle>) -> Vec<EvidenceHandle> {
    let mut map: BTreeMap<(String, u32, u16), BTreeSet<(u32, u32)>> = BTreeMap::new();
    for h in handles {
        let entry = map.entry((h.path, h.version_id, h.tag)).or_default();
        for &(a, b) in &h.ranges {
            if a > 0 && b >= a {
                entry.insert((a, b));
            }
        }
    }
    map.into_iter()
        .map(|((path, version_id, tag), raw_ranges)| EvidenceHandle {
            path,
            version_id,
            tag,
            ranges: coalesce_ranges(raw_ranges),
        })
        .collect()
}

fn coalesce_ranges(sorted: BTreeSet<(u32, u32)>) -> Vec<(u32, u32)> {
    let mut out: Vec<(u32, u32)> = Vec::new();
    for (s, e) in sorted {
        if let Some(last) = out.last_mut()
            && s <= last.1.saturating_add(1)
        {
            last.1 = last.1.max(e);
            continue;
        }
        out.push((s, e));
    }
    out
}

fn extract_handles(text: &str, out: &mut BTreeSet<String>) {
    for prefix in ["out://", "job://"] {
        let mut rest = text;
        while let Some(pos) = rest.find(prefix) {
            let after = &rest[pos + prefix.len()..];
            let digits_len = after.bytes().take_while(|b| b.is_ascii_digit()).count();
            if digits_len > 0 {
                out.insert(format!("{prefix}{}", &after[..digits_len]));
            }
            rest = &after[digits_len..];
        }
    }
}

fn extract_section(summary: &str, heading: &str) -> Option<String> {
    let start = summary.find(heading)?;
    let after = &summary[start + heading.len()..];
    let after = after.strip_prefix('\n').unwrap_or(after);
    let end = after.find("\n## ").unwrap_or(after.len());
    let body = after[..end].trim();
    (!body.is_empty()).then(|| body.to_owned())
}

fn push_unique(lines: &mut Vec<String>, raw: &str, max_chars: usize) {
    let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        return;
    }
    let clipped = truncate_chars(&collapsed, max_chars);
    if !lines.iter().any(|existing| existing == &clipped) {
        lines.push(clipped);
    }
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transcript::{CallRecord, CallResult};
    use serde_json::json;

    #[test]
    fn planner_keeps_tool_pairs_and_recent_user_intent() {
        let mut t = Transcript::new();
        t.push(Entry::User("first task".into()));
        t.push(Entry::Assistant(vec![AssistantBlock::Call(CallRecord {
            id: "c1".into(),
            name: "calc".into(),
            args: json!({}),
        })]));
        t.push(Entry::ToolResults {
            results: vec![CallResult {
                id: "c1".into(),
                text: "42".into(),
                is_error: false,
            }],
            notes: vec![],
        });
        t.push(Entry::User("recent intent".into()));
        t.push(Entry::Assistant(vec![AssistantBlock::Call(CallRecord {
            id: "c2".into(),
            name: "calc".into(),
            args: json!({}),
        })]));
        t.push(Entry::ToolResults {
            results: vec![CallResult {
                id: "c2".into(),
                text: "99".into(),
                is_error: false,
            }],
            notes: vec![],
        });

        let cfg = CompactionConfig::default();
        assert_eq!(plan_compaction_range(&t, &cfg, 2), Some((0, 3)));
    }

    #[test]
    fn planner_inside_single_user_turn_preserves_opening_user_and_snaps_off_tool_pair() {
        let mut t = Transcript::new();
        t.push(Entry::User("main objective".into()));
        for i in 0..3 {
            let id = format!("c{i}");
            t.push(Entry::Assistant(vec![AssistantBlock::Call(CallRecord {
                id: id.clone(),
                name: "calc".into(),
                args: json!({}),
            })]));
            t.push(Entry::ToolResults {
                results: vec![CallResult {
                    id,
                    text: "ok".into(),
                    is_error: false,
                }],
                notes: vec![],
            });
        }

        // `entries.len() == 7`, `keep_recent_entries = 3` -> initial cut = 4 (inside pair 3..4 -> snaps to 3).
        let cfg = CompactionConfig {
            keep_recent_entries: 3,
            ..CompactionConfig::default()
        };
        assert_eq!(plan_compaction_range(&t, &cfg, 2), Some((1, 3)));
    }

    #[test]
    fn summary_captures_handles_and_evidence_without_opaque_leak() {
        let mut t = Transcript::new();
        t.push(Entry::User("inspect src/lib.rs".into()));
        t.push(Entry::Assistant(vec![
            AssistantBlock::Thinking(mc_llm::OpaqueBlock {
                value: json!({"type": "thinking", "thinking": "SECRET_THOUGHT", "signature": "sig1"}),
            }),
            AssistantBlock::Text("Checked lib.rs".into()),
            AssistantBlock::Call(CallRecord {
                id: "c1".into(),
                name: "run".into(),
                args: json!({"cmd": "cargo test"}),
            }),
        ]));
        t.push(Entry::ToolResults {
            results: vec![CallResult {
                id: "c1".into(),
                text: "failed; see out://12 and job://3".into(),
                is_error: true,
            }],
            notes: vec![],
        });
        let record = build_compaction_record(
            &t,
            0,
            3,
            vec![EvidenceHandle {
                path: "src/lib.rs".into(),
                version_id: 2,
                tag: 0x9F3E,
                ranges: vec![(10, 40)],
            }],
            0,
            WireFormat::Anthropic,
            "claude-test",
        );
        assert!(record.summary.contains("## Task"));
        assert!(record.summary.contains("src/lib.rs#9F3E"));
        assert!(!record.summary.contains("SECRET_THOUGHT"));
        assert_eq!(record.handles, vec!["job://3", "out://12"]);
        assert_eq!(record.retained_opaque.len(), 1);
        assert_eq!(record.retained_format, Some(WireFormat::Anthropic));
        assert_eq!(record.retained_model.as_deref(), Some("claude-test"));
    }
}
