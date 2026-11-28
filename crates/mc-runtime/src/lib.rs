//! Shared host runtime for minimal code front-ends (PLAN.md §12, §22).
//!
//! * [`workspace_registry`] / [`WorkspaceTool`]: the production tools (`read`, `search`, `edit`, `write`, and the
//!   explicitly approved `run`).
//! * [`provider`] / [`ProviderFactory`]: endpoint and credential resolution.
//! * [`AgentHost`] / [`HostConfig`]: registry + instructions + provider + tools -> a configured [`mc_agent::Agent`],
//!   plus model switching. The CLI and the TUI use this directly.
//! * [`RuntimeSettings`]: TOML settings (user + project layers), host construction from settings and the platform
//!   credential store (resolve/save/delete, never exposing secrets in settings, events or `Debug`).
//! * [`Session`]: a UI-safe facade for GPUI: open a workspace, nonblocking live events, one prompt in flight,
//!   cancel, mode and model controls, clean shutdown.

pub mod approval;
pub mod host;
pub mod provider;
pub mod session;
pub mod settings;
pub mod tools;

pub use approval::{ApprovalDecision, ApprovalError, ApprovalId, ApprovalOutcome, ApprovalRequest};
mod capture;

pub use host::{AgentHost, HostConfig, ModelSwitch, load_registry};
pub use mc_changes::{
    CaptureError, ChangeKind, ChangeLimits, ChangeLog, FileSnapshot, PatchTruncationReason, UncommittedChange,
};
pub use mc_settings::{
    CredentialError, CredentialRef, CredentialSource, CredentialStore, EffectiveSettings, Paths, SecretString,
    SessionOverrides, Settings, SettingsError,
};
pub use provider::{ProviderFactory, default_provider_factory, provider, provider_with};
pub use session::{Mode, RunId, Session, SessionError, SessionEvent, SessionEvents, SessionInfo};
pub use settings::{CREDENTIAL_SERVICE, CredentialStatus, RuntimeSettings, RuntimeSettingsError};
pub use tools::{ApprovedCommands, Workspace, WorkspaceTool, workspace_registry, workspace_registry_with};
