//! Shared host runtime for minimal code front-ends (PLAN.md §12, §22).
//!
//! * [`workspace_registry`] / [`WorkspaceTool`]: the production tools (`read`, `search`, `edit`, `write`, and the
//!   explicitly approved `run`).
//! * [`provider`] / [`ProviderFactory`]: endpoint and credential resolution.
//! * [`AgentHost`] / [`HostConfig`]: registry + instructions + provider + tools -> a configured [`mc_agent::Agent`],
//!   plus model switching. The CLI and the TUI use this directly.
//! * [`Session`]: a UI-safe facade for GPUI: open a workspace, nonblocking live events, one prompt in flight,
//!   cancel, mode and model controls, clean shutdown.

pub mod approval;
pub mod host;
pub mod provider;
pub mod session;
pub mod tools;

pub use approval::{ApprovalDecision, ApprovalError, ApprovalId, ApprovalOutcome, ApprovalRequest};
pub use host::{AgentHost, HostConfig, ModelSwitch, load_registry};
pub use provider::{ProviderFactory, default_provider_factory, provider};
pub use session::{Mode, RunId, Session, SessionError, SessionEvent, SessionEvents, SessionInfo};
pub use tools::{ApprovedCommands, WorkspaceTool, workspace_registry, workspace_registry_with};
