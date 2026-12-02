//! Shared host runtime for minimal code front-ends (PLAN.md §12, §22).
//!
//! * [`workspace_registry`] / [`WorkspaceTool`]: the production tools (`read`, `search`, `edit`, `write`, `plan`,
//!   and the explicitly approved `run`).
//! * [`provider`] / [`ProviderFactory`]: endpoint and credential resolution.
//! * [`AgentHost`] / [`HostConfig`]: registry + instructions + provider + tools -> a configured [`mc_agent::Agent`],
//!   plus model switching. The CLI and the TUI use this directly.
//! * [`RuntimeSettings`]: TOML settings (user + project layers), host construction from settings and the platform
//!   credential store (resolve/save/delete, never exposing secrets in settings, events or `Debug`).
//! * [`catalog`] / [`probe`]: explicit provider-kind to protocol-adapter mapping, a Models.dev catalog with
//!   local overrides, and a user-triggered connection probe.
//! * [`Session`]: a UI-safe facade for GPUI: open a workspace, nonblocking live events, one prompt in flight,
//!   explicit run state, steer, follow-up queue, cancel, questions (`ask`), mode and model controls, clean shutdown.
//! * [`desktop`]: one Tokio runtime for UI executors that are not Tokio, plus a reference event reducer.
//! * [`fixtures`]: a recorded Build turn for reducer tests, with no model provider.
//! * [`snapshot`]: serializable session snapshots, the [`SessionSnapshotStore`] trait and resume.
//! * [`goal`]: goal mode (PLAN.md §21.6): `Session::start_goal` loops agent turns and a runtime-run verify command
//!   until it passes, a hard budget is spent or no progress is made.
//! * [`composer`]: slash command metadata and validated `@` workspace file completion shared by the TUI, CLI and
//!   GPUI composer (PLAN.md §12.7).

pub mod approval;
pub mod catalog;
pub mod chat_store;
mod checklist;
pub mod composer;
pub mod desktop;
pub mod discovery;
pub mod fixtures;
pub mod goal;
pub mod history_store;
pub mod host;
pub mod patch_target;
pub mod probe;
pub mod provider;
pub mod question;
pub mod sandbox;
pub mod session;
pub mod settings;
pub mod snapshot;
pub mod tasks;
pub mod title;
pub mod tools;
mod undo;
#[cfg(feature = "vault")]
pub mod vault;
mod worktree;

pub use approval::{
    ApprovalDecision, ApprovalError, ApprovalId, ApprovalKind, ApprovalOutcome, ApprovalReply, ApprovalRequest,
    NetworkTarget, Remember, edited_command_note,
};
pub use mc_sandbox::{DEFAULT_ALLOW as DEFAULT_NETWORK_ALLOW, Guarantee, NetworkAnswer};
pub use mc_settings::SandboxMode;
pub use sandbox::{SandboxControl, SandboxState, SandboxStatus};
pub use catalog::{
    Catalog, CatalogError, CatalogFetcher, CatalogModel, EndpointForm, FetchPolicy, Known, ModelOrigin, ModelOverride,
    OpenAiApi, ProbeKey, ProtocolAdapter, RegistryError, ReqwestFetcher, adapter_for, build_provider,
    overrides_from_json, overrides_from_models_toml, registry_from_catalog, request_url,
};
pub use checklist::{
    ChecklistEdit, ChecklistError, ChecklistItemSnapshot, ChecklistItemStatus, ChecklistSnapshot, ChecklistView,
};
pub use composer::{
    CommandSpec, GoalCommand, MentionError, ParsedCommand, PathCandidate, ValidMention, commands, complete_path,
    filter_commands, parse_command, parse_mentions, prompt_inputs,
};
pub use mc_attach::{
    AttachmentError, AttachmentLimits, Capability, FileRefError, ImageAttachment, MediaCaps, UserInput, ValidatedTurn,
    validate, validate_turn,
};
pub use question::{Question, QuestionError, QuestionId, QuestionOutcome};
mod capture;
mod change_record;
mod retry;

pub use change_record::{ChangeKindRecord, ChangeRecord, ChangeRecordError, FileSnapshotRecord, TruncationRecord};
pub use chat_store::{
    ArchiveFilter, CHAT_DEFAULT_PAGE, CHAT_PAGE_MAX, CHATS_MODULE, CHATS_SCHEMA_OWNER, ChatCursor, ChatListQuery,
    ChatPage, ChatRecord, ChatSearchHit, ChatSearchQuery, ChatStatus, ChatStoreError, NewChat, ReopenedChat,
    SqliteChatStore, TranscriptPage, TranscriptRow, TranscriptRowPage, WorkspaceFilter, open_minimal_db,
};
pub use history_store::SqliteHistoryStore;

