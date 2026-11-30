//! Resolves the file-version tag of a streaming `edit` preview against the snapshot store (B11 follow-up).
//!
//! The agent loop streams [`PatchEvent`]s without holding the store. The session forwarder feeds those events
//! to a [`PatchResolver`], which answers with [`SessionEvent::PatchResolved`](crate::SessionEvent) records:
//!
//! * one per `[path#TAG]` header: [`SectionTarget`] (file, version, [`TargetState`]);
//! * one per op line that follows: the same target plus a [`LineTarget`] holding the current text of the lines
//!   the op covers, so a UI can draw a diff before the tool runs.
//!
//! Cost: the store is locked and the path resolved once per `(path, tag)` per call. Op lines are sliced from the
//! cached snapshot, never from disk. The records go to the UI only; the model's transcript and the arguments the
//! tool executes are untouched. A tag that does not resolve is reported as a typed state, never guessed:
//! execution still decides what the edit means.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use mc_agent::{AgentEvent, PatchEvent, TagRef};
use mc_core::Tag;
use mc_fs::AccessPolicy;
use mc_patch::{Loc, OpHeader};
use mc_store::Snapshot;
use mc_tools::ToolContext;

/// Most lines of current text carried by one [`LineTarget::Range`].
pub const MAX_PREVIEW_LINES: usize = 200;
/// Most op records emitted for one call.
pub const MAX_PREVIEW_OPS: usize = 256;

/// How the tag in a section header relates to the store.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TargetState {
    /// The tag names the current version of the file.
    Current,
    /// The tag names an older version of the file. `current` is the tag of the live version, when there is one.
    Stale { current: Option<Tag> },
    /// No version of the file carries this tag (never read, or evicted and forgotten).
    Unknown,
    /// The path is outside the workspace, cannot be resolved, or the store is unavailable.
    Unresolved { reason: String },
    /// The tag is current but the file was too large to keep its text; no lines can be shown.
    NoText,
}

/// The file and version a section header points at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SectionTarget {
    /// Path as the model wrote it.
    pub path: String,
    /// Workspace-relative key, when the path resolved.
    pub key: Option<String>,
    pub tag: Tag,
    /// Store id of the version the tag names; `None` when no version is known.
    pub version: Option<u32>,
    pub line_count: Option<u32>,
    pub state: TargetState,
}

/// What an op line covers in the tagged version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LineTarget {
    /// Existing lines `start..=end` (1-based) and their current text, at most [`MAX_PREVIEW_LINES`].
    Range {
        start: u32,
        end: u32,
        text: Vec<String>,
        truncated: bool,
    },
    /// An insertion point after line `after` (`0` is the file head).
    Gap { after: u32 },
    /// The op names lines past the end of the file.
    OutOfRange { line_count: u32 },
    /// No retained text for this version: nothing to show before execution.
    Unavailable,
    /// A `Block`/`AfterBlock` opener that does not resolve (no syntax support, parse failure, no block on that line).
    BlockUnresolved { reason: BlockUnresolvedReason },
}

/// Why a block location could not be resolved before execution.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockUnresolvedReason {
    /// The opener line is `0` or past the end of the file.
    OutOfRange,
    /// No block opens on that line, the file has no syntax support, or it does not parse.
    NoBlock,
}

/// One resolved record: the section, plus the lines of one op when `lines` is set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PatchResolution {
    pub target: SectionTarget,
    pub lines: Option<LineTarget>,
}

struct Resolved {
    target: SectionTarget,
    snap: Option<Arc<Snapshot>>,
}

#[derive(Default)]
struct CallState {
    sections: HashMap<(String, u16), Arc<Resolved>>,
    current: Option<Arc<Resolved>>,
    ops: usize,
}

/// Per-session resolver. Feed it every agent event in order.
pub(crate) struct PatchResolver {
    ctx: Option<Arc<Mutex<ToolContext>>>,
    calls: HashMap<String, CallState>,
}

impl PatchResolver {
    pub(crate) fn new(ctx: Option<Arc<Mutex<ToolContext>>>) -> Self {
        Self {
            ctx,
            calls: HashMap::new(),
        }
    }

    /// Records to send after `event`, as `(call id, resolution)`.
    pub(crate) fn observe(&mut self, event: &AgentEvent) -> Option<(String, PatchResolution)> {
        match event {
            AgentEvent::PatchPreview { id, event } => self.observe_patch(id, event).map(|r| (id.clone(), r)),
            AgentEvent::ToolResult { id, .. } => {
                self.calls.remove(id);
                None
            }
            _ => None,
        }
    }

