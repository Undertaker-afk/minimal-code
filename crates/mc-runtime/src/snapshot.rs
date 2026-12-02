//! Serializable session state for resume (PLAN.md §21.8, §22.1.2 item 6).
//!
//! A [`SessionSnapshot`] is the last committed boundary of a session: the transcript up to the last finished run,
//! every run with its state, the follow-up queue, the model, the mode and the usage totals. The session hands a
//! fresh snapshot to its [`SessionSnapshotStore`] at open, at run start and end, and after queue, mode and model
//! changes. [`Session::resume`](crate::Session::resume) rebuilds a session from one with the same session, run
//! and turn IDs.
//!
//! Storage is the host's business: `mc-runtime` only defines the trait and ships [`MemorySnapshotStore`]. The
//! transcript is append-only (`seq` 0, 1, 2, ... without gaps), so a database store can insert only the records
//! past the ones it already holds.

use std::{
    collections::HashMap,
    fmt,
    hash::{BuildHasher, Hasher},
    path::PathBuf,
    sync::{
        Mutex, MutexGuard,
        atomic::{AtomicU64, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

use mc_agent::{Entry, FinishReason};
use mc_tokens::Usage;
use serde::{Deserialize, Serialize};

use crate::change_record::ChangeRecord;
use crate::checklist::ChecklistSnapshot;
use crate::question::Question;
use crate::session::{Mode, RunId};

/// Format version of [`SessionSnapshot`]; resume refuses any other.
pub const SNAPSHOT_VERSION: u32 = 1;

/// Stable identity of one session. Opaque; the host may supply its own (e.g. a chat ID) at open.
pub type SessionId = String;

/// Identifies one queued follow-up; unique within a session, starting at 1.
pub type QueueId = u64;

/// Where one run is in its life. Non-terminal states can change; terminal ones ([`Finished`](Self::Finished),
/// [`Cancelled`](Self::Cancelled), [`Failed`](Self::Failed)) are final. A session with no active run is idle.
///
/// ```text
/// Running ⇄ AwaitingApproval
///    ↕              ↕
/// AwaitingInput    |
///    ↓ ↘           ↓ ↘
/// Cancelling → Finished | Cancelled | Failed
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    /// The model or a tool is working.
    Running,
    /// A tool is blocked on [`Session::respond_approval`](crate::Session::respond_approval).
    AwaitingApproval,
    /// A tool is blocked on [`Session::answer_question`](crate::Session::answer_question).
    AwaitingInput,
    /// A cancel was requested; the run is unwinding.
    Cancelling,
    /// The model finished without further tool calls.
    Finished,
    /// The run was interrupted by the user.
    Cancelled,
    /// Budget, refusal, truncation, a guard that needs the user, a provider error, or an interrupted process.
    Failed,
}

impl RunState {
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Finished | Self::Cancelled | Self::Failed)
    }

    /// Whether `self → to` is a legal transition. Self-transitions are not.
    pub fn can_become(self, to: RunState) -> bool {
        use RunState::*;
        match self {
            Running => matches!(
                to,
                AwaitingApproval | AwaitingInput | Cancelling | Finished | Cancelled | Failed
            ),
            AwaitingApproval => {
                matches!(to, Running | AwaitingInput | Cancelling | Finished | Cancelled | Failed)
            }
            AwaitingInput => {
                matches!(
                    to,
                    Running | AwaitingApproval | Cancelling | Finished | Cancelled | Failed
                )
            }
            Cancelling => to.is_terminal(),
            Finished | Cancelled | Failed => false,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::AwaitingApproval => "awaiting_approval",
            Self::AwaitingInput => "awaiting_input",
            Self::Cancelling => "cancelling",
            Self::Finished => "finished",
            Self::Cancelled => "cancelled",
            Self::Failed => "failed",
        }
    }
}

impl fmt::Display for RunState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One piece of a queued follow-up, stored without provider encoding.
///
/// File and image paths are workspace-relative references. They are read again, through the same
/// validator as [`Session::submit`](crate::Session::submit), when the item starts. [`QueuedInput::ImageBytes`]
/// stores the raw bytes that passed the attachment limits (at most `max_file_bytes` per image), not
/// base64. Text-only [`Session::queue`](crate::Session::queue) leaves [`QueuedPrompt::inputs`] empty.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum QueuedInput {
    /// Plain prompt text.
    Text { text: String },
    /// Workspace file path. The snapshot does not contain the file bytes.
    File { path: String },
    /// Workspace image path. The snapshot does not contain the image bytes.
    Image { path: String },
    /// Pasted image. `bytes` is the raw file that passed validation, never a base64 string.
    ImageBytes { name: String, bytes: Vec<u8> },
}

