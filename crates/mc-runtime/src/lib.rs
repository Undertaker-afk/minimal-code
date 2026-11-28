//! Shared host runtime for minimal code front-ends (PLAN.md §12, §22).
//!
//! * [`workspace_registry`] / [`WorkspaceTool`]: the production tools (`read`, `search`, `edit`, `write`, and the
//!   explicitly approved `run`).
//! * [`provider`] / [`ProviderFactory`]: endpoint and credential resolution.
//! * [`AgentHost`] / [`HostConfig`]: registry + instructions + provider + tools -> a configured [`mc_agent::Agent`],
//!   plus model switching. The CLI and the TUI use this directly.
//! * [`Session`]: a UI-safe facade for GPUI: open a workspace, nonblocking live events, one prompt in flight,
//!   explicit run state, steer, follow-up queue, cancel, mode and model controls, clean shutdown.
//! * [`snapshot`]: serializable session snapshots, the [`SessionSnapshotStore`] trait and resume.

pub mod approval;
pub mod chat_store;
pub mod history_store;
pub mod host;
pub mod provider;
pub mod session;
pub mod snapshot;
pub mod tools;

pub use approval::{ApprovalDecision, ApprovalError, ApprovalId, ApprovalOutcome, ApprovalRequest};
mod capture;

pub use chat_store::{
    ArchiveFilter, CHAT_DEFAULT_PAGE, CHAT_PAGE_MAX, CHATS_MODULE, CHATS_SCHEMA_OWNER, ChatCursor, ChatListQuery,
    ChatPage, ChatRecord, ChatStoreError, NewChat, ReopenedChat, SqliteChatStore, TranscriptPage, TranscriptRow,
    TranscriptRowPage, WorkspaceFilter, open_minimal_db,
};
pub use history_store::SqliteHistoryStore;

pub use host::{AgentHost, HostConfig, ModelSwitch, load_registry};
pub use mc_changes::{
    CaptureError, ChangeKind, ChangeLimits, ChangeLog, FileSnapshot, PatchTruncationReason, UncommittedChange,
};
pub use provider::{ProviderFactory, default_provider_factory, provider};
pub use session::{
    INTERRUPTED_BY_RESTART, Mode, RunId, Session, SessionError, SessionEvent, SessionEvents, SessionInfo,
    SessionOptions,
};
pub use snapshot::{
    MemorySnapshotStore, QueueId, QueuedPrompt, ResumeError, RunRecord, RunState, SNAPSHOT_VERSION, SessionId,
    SessionSnapshot, SessionSnapshotStore, SnapshotError, TranscriptRecord, new_session_id,
};
pub use tools::{ApprovedCommands, Workspace, WorkspaceTool, workspace_registry, workspace_registry_with};
