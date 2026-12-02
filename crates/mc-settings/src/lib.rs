//! Shared settings and storage paths for CLI, TUI and GPUI (PLAN.md §23.3).
//!
//! This crate is the single source of truth for two things the frontends must agree on:
//!
//! * **Where things live** — [`Paths`] resolves the platform data/config roots and exposes
//!   the well-known file and directory names. Explicit roots are supported for tests and
//!   portable installs, so no frontend needs to duplicate environment-variable logic.
//! * **What the user configured** — [`Settings`] is the typed `config.toml`, with
//!   [`CredentialRef`] guaranteeing that only credential *references* are ever stored on
//!   disk. [`ProjectDefaults`] is a deliberately restricted project-local subset, and
//!   [`EffectiveSettings`] merges user, project and session values with session taking
//!   precedence.
//!
//! [`SettingsStore`] persists the document with validated, atomic replacement and a
//! revision check: readers see either the whole old file or the whole new file, and a
//! writer holding a stale revision gets [`SettingsError::RevisionConflict`] instead of
//! silently clobbering newer changes.

mod credential;
mod credential_store;
mod error;
mod paths;
mod project;
mod secret;
mod session;
mod settings;
mod store;

pub use credential::{CredentialRef, CredentialResolver, EnvCredentialResolver};
pub use credential_store::{
    CredentialBackend, CredentialError, CredentialSource, CredentialStore, MemoryCredentialBackend,
    OsCredentialBackend, fallback_env_name,
};
pub use error::{Result, SettingsError};
pub use paths::Paths;
pub use project::ProjectDefaults;
pub use secret::{REDACTED, SecretString};
pub use session::{EffectiveSettings, SessionOverrides};
pub use settings::{
    DEFAULT_NETWORK_ASK_TIMEOUT_SECS, DEFAULT_REVISION, GeneralSettings, ModelDefaults, PermissionSettings,
    ProviderAuth, ProviderDefinition, ProviderKind, RetryPolicy, RetryPolicyOverrides, RoleSettings, SandboxMode,
    Settings, ThemeSettings, project_key,
};
pub use store::{SettingsStore, atomic_write};