/// A follow-up prompt waiting for the current run to end.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueuedPrompt {
    pub id: QueueId,
    pub text: String,
    /// Attachments queued with the prompt. Empty for text-only [`Session::queue`](crate::Session::queue).
    /// Absent on snapshots written before this field.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inputs: Vec<QueuedInput>,
}

/// One run of the session.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunRecord {
    pub run: RunId,
    /// The prompt text that started it.
    pub prompt: String,
    pub state: RunState,
    /// Why a [`RunState::Failed`] run failed.
    pub detail: Option<String>,
    /// Why the run finished. Absent while it is still active, and absent on snapshots written
    /// before this field. The SQLite chat store keeps this inside `runs_json` and restores
    /// [`SessionSnapshot::last_finish`] from the latest one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finish: Option<FinishReason>,
}

/// One committed transcript entry with its stable coordinates.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TranscriptRecord {
    /// Position in the transcript: 0, 1, 2, ... without gaps.
    pub seq: u64,
    /// The run during which the entry was appended.
    pub run: RunId,
    /// The request (turn) during which it was appended; a run's opening prompt carries its first request's number.
    pub turn: u32,
    pub entry: Entry,
}

/// A question or command approval that was open when the snapshot was taken. Resume shows it again
/// (PLAN.md §22.1.2); answering it starts a new run (see [`Session::resume`](crate::Session::resume)).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PendingPrompt {
    /// An `ask` call waiting for [`Session::answer_question`](crate::Session::answer_question).
    Question {
        run: RunId,
        id: u64,
        call_id: String,
        questions: Vec<Question>,
    },
    /// A `run` command waiting for [`Session::respond_approval`](crate::Session::respond_approval).
    Approval {
        run: RunId,
        id: u64,
        call_id: String,
        command: String,
        #[serde(default)]
        reason: Option<String>,
        cwd: PathBuf,
    },
}

impl PendingPrompt {
    /// The run that raised the prompt.
    pub fn run(&self) -> RunId {
        match self {
            Self::Question { run, .. } | Self::Approval { run, .. } => *run,
        }
    }
}

/// Everything needed to resume a session. See the [module docs](self).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SessionSnapshot {
    /// [`SNAPSHOT_VERSION`].
    pub version: u32,
    pub session_id: SessionId,
    /// Increases by one per save; a store may ignore a save whose revision is not newer than the stored one.
    pub revision: u64,
    /// Workspace root as given at open; resume rejects a different workspace.
    pub workspace: PathBuf,
    pub model: String,
    pub mode: Mode,
    /// Requests issued so far; the next turn is `turns + 1`.
    pub turns: u32,
    pub usage: Usage,
    pub usd: f64,
    /// Highest run ID issued; the next run is `last_run + 1`.
    pub last_run: RunId,
    /// One record per run, ascending. A trailing non-terminal record means the process stopped mid-run.
    pub runs: Vec<RunRecord>,
    /// Transcript up to the last finished run.
    pub transcript: Vec<TranscriptRecord>,
    /// Pending follow-ups, in start order.
    pub queue: Vec<QueuedPrompt>,
    /// Whether queued follow-ups wait for [`Session::release_queue`](crate::Session::release_queue).
    pub queue_held: bool,
    /// Highest queue ID issued.
    pub next_queue_id: QueueId,
    /// Why the last finished run stopped. Older snapshots omit it and deserialize as `None`,
    /// so [`Session::continue_run`](crate::Session::continue_run) refuses until a new run finishes.
    /// The SQLite chat store has no column for this; load fills it from the latest
    /// [`RunRecord::finish`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_finish: Option<FinishReason>,
    /// Session task list. Older snapshots omit it and resume with an empty checklist.
    #[serde(default, skip_serializing_if = "ChecklistSnapshot::is_empty")]
    pub checklist: ChecklistSnapshot,
    /// Questions and approvals open at save time. Older snapshots omit it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pending_prompts: Vec<PendingPrompt>,
    /// Uncommitted `edit`/`write` changes (the `undo_call`/`undo_path` targets) in apply order, so they survive
    /// resume. Older snapshots omit it and resume with an empty log.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changes: Vec<ChangeRecord>,
    /// The current or last goal (PLAN.md §21.6). Older snapshots omit it. A goal stored as running resumes
    /// stopped with [`StopReason::Restart`](crate::goal::GoalStopReason::Restart) and is never restarted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub goal: Option<crate::goal::GoalStatus>,
    /// Subagent task history and implement-task results. Older snapshots omit it and resume with no tasks. A task
    /// that was running at save time comes back `failed` with an interrupted reason.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tasks: Vec<crate::tasks::TaskSnapshot>,
}

