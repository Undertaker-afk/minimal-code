//! Append-only transcript (D8) and its lowering to `mc-llm` messages.
//!
//! The loop keeps richer entries and lowers them in exactly one place ([`Transcript::lower`]).

use mc_llm::{ContentBlock, Message, OpaqueBlock, ToolResultBlock};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The agent's transcript format for provider-specific opaque blocks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum WireFormat {
    /// Anthropic Messages: `tool_use` blocks in the assistant message; ALL results (plus steer notes) in ONE
    /// user message of `tool_result` blocks.
    #[default]
    Anthropic,
    /// OpenAI Responses: `function_call` / `function_call_output` items.
    Responses,
}

/// One tool call the model made.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CallRecord {
    pub id: String,
    pub name: String,
    /// Parsed arguments (`{}` when the model's JSON was invalid).
    pub args: Value,
}

/// One block of an assistant message, in arrival order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssistantBlock {
    /// Opaque provider block (thinking signature, encrypted reasoning): replayed verbatim.
    Thinking(OpaqueBlock),
    Text(String),
    Call(CallRecord),
}

/// The result of one call as the model sees it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CallResult {
    pub id: String,
    pub text: String,
    pub is_error: bool,
}

/// A file-version handle that survives compaction as auditable evidence (PLAN.md §11.4, §28.7).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvidenceHandle {
    pub path: String,
    pub version_id: u32,
    pub tag: u16,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ranges: Vec<(u32, u32)>,
}

impl EvidenceHandle {
    /// Four-digit uppercase hex tag (PLAN.md §8.3).
    pub fn format_tag(&self) -> String {
        format!("{:04X}", self.tag)
    }
}

/// A compacted transcript range and its replay-safe summary (PLAN.md §11.4, §28.7).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CompactionRecord {
    /// Inclusive-exclusive entry indices `[from, to)` in the transcript at compaction time.
    pub from: usize,
    pub to: usize,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<EvidenceHandle>,
    /// Non-file handles (for example `out://N`, `job://N`) preserved across compaction (PLAN.md §11.5).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub handles: Vec<String>,
    /// Opaque/provider blocks retained verbatim for provider-scoped replay.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub retained_opaque: Vec<OpaqueBlock>,
    /// Provider wire format that produced `retained_opaque`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retained_format: Option<WireFormat>,
    /// Model identifier that produced `retained_opaque`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retained_model: Option<String>,
}

/// One transcript entry. Serializable so hosts can persist a conversation and resume it (PLAN.md §21.8).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Entry {
    User(String),
    /// A user turn with richer content (for example an attached image alongside its prompt text). Lowered to a
    /// single `Message::User` with the blocks in order.
    UserBlocks(Vec<ContentBlock>),
    Assistant(Vec<AssistantBlock>),
    /// Results of every call of the preceding assistant message (one message), plus steer notes delivered with
    /// them.
    ToolResults {
        results: Vec<CallResult>,
        notes: Vec<String>,
    },
    /// Mid-conversation operator note (runaway stop, truncation, ...).
    System(String),
    /// Append-only compaction summary (PLAN.md §11, §28.7).
    Compaction(CompactionRecord),
}

/// The conversation so far. Entries are only ever appended.
///
/// Every entry is stamped with the turn (request number, starting at 1) during which it was appended; a run's
/// opening prompt carries the number of the request it starts. Hosts use the stamps as stable turn IDs.
#[derive(Clone, Debug, Default)]
pub struct Transcript {
    entries: Vec<Entry>,
    turns: Vec<u32>,
    current_turn: u32,
}

impl Transcript {
    pub fn new() -> Self {
        Self::default()
    }