pub use desktop::{
    ApprovalPrompt, BridgeFuture, ChatView, DesktopRuntime, DisplayRow, QuestionPrompt, ResumeNotice, SessionHandle,
    TaskRow, ToolPreview, ToolRow, ToolRowState, UserKind, apply, apply_all,
};
pub use discovery::{DiscoveryPolicy, discover_models, refresh_models};
pub use goal::{
    GoalBudgetKind, GoalBudgets, GoalError, GoalFailure, GoalSpec, GoalState, GoalStatus, GoalStopReason, GoalUsage,
    NoProgressKind, VerifyResult,
};
pub use host::{AgentHost, HostConfig, ModelSwitch, ProjectCommandStore, ProjectStoreError, load_registry};
// Everything a front-end needs to match on events and render transcripts, so it depends on mc-runtime alone.
pub use mc_agent::{
    AgentEvent, AssistantBlock, BudgetKind, CallRecord, CallResult, CommandResult, CommandState, CompactionConfig,
    CompactionOutcome, CompactionRecord, EXPENSIVE_RESULT_TOKENS, Entry, EvidenceHandle, FinishReason, InjectKind,
    InvalidationOutcome, PREVIEW_BYTE_CAP, PatchEvent, ResultOrigin, RunSummary, SeenInvalidator, TagRef, TokenCount,
    ToolTokens, WRITE_DENIED,
};
pub use mc_core::{PathKey, Tag, VersionId};
pub use mc_llm::{ContentBlock, OpaqueBlock, RetryNotice, StopReason};
pub use mc_patch::{Loc, Op, OpHeader, ParseError, ParseErrorKind, Span, Spanned, Warning, WarningKind};
pub use mc_settings::ProviderAuth as SettingsProviderAuth;
pub use mc_settings::{RetryPolicy, RetryPolicyOverrides};
pub use mc_tokens::ProviderAuth as RegistryProviderAuth;
pub use mc_tokens::{ModelPrice, ModelRegistry, ModelSpec, ProviderEntry, TokenizerKind, Usage};

pub use mc_changes::{
    CaptureError, ChangeKind, ChangeLimits, ChangeLog, FileSnapshot, PatchTruncationReason, UncommittedChange,
};
pub use mc_checklist::{ChecklistItem, ItemId, Status as ChecklistStatus};
pub use mc_git::{
    AbortReport as GitAbortReport, Approval as GitApproval, Candidate as GitCandidate, CheckResult as GitCheckResult,
    CompletedTask as GitCompletedTask, Error as GitError, GitCheck, GitService, InterruptAt as GitInterruptAt,
    OperationId as GitOperationId, Phase as GitIntegrationPhase, PrepareRequest as GitPrepareRequest,
    PromoteMethod as GitPromoteMethod, Promotion as GitPromotion, Recovery as GitRecovery,
    SourceCommit as GitSourceCommit, TaskInspection as GitTaskInspection,
};
pub use mc_settings::{
    CredentialError, CredentialRef, CredentialSource, CredentialStore, EffectiveSettings, Paths, SecretString,
    SessionOverrides, Settings, SettingsError,
};
pub use mc_task_history::{HistoryRecord, Phase as TaskPhase, Role as TaskRole};
pub use patch_target::{BlockUnresolvedReason, LineTarget, PatchResolution, SectionTarget, TargetState};
pub use probe::{ProbeFailure, ProbeOutcome, ProbeReport, ProbeTarget, probe_connection, probe_saved_provider};
pub use provider::{
    ProviderFactory, default_provider_factory, provider, provider_with, provider_with_retry, registry_provider_factory,
};
pub use retry::RetryResolver;
pub use session::{
    CacheMissCause, CacheStats, ConflictReason, DEFAULT_CACHE_TTL, INTERRUPTED_BY_RESTART, Mode, RunId, Session,
    SessionError, SessionEvent, SessionEvents, SessionInfo, SessionOptions, UndoConflict, UndoFailure, UndoReport,
    UndoneAction, UndoneChange, cache_ttl_for,
};
pub use settings::{CREDENTIAL_SERVICE, CredentialStatus, ImportReport, RuntimeSettings, RuntimeSettingsError};
pub use snapshot::{
    MemorySnapshotStore, PendingPrompt, QueueId, QueuedInput, QueuedPrompt, ResumeError, RunRecord, RunState,
    SNAPSHOT_VERSION, SessionId, SessionSnapshot, SessionSnapshotStore, SnapshotError, TitleWrite, TranscriptRecord,
    new_session_id,
};
pub use tasks::{
    ApplyReport, MAX_BRIEF_CHARS, MAX_REPORT_CHARS, MAX_STEER_CHARS, TaskBoard, TaskError, TaskEvent, TaskFile,
    TaskLimits, TaskRowSnapshot, TaskSnapshot, TaskStart, TaskSummary, TaskWorkspace, TaskWorkspaceSnapshot,
    WorkspaceKind, WorkspaceState,
};
pub use title::{ModelTitleGenerator, TITLE_MAX_CHARS, TitleGenerator, title_from_prompt};
pub use tools::{
    ApprovedCommands, NETWORK_TOOLS, ToolGrants, Workspace, WorkspaceTool, workspace_registry, workspace_registry_with,
};