impl SessionSnapshot {
    /// Structural checks resume relies on: version, contiguous `seq`, IDs within their counters, ascending runs,
    /// unique queue IDs and a transcript that keeps the tool-use invariant.
    pub fn validate(&self) -> Result<(), ResumeError> {
        if self.version != SNAPSHOT_VERSION {
            return Err(ResumeError::UnsupportedVersion {
                found: self.version,
                supported: SNAPSHOT_VERSION,
            });
        }
        let bad = |why: String| Err(ResumeError::InvalidSnapshot(why));
        if self.session_id.is_empty() {
            return bad("empty session id".into());
        }
        if !self.usd.is_finite() || self.usd < 0.0 {
            return bad(format!("invalid cost {}", self.usd));
        }
        for (i, record) in self.transcript.iter().enumerate() {
            if record.seq != i as u64 {
                return bad(format!("transcript record {i} has seq {}", record.seq));
            }
            if record.run == 0 || record.run > self.last_run {
                return bad(format!("transcript record {i} names run {}", record.run));
            }
        }
        if self.transcript.windows(2).any(|w| w[1].run < w[0].run) {
            return bad("transcript runs are not ascending".into());
        }
        for pair in self.runs.windows(2) {
            if pair[1].run <= pair[0].run {
                return bad(format!("run {} follows run {}", pair[1].run, pair[0].run));
            }
        }
        if let Some(last) = self.runs.last()
            && last.run > self.last_run
        {
            return bad(format!("run {} exceeds last_run {}", last.run, self.last_run));
        }
        if let Some(open) = self.runs.iter().rev().skip(1).find(|r| !r.state.is_terminal()) {
            return bad(format!(
                "run {} is still {} but is not the last run",
                open.run, open.state
            ));
        }
        let mut ids: Vec<QueueId> = self.queue.iter().map(|q| q.id).collect();
        ids.sort_unstable();
        if ids.windows(2).any(|w| w[0] == w[1]) {
            return bad("duplicate queue id".into());
        }
        if ids.first() == Some(&0) || ids.last().is_some_and(|&id| id > self.next_queue_id) {
            return bad("queue id outside 1..=next_queue_id".into());
        }
        Ok(())
    }
}

/// Why a snapshot could not be saved or loaded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SnapshotError {
    /// The store could not be reached or written.
    Io(String),
    /// Stored data could not be decoded.
    Corrupt(String),
}

impl fmt::Display for SnapshotError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(why) => write!(f, "snapshot store: {why}"),
            Self::Corrupt(why) => write!(f, "corrupt snapshot: {why}"),
        }
    }
}

impl std::error::Error for SnapshotError {}

/// Persists session snapshots. Implementations may block: the session calls `save_snapshot` from one background
/// task, in revision order, never from the caller's (UI) thread, and coalesces bursts to the newest snapshot.
pub trait SessionSnapshotStore: Send + Sync {
    fn save_snapshot(&self, snapshot: &SessionSnapshot) -> Result<(), SnapshotError>;
    fn load_snapshot(&self, session_id: &str) -> Result<Option<SessionSnapshot>, SnapshotError>;

    /// Stores the automatic chat title the session generated after its first finished turn.
    ///
    /// Optional: the default does nothing and returns [`TitleWrite::NotStored`]. A store that keeps chat titles
    /// (the SQLite chat store) writes it unless the user already named the chat. May block; the session calls it
    /// from its blocking pool, never from the caller's thread.
    fn set_title(&self, session_id: &str, title: &str) -> Result<TitleWrite, SnapshotError> {
        let _ = (session_id, title);
        Ok(TitleWrite::NotStored)
    }
}

/// What [`SessionSnapshotStore::set_title`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TitleWrite {
    /// The title is now the chat's stored title.
    Applied,
    /// The user renamed the chat, so the automatic title was dropped. The user's title stays.
    KeptUserTitle,
    /// The store has no title for this session (no chat row, or a store that does not keep titles).
    NotStored,
}