    /// Rebuilds a transcript from `(turn, entry)` pairs, e.g. loaded from storage. Rejects a transcript that
    /// breaks the tool-use invariant ([`check_valid`](Self::check_valid)) or whose turn stamps decrease.
    pub fn from_records(records: impl IntoIterator<Item = (u32, Entry)>) -> Result<Self, String> {
        let (turns, entries): (Vec<u32>, Vec<Entry>) = records.into_iter().unzip();
        if let Some(i) = turns.windows(2).position(|w| w[1] < w[0]) {
            return Err(format!(
                "entry {}: turn {} follows turn {}",
                i + 1,
                turns[i + 1],
                turns[i]
            ));
        }
        let current_turn = turns.last().copied().unwrap_or(0);
        let transcript = Self {
            entries,
            turns,
            current_turn,
        };
        transcript.check_valid()?;
        Ok(transcript)
    }

    /// The turn stamped on entries pushed from now on.
    pub fn set_turn(&mut self, turn: u32) {
        self.current_turn = turn;
    }

    pub fn push(&mut self, entry: Entry) {
        self.entries.push(entry);
        self.turns.push(self.current_turn);
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// `(turn, entry)` for every entry, in order.
    pub fn records(&self) -> impl Iterator<Item = (u32, &Entry)> {
        self.turns.iter().copied().zip(self.entries.iter())
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Checks the tool-use invariant: every assistant call is answered, in order, by the very next entry.
    pub fn check_valid(&self) -> Result<(), String> {
        let mut pending: Vec<&str> = Vec::new();
        for (i, entry) in self.entries.iter().enumerate() {
            match entry {
                Entry::Assistant(blocks) => {
                    if !pending.is_empty() {
                        return Err(format!(
                            "entry {i}: assistant message while calls {pending:?} have no results"
                        ));
                    }
                    pending = blocks
                        .iter()
                        .filter_map(|b| {
                            if let AssistantBlock::Call(c) = b {
                                Some(c.id.as_str())
                            } else {
                                None
                            }
                        })
                        .collect();
                }
                Entry::ToolResults { results, .. } => {
                    let got: Vec<&str> = results.iter().map(|r| r.id.as_str()).collect();
                    if got != pending {
                        return Err(format!("entry {i}: results {got:?} do not match calls {pending:?}"));
                    }
                    pending.clear();
                }
                Entry::User(_) | Entry::UserBlocks(_) | Entry::System(_) => {
                    if !pending.is_empty() {
                        return Err(format!("entry {i}: calls {pending:?} have no results"));
                    }
                }
                Entry::Compaction(c) => {
                    if !pending.is_empty() {
                        return Err(format!("entry {i}: calls {pending:?} have no results"));
                    }
                    if c.from >= c.to || c.to > i {
                        return Err(format!(
                            "entry {i}: compaction range {}..{} is out of bounds",
                            c.from, c.to
                        ));
                    }
                    self.validate_compaction_range(c.from, c.to, i)?;
                }
            }
        }
        Ok(())
    }

    /// Lowers the transcript to provider messages. Pure and deterministic: lowering a longer transcript yields a
    /// message list whose prefix equals the shorter one's (cache-safe).
    pub fn lower(&self, wire: WireFormat) -> Vec<Message> {
        self.lower_since(wire, 0)
    }

    pub(crate) fn lower_since(&self, wire: WireFormat, replay_opaque_from: usize) -> Vec<Message> {
        self.lower_for(wire, replay_opaque_from, None)
    }

    pub(crate) fn lower_for(&self, wire: WireFormat, replay_opaque_from: usize, model: Option<&str>) -> Vec<Message> {
        let mut skip = vec![false; self.entries.len()];
        for entry in &self.entries {
            if let Entry::Compaction(c) = entry {
                let end = c.to.min(self.entries.len());
                let start = c.from.min(end);
                for s in skip.iter_mut().take(end).skip(start) {
                    *s = true;
                }
            }
        }

        let mut out = Vec::with_capacity(self.entries.len());
        for (index, entry) in self.entries.iter().enumerate() {
            // Emit active (non-skipped) compactions in place at `c.from` so summary chronology stays intact
            // while appended entries after the compaction remain append-only.
            for (c_idx, c_entry) in self.entries.iter().enumerate() {
                if !skip[c_idx]
                    && let Entry::Compaction(c) = c_entry
                    && c.from == index
                {
                    push_compaction(&mut out, c, wire, c_idx >= replay_opaque_from, model);
                }
            }
            if skip[index] {
                continue;
            }
            match entry {
                Entry::User(text) => out.push(Message::User {
                    content: vec![ContentBlock::Text(text.clone())],
                }),
                Entry::UserBlocks(blocks) => out.push(Message::User {
                    content: blocks.clone(),
                }),
                Entry::System(text) => out.push(Message::System { content: text.clone() }),
                Entry::Assistant(blocks) => {
                    let content: Vec<_> = blocks
                        .iter()
                        .filter(|block| match block {
                            AssistantBlock::Thinking(o) => index >= replay_opaque_from && opaque_allowed(o, wire),
                            _ => true,
                        })
                        .map(lower_block)
                        .collect();
                    if !content.is_empty() {
                        out.push(Message::Assistant { content });
                    }
                }
                Entry::ToolResults { results, notes } => match wire {
                    WireFormat::Anthropic => {
                        out.push(Message::ToolResults {
                            results: results.iter().map(lower_result).collect(),
                            content: notes.iter().map(|n| ContentBlock::Text(n.clone())).collect(),
                        });
                    }
                    WireFormat::Responses => {
                        out.push(Message::ToolResults {
                            results: results.iter().map(lower_result).collect(),
                            content: vec![],
                        });
                        if !notes.is_empty() {
                            out.push(Message::User {
                                content: notes.iter().map(|n| ContentBlock::Text(n.clone())).collect(),
                            });
                        }
                    }
                },
                Entry::Compaction(_) => {}
            }
        }
        out
    }

    /// Collect opaque blocks from non-skipped assistant entries (and subsumed compactions matching scope)
    /// in `[from, to)` at or after `replay_opaque_from` for provider-scoped retention.
    pub fn collect_opaque_for(
        &self,
        from: usize,
        to: usize,
        replay_opaque_from: usize,
        wire: WireFormat,
        model: Option<&str>,
    ) -> Vec<OpaqueBlock> {
        let end = to.min(self.entries.len());
        let start = from.min(end);
        let mut skip = vec![false; end];
        for (i, entry) in self.entries[..end].iter().enumerate() {
            if let Entry::Compaction(c) = entry {
                let c_end = c.to.min(end);
                let c_start = c.from.min(c_end);
                for s in skip.iter_mut().take(c_end).skip(c_start) {
                    *s = true;
                }
                let _ = i;
            }
        }
        let mut out = Vec::new();
        for (idx, entry) in self.entries[..end].iter().enumerate().skip(start) {
            if skip[idx] || idx < replay_opaque_from {
                continue;
            }
            match entry {
                Entry::Assistant(blocks) => {
                    for block in blocks {
                        if let AssistantBlock::Thinking(opaque) = block
                            && opaque_allowed(opaque, wire)
                        {
                            out.push(opaque.clone());
                        }
                    }
                }
                Entry::Compaction(c) if compaction_opaque_matches(c, wire, model) => {
                    for opaque in &c.retained_opaque {
                        if opaque_allowed(opaque, wire) {
                            out.push(opaque.clone());
                        }
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// Collect opaque blocks from assistant entries in `[from, to)` for provider-scoped retention.
    pub fn collect_opaque(&self, from: usize, to: usize) -> Vec<OpaqueBlock> {
        let end = to.min(self.entries.len());
        let start = from.min(end);
        let mut out = Vec::new();
        for entry in &self.entries[start..end] {
            if let Entry::Assistant(blocks) = entry {
                for block in blocks {
                    if let AssistantBlock::Thinking(opaque) = block {
                        out.push(opaque.clone());
                    }
                }
            }
        }
        out
    }

    /// Append a compaction record. Append-only; does not mutate prior entries.
    pub fn compact(&mut self, record: CompactionRecord) -> Result<(), String> {
        let end = record.to.min(self.entries.len());
        let start = record.from.min(end);
        if start >= end {
            return Err("compaction range is empty".into());
        }
        self.validate_compaction_range(start, end, self.entries.len())?;
        self.push(Entry::Compaction(CompactionRecord {
            from: start,
            to: end,
            ..record
        }));
        Ok(())
    }

    /// Checks whether `[start, end)` is a valid compaction boundary within `entries[..limit]`.
    pub fn validate_compaction_range(&self, start: usize, end: usize, limit: usize) -> Result<(), String> {
        let limit = limit.min(self.entries.len());
        if start >= end || end > limit {
            return Err(format!(
                "compaction range {start}..{end} out of bounds for {limit} entries"
            ));
        }
        if start > 0
            && matches!(self.entries[start], Entry::ToolResults { .. })
            && matches!(self.entries[start - 1], Entry::Assistant(_))
        {
            return Err(format!("compaction range starts at {start} inside a tool-call group"));
        }
        if let Entry::Assistant(blocks) = &self.entries[end - 1]
            && blocks.iter().any(|b| matches!(b, AssistantBlock::Call(_)))
        {
            return Err(format!(
                "compaction range ends at {end} between assistant tool calls and results"
            ));
        }
        if end == start + 1
            && let Entry::Assistant(blocks) = &self.entries[start]
            && blocks.iter().any(|b| matches!(b, AssistantBlock::Call(_)))
        {
            return Err(format!("compaction range isolates assistant tool calls at {start}"));
        }
        for (idx, entry) in self.entries[..limit].iter().enumerate() {
            if let Entry::Compaction(inner) = entry {
                if idx >= start && idx < end && start > inner.from {
                    return Err(format!(
                        "compaction range {start}..{end} hides prior compaction at {idx} without subsuming its start {}",
                        inner.from
                    ));
                }
                if !(idx >= start && idx < end) && inner.from == start && inner.to == end {
                    return Err(format!("compaction range {start}..{end} is already compacted at {idx}"));
                }
            }
        }
        Ok(())
    }

    /// Indices of entries not hidden by any compaction.
    pub fn live_indices(&self) -> Vec<usize> {
        let mut skip = vec![false; self.entries.len()];
        for entry in &self.entries {
            if let Entry::Compaction(c) = entry {
                let end = c.to.min(self.entries.len());
                let start = c.from.min(end);
                for s in skip.iter_mut().take(end).skip(start) {
                    *s = true;
                }
            }
        }
        (0..self.entries.len()).filter(|&i| !skip[i]).collect()
    }

    /// Whether an entry index is hidden by compaction.
    pub fn is_compacted(&self, index: usize) -> bool {
        self.entries.iter().any(
            |entry| matches!(entry, Entry::Compaction(c) if index >= c.from && index < c.to.min(self.entries.len())),
        )
    }
}

fn lower_result(result: &CallResult) -> ToolResultBlock {
    ToolResultBlock {
        tool_call_id: result.id.clone(),
        content: result.text.clone(),
        is_error: result.is_error,
    }
}

fn opaque_allowed(opaque: &OpaqueBlock, wire: WireFormat) -> bool {
    match opaque.value.get("type").and_then(Value::as_str) {
        Some("thinking" | "redacted_thinking") => wire == WireFormat::Anthropic,
        Some("reasoning" | "response.reasoning.delta") => wire == WireFormat::Responses,
        _ => true,
    }
}

fn compaction_opaque_matches(c: &CompactionRecord, wire: WireFormat, model: Option<&str>) -> bool {
    let format_ok = c.retained_format.is_none_or(|f| f == wire);
    let model_ok = model.is_none_or(|cur| c.retained_model.as_deref().is_none_or(|m| m == cur));
    format_ok && model_ok
}

fn push_compaction(
    out: &mut Vec<Message>,
    c: &CompactionRecord,
    wire: WireFormat,
    allow_opaque: bool,
    model: Option<&str>,
) {
    let mut summary = format!("[COMPACTION SUMMARY range={}..{}]\n{}", c.from, c.to, c.summary);
    if !c.evidence.is_empty() {
        summary.push_str("\n[EVIDENCE]");
        for e in &c.evidence {
            summary.push_str(&format!("\n- {}#{} v{}", e.path, e.format_tag(), e.version_id));
            if !e.ranges.is_empty() {
                let ranges = e
                    .ranges
                    .iter()
                    .map(|(a, b)| if a == b { a.to_string() } else { format!("{a}-{b}") })
                    .collect::<Vec<_>>()
                    .join(",");
                summary.push_str(&format!(" lines={ranges}"));
            }
        }
    }
    if !c.handles.is_empty() {
        summary.push_str("\n[HANDLES]");
        for handle in &c.handles {
            summary.push_str(&format!("\n- {handle}"));
        }
    }
    out.push(Message::User {
        content: vec![ContentBlock::Text(summary)],
    });
    if allow_opaque && compaction_opaque_matches(c, wire, model) && !c.retained_opaque.is_empty() {
        let blocks: Vec<ContentBlock> = c
            .retained_opaque
            .iter()
            .filter(|o| opaque_allowed(o, wire))
            .cloned()
            .map(ContentBlock::Opaque)
            .collect();
        if !blocks.is_empty() {
            out.push(Message::Assistant { content: blocks });
        }
    }
}

fn lower_block(block: &AssistantBlock) -> ContentBlock {
    match block {
        AssistantBlock::Thinking(o) => ContentBlock::Opaque(o.clone()),
        AssistantBlock::Text(t) => ContentBlock::Text(t.clone()),
        AssistantBlock::Call(c) => ContentBlock::ToolUse {
            id: c.id.clone(),
            name: c.name.clone(),
            input: c.args.clone(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample() -> Transcript {
        let mut t = Transcript::new();
        t.push(Entry::User("go".into()));
        t.push(Entry::Assistant(vec![
            AssistantBlock::Text("looking".into()),
            AssistantBlock::Call(CallRecord {
                id: "a".into(),
                name: "read".into(),
                args: json!({"path": "x"}),
            }),
            AssistantBlock::Call(CallRecord {
                id: "b".into(),
                name: "read".into(),
                args: json!({"path": "y"}),
            }),
        ]));
        t.push(Entry::ToolResults {
            results: vec![
                CallResult {
                    id: "a".into(),
                    text: "A".into(),
                    is_error: false,
                },
                CallResult {
                    id: "b".into(),
                    text: "B".into(),
                    is_error: true,
                },
            ],
            notes: vec!["steer".into()],
        });
        t
    }

    #[test]
    fn user_blocks_lower_in_order_and_keep_the_transcript_valid() {
        let mut t = Transcript::new();
        t.push(Entry::UserBlocks(vec![
            ContentBlock::Text("describe".into()),
            ContentBlock::Image {
                media_type: "image/png".into(),
                data: "YWJj".into(),
            },
        ]));
        assert!(t.check_valid().is_ok());
        let msgs = t.lower(WireFormat::Responses);
        assert_eq!(
            msgs,
            vec![Message::User {
                content: vec![
                    ContentBlock::Text("describe".into()),
                    ContentBlock::Image {
                        media_type: "image/png".into(),
                        data: "YWJj".into(),
                    },
                ],
            }]
        );
    }

    #[test]
    fn anthropic_lowering_puts_all_results_in_one_user_message() {
        let msgs = sample().lower(WireFormat::Anthropic);
        assert_eq!(msgs.len(), 3);
        let Message::ToolResults { results, .. } = &msgs[2] else {
            panic!("expected user message")
        };
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].tool_call_id, "a");
        assert!(!results[0].is_error);
        assert!(
            matches!(&msgs[2], Message::ToolResults { content, .. } if content == &[ContentBlock::Text("steer".into())])
        );
        let Message::Assistant { content } = &msgs[1] else {
            panic!()
        };
        assert_eq!(
            content[1],
            ContentBlock::ToolUse {
                id: "a".into(),
                name: "read".into(),
                input: json!({"path": "x"})
            }
        );
    }

    #[test]
    fn responses_lowering_uses_function_items() {
        let msgs = sample().lower(WireFormat::Responses);
        let Message::Assistant { content } = &msgs[1] else {
            panic!()
        };
        assert_eq!(
            content[1],
            ContentBlock::ToolUse {
                id: "a".into(),
                name: "read".into(),
                input: json!({"path": "x"})
            }
        );
        assert!(
            matches!(&msgs[2], Message::ToolResults { results, .. } if results.len() == 2 && results[0].tool_call_id == "a")
        );
        assert!(matches!(&msgs[3], Message::User { .. }));
    }

    #[test]
    fn lowering_is_append_only() {
        let full = sample();
        let mut shorter = Transcript::new();
        for e in &full.entries()[..2] {
            shorter.push(e.clone());
        }
        let a = shorter.lower(WireFormat::Anthropic);
        let b = full.lower(WireFormat::Anthropic);
        assert_eq!(a[..], b[..a.len()]);
    }

    #[test]
    fn entries_round_trip_through_json_with_turn_stamps() {
        let mut t = Transcript::new();
        t.set_turn(1);
        for (i, e) in sample().entries().iter().enumerate() {
            if i == 2 {
                t.set_turn(2);
            }
            t.push(e.clone());
        }
        t.push(Entry::System("note".into()));
        let records: Vec<(u32, Entry)> = t.records().map(|(n, e)| (n, e.clone())).collect();
        let json = serde_json::to_string(&records).unwrap();
        let back: Vec<(u32, Entry)> = serde_json::from_str(&json).unwrap();
        let restored = Transcript::from_records(back).unwrap();
        assert_eq!(restored.entries(), t.entries());
        assert_eq!(restored.records().map(|(n, _)| n).collect::<Vec<_>>(), [1, 1, 2, 2]);
    }

    #[test]
    fn from_records_rejects_invalid_transcripts() {
        let call = Entry::Assistant(vec![AssistantBlock::Call(CallRecord {
            id: "c".into(),
            name: "read".into(),
            args: json!({}),
        })]);
        let dangling = vec![(1, call), (1, Entry::User("hi".into()))];
        assert!(Transcript::from_records(dangling).is_err());
        let backwards = vec![(2, Entry::User("a".into())), (1, Entry::User("b".into()))];
        assert!(
            Transcript::from_records(backwards)
                .unwrap_err()
                .contains("turn 1 follows turn 2")
        );
        assert!(Transcript::from_records(Vec::new()).unwrap().is_empty());
    }

    #[test]
    fn validity_check_catches_dangling_calls() {
        assert_eq!(sample().check_valid(), Ok(()));
        let mut t = sample();
        t.push(Entry::Assistant(vec![AssistantBlock::Call(CallRecord {
            id: "c".into(),
            name: "read".into(),
            args: json!({}),
        })]));
        t.push(Entry::User("hi".into()));
        assert!(t.check_valid().is_err());
        let mut t = Transcript::new();
        t.push(Entry::Assistant(vec![AssistantBlock::Call(CallRecord {
            id: "c".into(),
            name: "read".into(),
            args: json!({}),
        })]));
        t.push(Entry::ToolResults {
            results: vec![],
            notes: vec![],
        });
        assert!(t.check_valid().is_err());
    }
}