    fn observe_patch(&mut self, id: &str, event: &PatchEvent) -> Option<PatchResolution> {
        match event {
            PatchEvent::SectionStart {
                path,
                tag: TagRef::Hex(tag),
                ..
            } => {
                let resolved = self.section(id, path, *tag);
                let call = self.calls.entry(id.to_owned()).or_default();
                call.current = Some(Arc::clone(&resolved));
                Some(PatchResolution {
                    target: resolved.target.clone(),
                    lines: None,
                })
            }
            // A header with another tag form (`#NEW`, missing, placeholder) has nothing to resolve.
            PatchEvent::SectionStart { .. } => {
                if let Some(call) = self.calls.get_mut(id) {
                    call.current = None;
                }
                None
            }
            PatchEvent::OpStart { op, .. } => {
                let call = self.calls.get_mut(id)?;
                let resolved = Arc::clone(call.current.as_ref()?);
                let loc = match op {
                    OpHeader::Put { loc } | OpHeader::Cut { loc, .. } | OpHeader::Paste { loc, .. } => *loc,
                    OpHeader::Rem | OpHeader::Mv { .. } => return None,
                };
                if call.ops >= MAX_PREVIEW_OPS {
                    return None;
                }
                call.ops += 1;
                Some(PatchResolution {
                    target: resolved.target.clone(),
                    lines: Some(line_target(&resolved, loc)),
                })
            }
            _ => None,
        }
    }

    fn section(&mut self, id: &str, path: &str, tag: Tag) -> Arc<Resolved> {
        let key = (path.to_owned(), tag.0);
        if let Some(found) = self.calls.get(id).and_then(|call| call.sections.get(&key)) {
            return Arc::clone(found);
        }
        let resolved = Arc::new(self.lookup(path, tag));
        self.calls
            .entry(id.to_owned())
            .or_default()
            .sections
            .insert(key, Arc::clone(&resolved));
        resolved
    }

    fn lookup(&self, path: &str, tag: Tag) -> Resolved {
        let unresolved = |reason: &str| Resolved {
            target: SectionTarget {
                path: path.to_owned(),
                key: None,
                tag,
                version: None,
                line_count: None,
                state: TargetState::Unresolved {
                    reason: reason.to_owned(),
                },
            },
            snap: None,
        };
        let Some(ctx) = &self.ctx else {
            return unresolved("snapshot store unavailable");
        };
        let Ok(ctx) = ctx.lock() else {
            return unresolved("snapshot store unavailable");
        };
        let resolved = match ctx.fs.resolve_path(path, AccessPolicy::WorkspaceOnly) {
            Ok(resolved) if resolved.in_workspace => resolved,
            Ok(_) => return unresolved("path is outside the workspace"),
            Err(error) => return unresolved(&error.to_string()),
        };
        let key = resolved.key;
        let current = ctx.store.current(&key);
        let mut target = SectionTarget {
            path: path.to_owned(),
            key: Some(key.0.clone()),
            tag,
            version: None,
            line_count: None,
            state: TargetState::Unknown,
        };
        let mut snap = None;
        if let Some(version) = ctx.store.version_by_tag(&key, tag) {
            target.version = Some(version.id.0);
            target.line_count = Some(version.snap.line_count);
            if current.is_some_and(|live| live.id == version.id) {
                if version.snap.text_retained {
                    target.state = TargetState::Current;
                    snap = Some(Arc::clone(&version.snap));
                } else {
                    target.state = TargetState::NoText;
                }
            } else {
                target.state = TargetState::Stale {
                    current: current.map(|live| live.snap.tag),
                };
            }
        } else if ctx.store.provenance_by_tag(&key, tag).is_some() {
            // Text was dropped but the tag was issued: older than the current version.
            target.line_count = ctx.store.provenance_by_tag(&key, tag).map(|p| p.line_count);
            target.state = TargetState::Stale {
                current: current.map(|live| live.snap.tag),
            };
        }
        Resolved { target, snap }
    }
}