/// Why [`Session::resume`](crate::Session::resume) refused a snapshot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResumeError {
    UnsupportedVersion {
        found: u32,
        supported: u32,
    },
    /// The snapshot belongs to another workspace.
    WorkspaceMismatch {
        snapshot: PathBuf,
        config: PathBuf,
    },
    /// The snapshot is internally inconsistent or its transcript is invalid.
    InvalidSnapshot(String),
    /// The snapshot's model is not configured, or its provider could not be built.
    Model(String),
    /// The store has no snapshot under that ID.
    NotFound(SessionId),
    Store(SnapshotError),
    /// Opening the workspace failed.
    Open(String),
}

impl fmt::Display for ResumeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedVersion { found, supported } => {
                write!(f, "snapshot version {found} is not supported (expected {supported})")
            }
            Self::WorkspaceMismatch { snapshot, config } => write!(
                f,
                "the session belongs to workspace {} but {} was opened",
                snapshot.display(),
                config.display()
            ),
            Self::InvalidSnapshot(why) => write!(f, "invalid snapshot: {why}"),
            Self::Model(why) => write!(f, "cannot resume on the saved model: {why}"),
            Self::NotFound(id) => write!(f, "no saved session `{id}`"),
            Self::Store(e) => e.fmt(f),
            Self::Open(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for ResumeError {}

impl From<SnapshotError> for ResumeError {
    fn from(e: SnapshotError) -> Self {
        Self::Store(e)
    }
}

/// In-memory [`SessionSnapshotStore`] for tests and hosts without persistence. Snapshots go through JSON, so it
/// also proves they serialize. Saves that are not newer than the stored revision are ignored.
#[derive(Default)]
pub struct MemorySnapshotStore {
    inner: Mutex<MemoryInner>,
}

#[derive(Default)]
struct MemoryInner {
    snapshots: HashMap<SessionId, (u64, String)>,
    saves: u64,
    failing: Option<SnapshotError>,
}

impl MemorySnapshotStore {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, MemoryInner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Accepted (newer) saves so far.
    pub fn saves(&self) -> u64 {
        self.lock().saves
    }

    /// Makes every following save fail with `error` (`None` restores normal operation).
    pub fn set_failing(&self, error: Option<SnapshotError>) {
        self.lock().failing = error;
    }

    /// Stored session IDs, sorted.
    pub fn ids(&self) -> Vec<SessionId> {
        let mut ids: Vec<_> = self.lock().snapshots.keys().cloned().collect();
        ids.sort();
        ids
    }

    /// Overwrites the stored JSON for `id` (for corruption tests).
    pub fn put_raw(&self, id: &str, json: impl Into<String>) {
        self.lock().snapshots.insert(id.to_owned(), (u64::MAX, json.into()));
    }
}

impl SessionSnapshotStore for MemorySnapshotStore {
    fn save_snapshot(&self, snapshot: &SessionSnapshot) -> Result<(), SnapshotError> {
        let mut inner = self.lock();
        if let Some(error) = &inner.failing {
            return Err(error.clone());
        }
        if inner
            .snapshots
            .get(&snapshot.session_id)
            .is_some_and(|(revision, _)| *revision >= snapshot.revision)
        {
            return Ok(());
        }
        let json = serde_json::to_string(snapshot).map_err(|e| SnapshotError::Io(e.to_string()))?;
        inner
            .snapshots
            .insert(snapshot.session_id.clone(), (snapshot.revision, json));
        inner.saves += 1;
        Ok(())
    }

    fn load_snapshot(&self, session_id: &str) -> Result<Option<SessionSnapshot>, SnapshotError> {
        let inner = self.lock();
        let Some((_, json)) = inner.snapshots.get(session_id) else {
            return Ok(None);
        };
        serde_json::from_str(json)
            .map(Some)
            .map_err(|e| SnapshotError::Corrupt(e.to_string()))
    }
}

/// A fresh session ID: 32 hex digits from the clock, the process, a counter and the std hasher's random keys.
pub fn new_session_id() -> SessionId {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
    hasher.write_u64(nanos);
    hasher.write_u32(std::process::id());
    hasher.write_u64(COUNTER.fetch_add(1, Ordering::Relaxed));
    format!("{nanos:016x}{:016x}", hasher.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot() -> SessionSnapshot {
        SessionSnapshot {
            version: SNAPSHOT_VERSION,
            session_id: "s1".into(),
            revision: 3,
            workspace: PathBuf::from("/w"),
            model: "m".into(),
            mode: Mode::Plan,
            turns: 2,
            usage: Usage::default(),
            usd: 0.0,
            last_run: 2,
            runs: vec![
                RunRecord {
                    run: 1,
                    prompt: "a".into(),
                    state: RunState::Finished,
                    detail: None,
                    finish: Some(FinishReason::Done),
                },
                RunRecord {
                    run: 2,
                    prompt: "b".into(),
                    state: RunState::Running,
                    detail: None,
                    finish: None,
                },
            ],
            transcript: vec![TranscriptRecord {
                seq: 0,
                run: 1,
                turn: 1,
                entry: Entry::User("a".into()),
            }],
            queue: vec![QueuedPrompt {
                id: 2,
                text: "q".into(),
                inputs: Vec::new(),
            }],
            queue_held: false,
            next_queue_id: 2,
            last_finish: Some(FinishReason::Done),
            checklist: ChecklistSnapshot::default(),
            pending_prompts: Vec::new(),
            changes: Vec::new(),
            goal: None,
            tasks: Vec::new(),
        }
    }

    #[test]
    fn transitions_follow_the_diagram() {
        use RunState::*;
        let all = [
            Running,
            AwaitingApproval,
            AwaitingInput,
            Cancelling,
            Finished,
            Cancelled,
            Failed,
        ];
        let legal: Vec<(RunState, RunState)> = all
            .iter()
            .flat_map(|&a| all.iter().map(move |&b| (a, b)))
            .filter(|&(a, b)| a.can_become(b))
            .collect();
        assert_eq!(legal.len(), 21);
        assert!(Running.can_become(AwaitingApproval) && AwaitingApproval.can_become(Running));
        assert!(Running.can_become(AwaitingInput) && AwaitingInput.can_become(Running));
        assert!(AwaitingApproval.can_become(AwaitingInput) && AwaitingInput.can_become(AwaitingApproval));
        assert!(!Cancelling.can_become(Running) && !Cancelling.can_become(AwaitingApproval));
        assert!(!Cancelling.can_become(AwaitingInput));
        let waiting = serde_json::to_string(&AwaitingInput).unwrap();
        assert_eq!(waiting, "\"awaiting_input\"");
        assert_eq!(serde_json::from_str::<RunState>(&waiting).unwrap(), AwaitingInput);
        assert!(all.iter().all(|s| !s.can_become(*s)));
        assert!(
            all.iter()
                .filter(|s| s.is_terminal())
                .all(|s| all.iter().all(|t| !s.can_become(*t)))
        );
    }

    #[test]
    fn snapshot_round_trips_through_json_and_validates() {
        let s = snapshot();
        let json = serde_json::to_string(&s).unwrap();
        assert!(json.contains("\"mode\":\"plan\"") && json.contains("\"state\":\"running\""));
        assert!(json.contains("\"last_finish\":\"done\""));
        let back: SessionSnapshot = serde_json::from_str(&json).unwrap();
        assert_eq!(back, s);
        assert_eq!(back.validate(), Ok(()));
    }

    #[test]
    fn queued_prompt_without_inputs_loads_as_text_only() {
        let prompt: QueuedPrompt = serde_json::from_str(r#"{"id":1,"text":"later"}"#).unwrap();
        assert_eq!(prompt.id, 1);
        assert_eq!(prompt.text, "later");
        assert!(prompt.inputs.is_empty());

        let mut json = serde_json::to_value(snapshot()).unwrap();
        for item in json["queue"].as_array_mut().unwrap() {
            item.as_object_mut().unwrap().remove("inputs");
        }
        let back: SessionSnapshot = serde_json::from_value(json).unwrap();
        assert!(back.queue.iter().all(|item| item.inputs.is_empty()));
        assert_eq!(back.validate(), Ok(()));
    }

    #[test]
    fn queued_image_bytes_round_trip_as_raw_bytes_not_base64() {
        let png = vec![0x89, b'P', b'N', b'G', 1, 2, 3];
        let prompt = QueuedPrompt {
            id: 4,
            text: "[image: shot.png]".into(),
            inputs: vec![
                QueuedInput::File {
                    path: "note.txt".into(),
                },
                QueuedInput::ImageBytes {
                    name: "shot.png".into(),
                    bytes: png.clone(),
                },
            ],
        };
        let json = serde_json::to_string(&prompt).unwrap();
        assert!(
            json.contains("\"bytes\":[137,80,78,71,1,2,3]"),
            "ImageBytes are a JSON array of raw bytes, not a base64 string: {json}"
        );
        assert!(json.contains("note.txt"));
        assert!(!json.contains("data:image"));
        assert!(!json.contains("iVBOR"), "the png's base64 form is not stored");
        let back: QueuedPrompt = serde_json::from_str(&json).unwrap();
        assert_eq!(back, prompt);
    }

    #[test]
    fn snapshot_without_finish_fields_deserializes() {
        let s = snapshot();
        let mut json = serde_json::to_value(&s).unwrap();
        json.as_object_mut().unwrap().remove("last_finish");
        for run in json["runs"].as_array_mut().unwrap() {
            run.as_object_mut().unwrap().remove("finish");
        }
        let back: SessionSnapshot = serde_json::from_value(json).unwrap();
        assert_eq!(back.last_finish, None);
        assert!(back.runs.iter().all(|run| run.finish.is_none()));
        assert_eq!(back.validate(), Ok(()));
    }

    #[test]
    fn validate_rejects_inconsistent_snapshots() {
        let check = |f: fn(&mut SessionSnapshot)| {
            let mut s = snapshot();
            f(&mut s);
            s.validate()
        };
        assert!(matches!(
            check(|s| s.version = 99),
            Err(ResumeError::UnsupportedVersion { found: 99, .. })
        ));
        let invalid = |r: Result<(), ResumeError>| matches!(r, Err(ResumeError::InvalidSnapshot(_)));
        assert!(invalid(check(|s| s.transcript[0].seq = 5)));
        assert!(invalid(check(|s| s.transcript[0].run = 7)));
        assert!(invalid(check(|s| s.runs.swap(0, 1))));
        assert!(invalid(check(|s| s.last_run = 1)));
        assert!(invalid(check(|s| s.runs[0].state = RunState::Cancelling)));
        assert!(invalid(check(|s| s.queue.push(QueuedPrompt {
            id: 2,
            text: "x".into(),
            inputs: Vec::new(),
        }))));
        assert!(invalid(check(|s| s.queue[0].id = 9)));
        assert!(invalid(check(|s| s.session_id.clear())));
        assert!(invalid(check(|s| s.usd = f64::NAN)));
    }

    #[test]
    fn memory_store_keeps_the_newest_revision_and_reports_corruption() {
        let store = MemorySnapshotStore::new();
        let mut s = snapshot();
        store.save_snapshot(&s).unwrap();
        s.revision = 2;
        s.model = "older".into();
        store.save_snapshot(&s).unwrap();
        assert_eq!(store.load_snapshot("s1").unwrap().unwrap().model, "m");
        assert_eq!(store.saves(), 1);
        assert_eq!(store.load_snapshot("nope"), Ok(None));
        store.set_failing(Some(SnapshotError::Io("disk full".into())));
        assert_eq!(store.save_snapshot(&s), Err(SnapshotError::Io("disk full".into())));
        store.put_raw("s1", "{not json");
        assert!(matches!(store.load_snapshot("s1"), Err(SnapshotError::Corrupt(_))));
        assert_eq!(store.ids(), ["s1"]);
    }

    #[test]
    fn session_ids_are_unique() {
        let a = new_session_id();
        let b = new_session_id();
        assert_ne!(a, b);
        assert_eq!(a.len(), 32);
    }

    #[test]
    fn a_snapshot_without_pending_prompts_loads_and_prompts_roundtrip() {
        let mut value = serde_json::to_value(snapshot()).unwrap();
        assert!(value.get("pending_prompts").is_none(), "empty list is not written");
        value.as_object_mut().unwrap().remove("pending_prompts");
        let old: SessionSnapshot = serde_json::from_value(value).unwrap();
        assert!(old.pending_prompts.is_empty());

        let mut with = snapshot();
        with.pending_prompts = vec![
            PendingPrompt::Question {
                run: 2,
                id: 1,
                call_id: "a".into(),
                questions: vec![Question {
                    text: "q".into(),
                    options: vec!["y".into()],
                }],
            },
            PendingPrompt::Approval {
                run: 2,
                id: 4,
                call_id: "b".into(),
                command: "ls".into(),
                reason: None,
                cwd: PathBuf::from("/w"),
            },
        ];
        let back: SessionSnapshot = serde_json::from_str(&serde_json::to_string(&with).unwrap()).unwrap();
        assert_eq!(back, with);
    }
}