fn line_target(resolved: &Resolved, loc: Loc) -> LineTarget {
    let Some(snap) = &resolved.snap else {
        return LineTarget::Unavailable;
    };
    let count = snap.line_count;
    match loc {
        Loc::Range(start, end) => {
            if start == 0 || end < start || end > count {
                return LineTarget::OutOfRange { line_count: count };
            }
            let shown_end = end.min(start.saturating_add(MAX_PREVIEW_LINES as u32 - 1));
            let text = (start..=shown_end)
                .map(|n| snap.line(n).unwrap_or_default().to_owned())
                .collect();
            LineTarget::Range {
                start,
                end,
                text,
                truncated: shown_end < end,
            }
        }
        Loc::Before(n) => {
            if n == 0 || n > count.saturating_add(1) {
                LineTarget::OutOfRange { line_count: count }
            } else {
                LineTarget::Gap { after: n - 1 }
            }
        }
        Loc::After(n) => {
            if n > count {
                LineTarget::OutOfRange { line_count: count }
            } else {
                LineTarget::Gap { after: n }
            }
        }
        Loc::Eof => LineTarget::Gap { after: count },
        Loc::Block(o) => match block_end(resolved, snap, o) {
            Ok(end) => line_target(resolved, Loc::Range(o, end)),
            Err(reason) => LineTarget::BlockUnresolved { reason },
        },
        Loc::AfterBlock(o) => match block_end(resolved, snap, o) {
            Ok(end) => LineTarget::Gap { after: end },
            Err(reason) => LineTarget::BlockUnresolved { reason },
        },
    }
}

/// Block end via the edit engine's own locator, over the cached snapshot text.
fn block_end(resolved: &Resolved, snap: &Snapshot, opener: u32) -> Result<u32, BlockUnresolvedReason> {
    let path = resolved.target.key.as_deref().unwrap_or(&resolved.target.path);
    mc_edit::block_extent(path, &snap.text, snap.line_count, opener).map_err(|failure| match failure {
        mc_edit::BlockFailure::OutOfRange => BlockUnresolvedReason::OutOfRange,
        mc_edit::BlockFailure::NoBlock => BlockUnresolvedReason::NoBlock,
    })
}

#[cfg(test)]
mod tests {
    use mc_core::PathKey;
    use mc_fs::WorkspaceFs;
    use mc_patch::{JsonPatchStream, Span};
    use mc_store::{Origin, RecordOutcome, Store};

    use super::*;

    struct Fixture {
        _dir: tempfile::TempDir,
        ctx: Arc<Mutex<ToolContext>>,
    }

    fn fixture() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let fs = WorkspaceFs::new(dir.path()).unwrap();
        Fixture {
            ctx: Arc::new(Mutex::new(ToolContext::new(fs, Store::default()))),
            _dir: dir,
        }
    }

    fn record(f: &Fixture, path: &str, text: &str) -> Tag {
        let mut ctx = f.ctx.lock().unwrap();
        match ctx
            .store
            .record_bytes(PathKey(path.to_owned()), text.as_bytes(), Origin::External)
            .unwrap()
        {
            RecordOutcome::Stored { tag, .. } => tag,
            other => panic!("unexpected {other:?}"),
        }
    }

    fn preview(event: PatchEvent) -> AgentEvent {
        AgentEvent::PatchPreview { id: "c1".into(), event }
    }

    fn section(path: &str, tag: TagRef) -> AgentEvent {
        preview(PatchEvent::SectionStart {
            path: path.to_owned(),
            tag,
            span: Span::default(),
        })
    }

    fn op(loc: Loc) -> AgentEvent {
        preview(PatchEvent::OpStart {
            op: OpHeader::Put { loc },
            span: Span::default(),
        })
    }

    #[test]
    fn current_tag_resolves_file_version_and_lines() {
        let f = fixture();
        let tag = record(&f, "a.txt", "one\ntwo\nthree\nfour\n");
        let mut resolver = PatchResolver::new(Some(Arc::clone(&f.ctx)));
        let (id, head) = resolver.observe(&section("a.txt", TagRef::Hex(tag))).unwrap();
        assert_eq!(id, "c1");
        assert_eq!(head.lines, None);
        assert_eq!(head.target.state, TargetState::Current);
        assert_eq!(head.target.key.as_deref(), Some("a.txt"));
        assert_eq!(head.target.tag, tag);
        assert_eq!(head.target.line_count, Some(4));
        assert!(head.target.version.is_some());

        let (_, range) = resolver.observe(&op(Loc::Range(2, 3))).unwrap();
        assert_eq!(
            range.lines,
            Some(LineTarget::Range {
                start: 2,
                end: 3,
                text: vec!["two".into(), "three".into()],
                truncated: false,
            })
        );
        let (_, gap) = resolver.observe(&op(Loc::Eof)).unwrap();
        assert_eq!(gap.lines, Some(LineTarget::Gap { after: 4 }));
        let (_, before) = resolver.observe(&op(Loc::Before(1))).unwrap();
        assert_eq!(before.lines, Some(LineTarget::Gap { after: 0 }));
        let (_, past) = resolver.observe(&op(Loc::Range(3, 9))).unwrap();
        assert_eq!(past.lines, Some(LineTarget::OutOfRange { line_count: 4 }));
        // `.txt` has no syntax support: typed, not guessed.
        let (_, block) = resolver.observe(&op(Loc::Block(1))).unwrap();
        assert_eq!(
            block.lines,
            Some(LineTarget::BlockUnresolved {
                reason: BlockUnresolvedReason::NoBlock
            })
        );
    }

    const RS: &str = "fn a() {\n    1;\n}\n\nfn b() {\n    2;\n}\n";

    #[test]
    fn block_and_after_block_resolve_with_the_engine_locator() {
        let f = fixture();
        let tag = record(&f, "m.rs", RS);
        let mut resolver = PatchResolver::new(Some(Arc::clone(&f.ctx)));
        resolver.observe(&section("m.rs", TagRef::Hex(tag))).unwrap();
        let (_, block) = resolver.observe(&op(Loc::Block(5))).unwrap();
        assert_eq!(
            block.lines,
            Some(LineTarget::Range {
                start: 5,
                end: 7,
                text: vec!["fn b() {".into(), "    2;".into(), "}".into()],
                truncated: false,
            })
        );
        let (_, after) = resolver.observe(&op(Loc::AfterBlock(1))).unwrap();
        assert_eq!(after.lines, Some(LineTarget::Gap { after: 3 }));
    }

    #[test]
    fn unresolved_block_anchors_are_typed() {
        let f = fixture();
        let tag = record(&f, "m.rs", RS);
        let mut resolver = PatchResolver::new(Some(Arc::clone(&f.ctx)));
        resolver.observe(&section("m.rs", TagRef::Hex(tag))).unwrap();
        let (_, past) = resolver.observe(&op(Loc::Block(99))).unwrap();
        assert_eq!(
            past.lines,
            Some(LineTarget::BlockUnresolved {
                reason: BlockUnresolvedReason::OutOfRange
            })
        );
        let (_, zero) = resolver.observe(&op(Loc::AfterBlock(0))).unwrap();
        assert_eq!(
            zero.lines,
            Some(LineTarget::BlockUnresolved {
                reason: BlockUnresolvedReason::OutOfRange
            })
        );
    }

    #[test]
    fn partial_stream_inside_a_block_header_emits_no_op_record() {
        let f = fixture();
        let tag = record(&f, "m.rs", RS);
        let full = format!("[m.rs#{tag}]\nPUT 5*:\n+x\n");
        let cut = full.find("PUT 5").unwrap() + "PUT 5".len();
        let json = serde_json::json!({ "input": &full[..cut] }).to_string();
        let json = json.trim_end_matches(['}', '"']).to_owned();
        let mut resolver = PatchResolver::new(Some(Arc::clone(&f.ctx)));
        let mut stream = JsonPatchStream::new();
        let mut records = Vec::new();
        for event in stream.feed(&json).unwrap() {
            records.extend(resolver.observe(&preview(event)));
        }
        assert_eq!(records.len(), 1, "only the section record: {records:?}");
        assert_eq!(records[0].1.lines, None);
    }

    #[test]
    fn stale_tag_reports_the_live_tag_and_shows_no_lines() {
        let f = fixture();
        let old = record(&f, "a.txt", "one\ntwo\n");
        let new = record(&f, "a.txt", "one\ntwo\nthree\n");
        assert_ne!(old, new);
        let mut resolver = PatchResolver::new(Some(Arc::clone(&f.ctx)));
        let (_, head) = resolver.observe(&section("a.txt", TagRef::Hex(old))).unwrap();
        assert_eq!(head.target.state, TargetState::Stale { current: Some(new) });
        let (_, range) = resolver.observe(&op(Loc::Range(1, 1))).unwrap();
        assert_eq!(range.lines, Some(LineTarget::Unavailable));
    }

    #[test]
    fn unknown_tag_and_bad_paths_are_typed_not_guessed() {
        let f = fixture();
        let tag = record(&f, "a.txt", "x\n");
        let other = Tag(tag.0.wrapping_add(1));
        let mut resolver = PatchResolver::new(Some(Arc::clone(&f.ctx)));
        let (_, unknown) = resolver.observe(&section("a.txt", TagRef::Hex(other))).unwrap();
        assert_eq!(unknown.target.state, TargetState::Unknown);
        assert_eq!(unknown.target.version, None);
        let (_, never_read) = resolver.observe(&section("b.txt", TagRef::Hex(tag))).unwrap();
        assert_eq!(never_read.target.state, TargetState::Unknown);
        let (_, outside) = resolver.observe(&section("../escape.txt", TagRef::Hex(tag))).unwrap();
        assert!(matches!(outside.target.state, TargetState::Unresolved { .. }));
        let mut detached = PatchResolver::new(None);
        let (_, none) = detached.observe(&section("a.txt", TagRef::Hex(tag))).unwrap();
        assert!(matches!(none.target.state, TargetState::Unresolved { .. }));
    }

    #[test]
    fn non_hex_tags_and_unrelated_events_emit_nothing() {
        let f = fixture();
        let mut resolver = PatchResolver::new(Some(Arc::clone(&f.ctx)));
        assert!(resolver.observe(&section("a.txt", TagRef::New)).is_none());
        assert!(resolver.observe(&op(Loc::Range(1, 1))).is_none());
        assert!(resolver.observe(&section("a.txt", TagRef::Missing)).is_none());
        assert!(resolver.observe(&AgentEvent::TextDelta("x".into())).is_none());
        let error = PatchEvent::Error {
            error: mc_patch::ParseError {
                kind: mc_patch::ParseErrorKind::Unexpected,
                message: "cap".into(),
                span: Span::default(),
            },
        };
        assert!(resolver.observe(&preview(error)).is_none());
    }

    #[test]
    fn resolves_once_per_tag_and_long_ranges_are_capped() {
        let f = fixture();
        let body: String = (1..=300).map(|n| format!("l{n}\n")).collect();
        let tag = record(&f, "big.txt", &body);
        let mut resolver = PatchResolver::new(Some(Arc::clone(&f.ctx)));
        resolver.observe(&section("big.txt", TagRef::Hex(tag))).unwrap();
        // The store changes after the first lookup; the cached answer must not be re-read.
        record(&f, "big.txt", "changed\n");
        let (_, again) = resolver.observe(&section("big.txt", TagRef::Hex(tag))).unwrap();
        assert_eq!(again.target.state, TargetState::Current);
        let (_, range) = resolver.observe(&op(Loc::Range(1, 300))).unwrap();
        match range.lines {
            Some(LineTarget::Range {
                text, truncated, end, ..
            }) => {
                assert_eq!(text.len(), MAX_PREVIEW_LINES);
                assert!(truncated);
                assert_eq!(end, 300);
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn partial_argument_stream_resolves_as_headers_complete() {
        let f = fixture();
        let tag = record(&f, "a.txt", "one\ntwo\nthree\n");
        let patch = format!("[a.txt#{tag}]\nPUT 2.=2:\n+TWO\n");
        let json = serde_json::json!({ "input": patch }).to_string();
        let mut resolver = PatchResolver::new(Some(Arc::clone(&f.ctx)));
        let mut stream = JsonPatchStream::new();
        let mut records = Vec::new();
        // Small chunks: most prefixes are a partial stream.
        for chunk in json.as_bytes().chunks(3) {
            let events = stream.feed(std::str::from_utf8(chunk).unwrap()).unwrap();
            for event in events {
                records.extend(resolver.observe(&preview(event)));
            }
        }
        for event in stream.finish().unwrap() {
            records.extend(resolver.observe(&preview(event)));
        }
        assert_eq!(records.len(), 2, "one header record and one op record: {records:?}");
        assert_eq!(records[0].1.lines, None);
        assert_eq!(
            records[1].1.lines,
            Some(LineTarget::Range {
                start: 2,
                end: 2,
                text: vec!["two".into()],
                truncated: false,
            })
        );
    }

    #[test]
    fn a_finished_call_drops_its_state() {
        let f = fixture();
        let tag = record(&f, "a.txt", "x\n");
        let mut resolver = PatchResolver::new(Some(Arc::clone(&f.ctx)));
        resolver.observe(&section("a.txt", TagRef::Hex(tag))).unwrap();
        assert_eq!(resolver.calls.len(), 1);
        resolver.observe(&AgentEvent::ToolResult {
            id: "c1".into(),
            name: "edit".into(),
            text: String::new(),
            is_error: false,
            origin: mc_agent::ResultOrigin::Tool,
            command: None,
            tokens: None,
        });
        assert!(resolver.calls.is_empty());
        assert!(resolver.observe(&op(Loc::Range(1, 1))).is_none());
    }
}
