//! Settings and credentials for hosts (PLAN.md §22.1.2 item 4).
//!
//! [`RuntimeSettings`] is the desktop's single entry point to everything persistent about configuration:
//!
//! * **Settings**: load/save/update of the user `config.toml` (atomic, revision checked) and the layered
//!   [`EffectiveSettings`] (session > project `.mc/config.toml` > user).
//! * **Host construction**: [`RuntimeSettings::host_config`] and [`HostConfig::from_settings`] build a
//!   [`HostConfig`] from settings. The model, the shell policy and the provider factory (endpoint and API key per
//!   provider) all come from the effective settings.
//! * **Credentials**: resolve, save and delete through the platform store
//!   ([`CredentialStore`]), with environment fallback and a typed [`CredentialError::StoreUnavailable`] when no
//!   secure store exists. The desktop owns credential *entry*; it hands the typed value to
//!   [`RuntimeSettings::save_credential`] and shows only the result. Secrets are [`SecretString`]s: they are never
//!   written to settings, never part of a [`SessionEvent`](crate::SessionEvent), and never printed by `Debug` or
//!   in an error message.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use mc_settings::{
    CredentialError, CredentialRef, CredentialSource, CredentialStore, EffectiveSettings, Paths, ProjectDefaults,
    ProviderDefinition, RetryPolicy, RetryPolicyOverrides, SandboxMode, SecretString, SessionOverrides, Settings,
    SettingsError, SettingsStore,
};
use mc_tokens::{ModelRegistry, ProviderAuth as RegistryAuth};

use crate::{
    host::{HostConfig, ProjectCommandStore, ProjectStoreError},
    provider::{ProviderFactory, provider_with_retry},
    retry::RetryHandle,
    sandbox::{SandboxControl, SandboxHandle},
};
use mc_tokens::ProviderEntry;

/// Service name under which the backend stores provider API keys.
pub const CREDENTIAL_SERVICE: &str = "minimal-code";

/// Result of [`RuntimeSettings::import_registry_providers`]; provider ids only, never keys.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImportReport {
    /// Providers newly defined in settings.
    pub imported: Vec<String>,
    /// Providers settings already define; left untouched.
    pub skipped: Vec<String>,
}

/// Typed failures of the settings and credential API.
#[derive(Debug, thiserror::Error)]
pub enum RuntimeSettingsError {
    /// Reading, validating or saving a settings document failed.
    #[error(transparent)]
    Settings(#[from] SettingsError),
    /// A credential operation failed (including "no secure store").
    #[error(transparent)]
    Credential(#[from] CredentialError),
    /// The effective model is not in the model registry.
    #[error("model `{0}` is not in the model registry")]
    UnknownModel(String),
    /// The named provider is not defined in the user settings.
    #[error("provider `{0}` is not defined in settings")]
    UnknownProvider(String),
    /// The model catalog cannot supply the selected model or a provider's models.
    #[error(transparent)]
    Registry(#[from] crate::catalog::RegistryError),
}

/// What the desktop shows for one credential reference, without ever carrying the secret.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CredentialStatus {
    /// A secret is available.
    Configured(CredentialSource),
    /// The reference resolves to nothing.
    Missing,
    /// No secure store on this machine and no fallback variable is set.
    StoreUnavailable {
        /// Why the store is unavailable.
        reason: String,
        /// Environment variable that would supply the secret.
        fallback_env: String,
    },
    /// The store refused the lookup (locked, denied).
    Failed(String),
}

/// Settings, credentials and host construction for one user profile.
#[derive(Clone, Debug)]
pub struct RuntimeSettings {
    paths: Paths,
    store: SettingsStore,
    credentials: CredentialStore,
    /// Retry fields of the saved settings, shared with every provider built from them.
    retry: RetryHandle,
    /// Sandbox fields of the saved settings, shared with every host built from them.
    sandbox: SandboxHandle,
}

impl RuntimeSettings {
    /// Settings under `paths` with a given credential store (tests inject an in-memory one).
    pub fn new(paths: Paths, credentials: CredentialStore) -> Self {
        let store = SettingsStore::new(paths.config_file());
        let retry = RetryHandle::shared_for(&paths.config_file(), store.load().ok().as_ref());
        let sandbox = SandboxHandle::shared_for(&paths.config_file(), store.load().ok().as_ref());
        Self {
            paths,
            store,
            credentials,
            retry,
            sandbox,
        }
    }

    /// Platform paths and the platform credential store.
    pub fn platform() -> Self {
        Self::new(Paths::platform(), CredentialStore::platform())
    }

    /// Resolved data and config directories.
    pub fn paths(&self) -> &Paths {
        &self.paths
    }

    /// The credential store, for callers that resolve references themselves.
    pub fn credentials(&self) -> &CredentialStore {
        &self.credentials
    }

    // ---- settings -------------------------------------------------------------------------------------------

    /// Load the user settings; a missing file is an empty revision-0 document.
    pub fn load(&self) -> Result<Settings, RuntimeSettingsError> {
        Ok(self.store.load()?)
    }

    /// Validate and atomically save `settings`; fails with a revision conflict when `expected_revision` is stale.
    ///
    /// A changed retry policy applies to the next request of every provider built from these settings; see
    /// [`set_retry_policy`](Self::set_retry_policy).
    pub fn save(&self, settings: &Settings, expected_revision: u64) -> Result<Settings, RuntimeSettingsError> {
        let saved = self.store.save(settings, expected_revision)?;
        self.retry.refresh(&saved);
        self.sandbox.refresh(&saved);
        Ok(saved)
    }

    /// Read-modify-write under one lock.
    pub fn update(
        &self,
        expected_revision: u64,
        mutate: impl FnOnce(&mut Settings) -> Result<(), SettingsError>,
    ) -> Result<Settings, RuntimeSettingsError> {
        let saved = self.store.update(expected_revision, mutate)?;
        self.retry.refresh(&saved);
        self.sandbox.refresh(&saved);
        Ok(saved)
    }

    // ---- sandbox ----------------------------------------------------------------------------------------------

    /// The saved `sandbox_mode` (`Unsandboxed` when the document never set it). A session can override it; see
    /// [`SessionOverrides::sandbox_mode`] and [`SandboxControl::set_session_mode`].
    pub fn sandbox_mode(&self) -> Result<SandboxMode, RuntimeSettingsError> {
        Ok(self.store.load()?.sandbox_mode)
    }

    /// Saves `sandbox_mode`. Every host built from this `RuntimeSettings` (or any other over the same config file in
    /// this process) uses it for its next command, unless its session overrides the mode. Returns the saved settings.
    pub fn set_sandbox_mode(&self, mode: SandboxMode) -> Result<Settings, RuntimeSettingsError> {
        let current = self.store.load()?;
        self.update(current.revision, move |settings| {
            settings.sandbox_mode = mode;
            Ok(())
        })
    }

    /// The user's network allow and deny lists, as saved. The built-in defaults are
    /// [`DEFAULT_NETWORK_ALLOW`](crate::DEFAULT_NETWORK_ALLOW) and are not part of the allow list.
    pub fn network_rules(&self) -> Result<(Vec<String>, Vec<String>), RuntimeSettingsError> {
        let settings = self.store.load()?;
        Ok((settings.network_allow, settings.network_deny))
    }

    /// Replaces the allow and deny lists (host names or `*.example.com`; validated, nothing is written when an entry
    /// is malformed). Deny wins over allow. Applies to the next connection of every running sandbox.
    pub fn set_network_rules(&self, allow: Vec<String>, deny: Vec<String>) -> Result<Settings, RuntimeSettingsError> {
        let current = self.store.load()?;
        self.update(current.revision, move |settings| {
            settings.network_allow = allow;
            settings.network_deny = deny;
            Ok(())
        })
    }

    /// Saves how many seconds a sandboxed connection waits for the user's answer about an unknown host
    /// (1 to 3600; the default is 120). `None` restores the default.
    pub fn set_network_ask_timeout_secs(&self, secs: Option<u64>) -> Result<Settings, RuntimeSettingsError> {
        let current = self.store.load()?;
        self.update(current.revision, move |settings| {
            settings.network_ask_timeout_secs = secs;
            Ok(())
        })
    }

    // ---- request retries --------------------------------------------------------------------------------------

    /// The global request retry policy from the saved user settings (defaults when never set).
    pub fn retry_policy(&self) -> Result<RetryPolicy, RuntimeSettingsError> {
        Ok(self.store.load()?.retry)
    }

    /// Saves the global retry policy after validating it ([`RetryPolicy::validate`]; a bad value is
    /// [`SettingsError::Validation`] naming the field and nothing is written). Every provider built from this
    /// `RuntimeSettings` (or any other over the same config file in this process) uses the new policy for its next
    /// request; a request already retrying keeps the policy it started with. Returns the saved settings.
    pub fn set_retry_policy(&self, policy: RetryPolicy) -> Result<Settings, RuntimeSettingsError> {
        let current = self.store.load()?;
        self.update(current.revision, move |settings| {
            settings.retry = policy;
            Ok(())
        })
    }

    /// The provider's own retry overrides in user settings, `None` when it has none. Fails for an undefined
    /// provider. These are only the fields the provider replaces; see
    /// [`effective_provider_retry_policy`](Self::effective_provider_retry_policy) for the merged result.
    pub fn provider_retry_overrides(
        &self,
        provider_id: &str,
    ) -> Result<Option<RetryPolicyOverrides>, RuntimeSettingsError> {
        let settings = self.store.load()?;
        settings
            .providers
            .get(provider_id)
            .map(|provider| provider.retry.clone())
            .ok_or_else(|| RuntimeSettingsError::UnknownProvider(provider_id.to_owned()))
    }

    /// Sets (`Some`) or clears (`None`) a provider's retry overrides. Unspecified fields inherit the global policy;
    /// the merged policy is validated, so `Some(max_backoff_ms = 1)` over a larger global initial backoff is
    /// rejected. Applies to the provider's next request like [`set_retry_policy`](Self::set_retry_policy).
    pub fn set_provider_retry_overrides(
        &self,
        provider_id: &str,
        overrides: Option<RetryPolicyOverrides>,
    ) -> Result<Settings, RuntimeSettingsError> {
        let current = self.store.load()?;
        if !current.providers.contains_key(provider_id) {
            return Err(RuntimeSettingsError::UnknownProvider(provider_id.to_owned()));
        }
        let id = provider_id.to_owned();
        self.update(current.revision, move |settings| {
            if let Some(provider) = settings.providers.get_mut(&id) {
                provider.retry = overrides;
            }
            Ok(())
        })
    }

    /// The policy a provider's requests use according to user settings: global fields with the provider's overrides
    /// applied. (`models.toml` `[providers."<id>"]` overrides, which sit between the two, are not part of settings.)
    pub fn effective_provider_retry_policy(&self, provider_id: &str) -> Result<RetryPolicy, RuntimeSettingsError> {
        let settings = self.store.load()?;
        let provider = settings
            .providers
            .get(provider_id)
            .ok_or_else(|| RuntimeSettingsError::UnknownProvider(provider_id.to_owned()))?;
        Ok(provider.retry.as_ref().map_or_else(
            || settings.retry.clone(),
            |overrides| overrides.apply_to(&settings.retry),
        ))
    }

    /// Merge the user document, the project layer (`<project>/.mc/config.toml`, if a root is given) and session
    /// overrides.
    pub fn effective(
        &self,
        project_root: Option<&Path>,
        session: &SessionOverrides,
    ) -> Result<EffectiveSettings, RuntimeSettingsError> {
        let user = self.store.load()?;
        let project = project_root
            .map(|root| ProjectDefaults::load(&ProjectDefaults::path_for(root)))
            .transpose()?;
        Ok(EffectiveSettings::resolve(&user, project.as_ref(), session)?)
    }

    /// Build a [`HostConfig`] for the workspace `root` from the layered settings.
    ///
    /// `allow_shell` turns on approval-gated `run`. Exact commands the user remembered for this
    /// workspace are copied into [`HostConfig::run_commands`] so a new session auto-allows them.
    /// They are not a blanket grant: an empty list still asks, and without `allow_shell` `run` stays
    /// unregistered. The list lives in the user document, never in `.mc/config.toml`.
    pub fn host_config(
        &self,
        root: impl Into<PathBuf>,
        registry: ModelRegistry,
        session: &SessionOverrides,
    ) -> Result<HostConfig, RuntimeSettingsError> {
        let root = root.into();
        let user = self.store.load()?;
        // Pick up edits made to the file by hand since this process last saved.
        self.retry.refresh(&user);
        self.sandbox.refresh(&user);
        let project = ProjectDefaults::load(&ProjectDefaults::path_for(&root))?;
        let effective = EffectiveSettings::resolve(&user, Some(&project), session)?;
        let mut config =
            HostConfig::from_settings_with_retry(root.clone(), registry, &effective, &self.credentials, &self.retry)?;
        config.sandbox = Some(SandboxControl::heel(
            self.sandbox.clone(),
            config.root.clone(),
            &self.paths,
            session.sandbox_mode,
        ));
        if config.approve_commands {
            config.run_commands = user.commands_for(&root);
            config.project_grants = Some(Arc::new(ProjectGrants::new(self.clone(), root, user.revision)));
        }
        Ok(config)
    }

    /// Add `command` to the user allowlist for `root` if `expected_revision` is current.
    ///
    /// A command that is already listed is returned unchanged and does not bump the revision.
    /// A stale `expected_revision` leaves the file untouched.
    pub fn remember_project_command(
        &self,
        root: &Path,
        command: &str,
        expected_revision: u64,
    ) -> Result<Settings, RuntimeSettingsError> {
        let current = self.load()?;
        if current.revision != expected_revision {
            return Err(SettingsError::RevisionConflict {
                expected: expected_revision,
                actual: current.revision,
            }
            .into());
        }
        if current.commands_for(root).iter().any(|existing| existing == command) {
            return Ok(current);
        }
        let root = root.to_path_buf();
        let command = command.to_owned();
        self.update(expected_revision, move |settings| {
            settings.remember_command(&root, &command)
        })
    }

    /// Remove `command` from the user allowlist for `root`.
    pub fn forget_project_command(
        &self,
        root: &Path,
        command: &str,
        expected_revision: u64,
    ) -> Result<(Settings, bool), RuntimeSettingsError> {
        let current = self.load()?;
        if current.revision != expected_revision {
            return Err(SettingsError::RevisionConflict {
                expected: expected_revision,
                actual: current.revision,
            }
            .into());
        }
        if !current.commands_for(root).iter().any(|existing| existing == command) {
            return Ok((current, false));
        }
        let root = root.to_path_buf();
        let command = command.to_owned();
        let saved = self.update(expected_revision, move |settings| {
            settings.forget_command(&root, &command);
            Ok(())
        })?;
        Ok((saved, true))
    }

    // ---- credentials ----------------------------------------------------------------------------------------

    /// Resolve a reference to its secret (`None` when nothing is configured).
    pub fn resolve_credential(&self, reference: &CredentialRef) -> Result<Option<SecretString>, CredentialError> {
        self.credentials.resolve(reference)
    }

    /// Whether a reference currently resolves, without returning the secret.
    pub fn credential_status(&self, reference: &CredentialRef) -> CredentialStatus {
        match self.credentials.resolve_with_source(reference) {
            Ok(Some((_, source))) => CredentialStatus::Configured(source),
            Ok(None) => CredentialStatus::Missing,
            Err(CredentialError::StoreUnavailable { reason, fallback_env }) => {
                CredentialStatus::StoreUnavailable { reason, fallback_env }
            }
            Err(other) => CredentialStatus::Failed(other.to_string()),
        }
    }

    /// Save a secret to the secure store under a `store` reference.
    pub fn save_credential(&self, reference: &CredentialRef, secret: &SecretString) -> Result<(), CredentialError> {
        self.credentials.save(reference, secret)
    }

    /// Delete a secret from the secure store; `Ok(false)` when there was none.
    pub fn delete_credential(&self, reference: &CredentialRef) -> Result<bool, CredentialError> {
        self.credentials.delete(reference)
    }

    /// The API key of `provider_id` from user settings, or `None` when the provider has no `api_key` reference or
    /// the reference resolves to nothing. Fails for an undefined provider or an unavailable store.
    pub fn provider_api_key(&self, provider_id: &str) -> Result<Option<SecretString>, RuntimeSettingsError> {
        let settings = self.store.load()?;
        let provider = settings
            .providers
            .get(provider_id)
            .ok_or_else(|| RuntimeSettingsError::UnknownProvider(provider_id.to_owned()))?;
        match &provider.api_key {
            Some(reference) => Ok(self.credentials.resolve(reference)?),
            None => Ok(None),
        }
    }

    /// The `base_url` configured for `provider_id`; `None` when unset, undefined or settings cannot be read.
    pub fn provider_endpoint(&self, provider_id: &str) -> Option<String> {
        self.store
            .load()
            .ok()?
            .providers
            .get(provider_id)
            .and_then(|provider| provider.base_url.clone())
    }

    /// The reference used for a provider's key when the desktop stores one: `store:minimal-code/<provider>`.
    pub fn provider_credential_ref(provider_id: &str) -> CredentialRef {
        CredentialRef::store(CREDENTIAL_SERVICE, provider_id)
    }

    /// One-call "save API key": stores `secret` in the secure store, then points the provider's `api_key` at it
    /// in settings (a reference only). The secret is saved first, so a settings failure leaves no dangling
    /// reference. Returns the saved settings.
    pub fn set_provider_api_key(
        &self,
        provider_id: &str,
        secret: &SecretString,
    ) -> Result<Settings, RuntimeSettingsError> {
        let settings = self.store.load()?;
        if !settings.providers.contains_key(provider_id) {
            return Err(RuntimeSettingsError::UnknownProvider(provider_id.to_owned()));
        }
        let reference = Self::provider_credential_ref(provider_id);
        self.credentials.save(&reference, secret)?;
        if settings.providers[provider_id].api_key.as_ref() == Some(&reference) {
            return Ok(settings);
        }
        let id = provider_id.to_owned();
        Ok(self.store.update(settings.revision, move |s| {
            if let Some(provider) = s.providers.get_mut(&id) {
                provider.api_key = Some(Self::provider_credential_ref(&id));
            }
            Ok(())
        })?)
    }

    /// Import the registry's `[providers."<id>"]` tables (`models.toml` plus `models.local.toml`) into user
    /// settings: for every registry provider id that settings do not define yet, add a provider definition with
    /// the `base_url` and store its `api_key` in the credential store (config.toml only gets the
    /// `store:` reference). Existing definitions are never touched, so the call is idempotent. The report lists
    /// provider ids only.
    pub fn import_registry_providers(&self, registry: &ModelRegistry) -> Result<ImportReport, RuntimeSettingsError> {
        let settings = self.store.load()?;
        let mut report = ImportReport::default();
        let mut definitions = Vec::new();
        for (id, entry) in &registry.providers {
            if settings.providers.contains_key(id) {
                report.skipped.push(id.clone());
                continue;
            }
            let mut definition = ProviderDefinition {
                base_url: entry.base_url.clone(),
                auth: match entry.auth {
                    Some(RegistryAuth::None) => mc_settings::ProviderAuth::None,
                    _ => mc_settings::ProviderAuth::Key,
                },
                ..Default::default()
            };
            if let Some(key) = entry.api_key.as_deref().filter(|k| !k.is_empty()) {
                let reference = Self::provider_credential_ref(id);
                self.credentials.save(&reference, &SecretString::new(key))?;
                definition.api_key = Some(reference);
            }
            definitions.push((id.clone(), definition));
            report.imported.push(id.clone());
        }
        if !definitions.is_empty() {
            self.store.update(settings.revision, move |s| {
                for (id, definition) in definitions {
                    s.providers.entry(id).or_insert(definition);
                }
                Ok(())
            })?;
        }
        Ok(report)
    }

    /// Remove the provider's stored key and its `api_key` reference. Environment references are only unlinked.
    pub fn clear_provider_api_key(&self, provider_id: &str) -> Result<Settings, RuntimeSettingsError> {
        let settings = self.store.load()?;
        let provider = settings
            .providers
            .get(provider_id)
            .ok_or_else(|| RuntimeSettingsError::UnknownProvider(provider_id.to_owned()))?;
        if let Some(reference @ CredentialRef::Store { .. }) = &provider.api_key {
            self.credentials.delete(reference)?;
        }
        let id = provider_id.to_owned();
        Ok(self.store.update(settings.revision, move |s| {
            if let Some(provider) = s.providers.get_mut(&id) {
                provider.api_key = None;
            }
            Ok(())
        })?)
    }
}

impl HostConfig {
    /// Build a host from layered settings (PLAN.md §22.1.2 item 4).
    ///
    /// * `model` is the effective model and must be in `registry`.
    /// * `allow_shell` turns on the approval-gated `run` tool ([`approve_commands`](HostConfig::approve_commands));
    ///   it never auto-approves. Without the grant `run` is not registered.
    /// * `allow_write` is copied onto [`HostConfig::allow_write`]. The default user document denies it.
    ///   `edit` and `write` stay registered; dispatch refuses them. [`HostConfig::new`] (CLI, TUI, tests)
    ///   leaves writes on so that path does not pick up this default.
    /// * `allow_network` is copied onto [`HostConfig::allow_network`]. No network tool exists, so the
    ///   registry is unchanged either way. Project `.mc/config.toml` cannot set either grant.
    /// * The provider factory reads each provider's `base_url` and resolved API key from settings and the
    ///   credential store, falling back to the environment and OpenCode config for anything unset.
    ///
    /// `root` is the workspace. Other `HostConfig` fields keep their [`HostConfig::new`] defaults.
    pub fn from_settings(
        root: impl Into<PathBuf>,
        registry: ModelRegistry,
        effective: &EffectiveSettings,
        credentials: &CredentialStore,
    ) -> Result<Self, RuntimeSettingsError> {
        let retry = RetryHandle::detached(&effective.retry, &effective.providers);
        Self::from_settings_with_retry(root, registry, effective, credentials, &retry)
    }

    fn from_settings_with_retry(
        root: impl Into<PathBuf>,
        registry: ModelRegistry,
        effective: &EffectiveSettings,
        credentials: &CredentialStore,
        retry: &RetryHandle,
    ) -> Result<Self, RuntimeSettingsError> {
        let resolved_model = registry
            .resolve_id(&effective.model)
            .ok_or_else(|| RuntimeSettingsError::UnknownModel(effective.model.clone()))?;
        let resolved_model = resolved_model.to_owned();
        let selected_provider = registry.models[&resolved_model].provider.clone();
        let registry_providers = registry.providers.clone();
        let mut config = Self::new(root, registry, resolved_model);
        // The effective mode is pinned for this host: a settings-built host without a `RuntimeSettings` has no live
        // settings to follow. `RuntimeSettings::host_config` replaces this with a control that does.
        config.sandbox = Some(SandboxControl::heel(
            SandboxHandle::detached(effective),
            config.root.clone(),
            &Paths::platform(),
            Some(effective.sandbox_mode),
        ));
        config.approve_commands = effective.permissions.allow_shell;
        config.allow_write = effective.permissions.allow_write;
        config.allow_network = effective.permissions.allow_network;
        config.title_model = effective.roles.title.clone();
        config.providers = settings_provider_factory(
            effective.providers.clone(),
            effective.provider.clone().map(|id| (selected_provider, id)),
            registry_providers,
            credentials.clone(),
            retry.clone(),
        );
        Ok(config)
    }
}

impl HostConfig {
    /// Settings, then catalog, then host: [`registry_from_catalog`](crate::registry_from_catalog) followed by
    /// [`from_settings`](Self::from_settings). Apply local overrides to `catalog` first.
    pub fn from_catalog(
        root: impl Into<PathBuf>,
        catalog: &crate::catalog::Catalog,
        effective: &EffectiveSettings,
        credentials: &CredentialStore,
    ) -> Result<Self, RuntimeSettingsError> {
        let registry = crate::catalog::registry_from_catalog(catalog, effective)?;
        Self::from_settings(root, registry, effective, credentials)
    }
}

/// Remembers exact commands for one workspace in the user settings document.
struct ProjectGrants {
    runtime: RuntimeSettings,
    root: PathBuf,
    revision: Mutex<u64>,
}

impl ProjectGrants {
    fn new(runtime: RuntimeSettings, root: PathBuf, revision: u64) -> Self {
        Self {
            runtime,
            root,
            revision: Mutex::new(revision),
        }
    }

    fn expected(&self) -> u64 {
        *self.revision.lock().unwrap_or_else(|error| error.into_inner())
    }

    fn note(&self, result: Result<Settings, RuntimeSettingsError>) -> Result<Settings, ProjectStoreError> {
        match result {
            Ok(saved) => {
                *self.revision.lock().unwrap_or_else(|error| error.into_inner()) = saved.revision;
                Ok(saved)
            }
            Err(RuntimeSettingsError::Settings(SettingsError::RevisionConflict { expected, actual })) => {
                *self.revision.lock().unwrap_or_else(|error| error.into_inner()) = actual;
                Err(ProjectStoreError::RevisionConflict { expected, actual })
            }
            Err(_) => Err(ProjectStoreError::Failed),
        }
    }
}

impl ProjectCommandStore for ProjectGrants {
    fn remember(&self, command: &str) -> Result<(), ProjectStoreError> {
        self.note(
            self.runtime
                .remember_project_command(&self.root, command, self.expected()),
        )?;
        Ok(())
    }

    fn forget(&self, command: &str) -> Result<bool, ProjectStoreError> {
        let expected = self.expected();
        match self.runtime.forget_project_command(&self.root, command, expected) {
            Ok((saved, removed)) => {
                *self.revision.lock().unwrap_or_else(|error| error.into_inner()) = saved.revision;
                Ok(removed)
            }
            Err(error) => match self.note(Err(error)) {
                Err(error) => Err(error),
                Ok(_) => Err(ProjectStoreError::Failed),
            },
        }
    }
}

/// The provider id in settings for a registry provider name: an exact match, else the selected provider when
/// the registry provider is the one the selected model uses.
fn settings_provider<'a>(
    providers: &'a BTreeMap<String, ProviderDefinition>,
    selected: Option<&'a (String, String)>,
    registry_provider: &str,
) -> Option<(&'a str, &'a ProviderDefinition)> {
    providers
        .get_key_value(registry_provider)
        .map(|(id, definition)| (id.as_str(), definition))
        .or_else(|| {
            selected
                .filter(|(registry_name, _)| registry_name == registry_provider)
                .and_then(|(_, id)| providers.get_key_value(id))
                .map(|(id, definition)| (id.as_str(), definition))
        })
}

/// A [`ProviderFactory`] that takes endpoint and key per field from, in order: the settings provider
/// (key via the credential store), the registry `[providers]` entry, then `provider_with`'s environment and
/// OpenCode fallbacks. Error text never contains a secret.
pub(crate) fn settings_provider_factory(
    providers: BTreeMap<String, ProviderDefinition>,
    selected: Option<(String, String)>,
    registry_providers: BTreeMap<String, ProviderEntry>,
    credentials: CredentialStore,
    retry: RetryHandle,
) -> ProviderFactory {
    Arc::new(move |spec| {
        let (definition_id, definition) = match settings_provider(&providers, selected.as_ref(), &spec.provider) {
            Some((id, definition)) => (Some(id.to_owned()), Some(definition)),
            None => (None, None),
        };
        let entry = registry_providers.get(&spec.provider);
        let no_auth = definition.is_some_and(|d| d.auth == mc_settings::ProviderAuth::None)
            || (definition.is_none() && entry.and_then(|e| e.auth) == Some(RegistryAuth::None));
        let (endpoint, key) = if no_auth {
            (
                definition
                    .and_then(|d| d.base_url.clone())
                    .or_else(|| entry.and_then(|e| e.base_url.clone())),
                None,
            )
        } else {
            layered_endpoint_key(definition, entry, &credentials)
                .map_err(|e| format!("provider `{}`: {e}", spec.provider))?
        };
        provider_with_retry(
            spec,
            endpoint,
            key,
            if no_auth { RegistryAuth::None } else { RegistryAuth::Key },
            Some(retry.resolver(definition_id, entry.and_then(|e| e.retry.clone()))),
        )
    })
}

/// Endpoint and key per field: settings definition (key via the store), else the registry entry; `None` leaves
/// the environment and OpenCode fallbacks to `provider_with`.
fn layered_endpoint_key(
    definition: Option<&ProviderDefinition>,
    entry: Option<&ProviderEntry>,
    credentials: &CredentialStore,
) -> Result<(Option<String>, Option<SecretString>), CredentialError> {
    let endpoint = definition
        .and_then(|d| d.base_url.clone())
        .or_else(|| entry.and_then(|e| e.base_url.clone()));
    let key = match definition.and_then(|d| d.api_key.as_ref()) {
        Some(reference) => credentials.resolve(reference)?,
        None => None,
    }
    .or_else(|| {
        entry
            .and_then(|e| e.api_key.clone())
            .filter(|k| !k.is_empty())
            .map(SecretString::new)
    });
    Ok((endpoint, key))
}

#[cfg(test)]
mod tests {
    use std::fs;

    use mc_settings::{MemoryCredentialBackend, ProviderKind};

    use super::*;

    const REGISTRY: &str = "[models.m1]\nprovider = \"prov-a\"\n[models.m2]\nprovider = \"prov-b\"\n";

    fn registry() -> ModelRegistry {
        ModelRegistry::from_toml_str(REGISTRY).unwrap()
    }

    fn store_with_env(env: &'static [(&'static str, &'static str)]) -> CredentialStore {
        CredentialStore::new(Arc::new(MemoryCredentialBackend::default()))
            .with_env_lookup(move |name| env.iter().find(|(k, _)| *k == name).map(|(_, v)| (*v).to_owned()))
    }

    fn runtime(dir: &Path, credentials: CredentialStore) -> RuntimeSettings {
        RuntimeSettings::new(Paths::app_dirs(dir.join("data"), dir.join("config")), credentials)
    }

    fn seed(runtime: &RuntimeSettings) -> Settings {
        let mut settings = Settings::default();
        settings.general.default_model = Some("m1".into());
        settings.general.default_provider = Some("prov-a".into());
        settings.permissions.allow_shell = true;
        settings.providers.insert(
            "prov-a".into(),
            ProviderDefinition {
                kind: Some(ProviderKind::Custom),
                base_url: Some("http://127.0.0.1:9/v1".into()),
                api_key: Some(CredentialRef::env("PROV_A_KEY")),
                models: vec!["m1".into()],
                trusted: true,
                ..Default::default()
            },
        );
        settings.providers.insert(
            "prov-b".into(),
            ProviderDefinition {
                models: vec!["m2".into()],
                ..Default::default()
            },
        );
        runtime.save(&settings, 0).unwrap()
    }

    #[test]
    fn local_host_keeps_writes_on() {
        let dir = tempfile::tempdir().unwrap();
        let config = HostConfig::new(dir.path(), registry(), "m1");
        assert!(
            config.allow_write,
            "CLI, TUI and tests edit unless settings say otherwise"
        );
        assert!(!config.allow_network, "no network tool is offered by default");
    }

    #[test]
    fn sandbox_mode_is_read_and_set_like_the_retry_policy_and_defaults_to_unsandboxed() {
        let dir = tempfile::tempdir().unwrap();
        let runtime = runtime(dir.path(), store_with_env(&[]));
        assert_eq!(
            runtime.sandbox_mode().unwrap(),
            SandboxMode::Unsandboxed,
            "absent means unsandboxed"
        );
        let saved = runtime.set_sandbox_mode(SandboxMode::Sandboxed).unwrap();
        assert_eq!(saved.sandbox_mode, SandboxMode::Sandboxed);
        assert_eq!(runtime.sandbox_mode().unwrap(), SandboxMode::Sandboxed);
        let text = fs::read_to_string(runtime.paths().config_file()).unwrap();
        assert!(text.contains("sandbox_mode = \"sandboxed\""), "{text}");
        runtime.set_sandbox_mode(SandboxMode::Unsandboxed).unwrap();
        assert_eq!(runtime.sandbox_mode().unwrap(), SandboxMode::Unsandboxed);
    }

    #[test]
    fn network_rules_are_validated_before_anything_is_written() {
        let dir = tempfile::tempdir().unwrap();
        let runtime = runtime(dir.path(), store_with_env(&[]));
        runtime
            .set_network_rules(
                vec!["registry.example.test".into(), "*.cdn.example.test".into()],
                vec!["ads.example.test".into()],
            )
            .unwrap();
        let (allow, deny) = runtime.network_rules().unwrap();
        assert_eq!(allow, ["registry.example.test", "*.cdn.example.test"]);
        assert_eq!(deny, ["ads.example.test"]);
        let revision = runtime.load().unwrap().revision;
        assert!(runtime.set_network_rules(vec!["https://nope".into()], vec![]).is_err());
        assert_eq!(
            runtime.load().unwrap().revision,
            revision,
            "a rejected change writes nothing"
        );
        assert!(runtime.set_network_ask_timeout_secs(Some(0)).is_err());
        assert_eq!(
            runtime
                .set_network_ask_timeout_secs(Some(30))
                .unwrap()
                .network_ask_timeout_secs(),
            30
        );
    }

    #[test]
    fn a_host_built_from_settings_follows_the_saved_mode_and_a_session_override_wins() {
        let dir = tempfile::tempdir().unwrap();
        let runtime = runtime(dir.path(), store_with_env(&[]));
        seed(&runtime);
        let off = runtime
            .host_config(dir.path(), registry(), &SessionOverrides::default())
            .unwrap();
        let control = off
            .sandbox
            .clone()
            .expect("settings-built hosts carry a sandbox control");
        assert_eq!(control.mode(), SandboxMode::Unsandboxed);
        assert_eq!(control.guarantee(), mc_sandbox::Guarantee::RulesOnly);

        // The saved mode applies to the host that already exists, from its next command.
        runtime.set_sandbox_mode(SandboxMode::Sandboxed).unwrap();
        assert_eq!(control.mode(), SandboxMode::Sandboxed);
        // Until it has started, nothing claims to be jailed.
        assert_eq!(control.guarantee(), mc_sandbox::Guarantee::RulesOnly);

        let overridden = runtime
            .host_config(
                dir.path(),
                registry(),
                &SessionOverrides {
                    sandbox_mode: Some(SandboxMode::Unsandboxed),
                    ..SessionOverrides::default()
                },
            )
            .unwrap();
        assert_eq!(overridden.sandbox.unwrap().mode(), SandboxMode::Unsandboxed);
        assert_eq!(control.mode(), SandboxMode::Sandboxed, "an override is per session");
    }

    #[test]
    fn an_always_answer_is_written_back_to_the_settings_file_and_seen_by_every_host() {
        let dir = tempfile::tempdir().unwrap();
        let runtime = runtime(dir.path(), store_with_env(&[]));
        seed(&runtime);
        let a = runtime
            .host_config(dir.path(), registry(), &SessionOverrides::default())
            .unwrap();
        let b = runtime
            .host_config(dir.path(), registry(), &SessionOverrides::default())
            .unwrap();
        let (a, b) = (a.sandbox.unwrap(), b.sandbox.unwrap());
        assert!(a.engine().rules().add_allow("Answered.Example.test"));
        assert!(a.engine().rules().add_deny("tracker.example.test"));
        let (allow, deny) = runtime.network_rules().unwrap();
        assert_eq!(allow, ["answered.example.test"], "persisted in the user document");
        assert_eq!(deny, ["tracker.example.test"]);
        runtime
            .set_network_rules(
                vec!["answered.example.test".into(), "later.example.test".into()],
                vec![],
            )
            .unwrap();
        assert!(
            b.engine().rules().is_allowed("later.example.test"),
            "a settings change reaches running hosts"
        );
        assert!(!b.engine().rules().is_denied("tracker.example.test"));
    }

    #[test]
    fn settings_map_to_host_config() {
        let dir = tempfile::tempdir().unwrap();
        let runtime = runtime(dir.path(), store_with_env(&[]));
        seed(&runtime);
        let config = runtime
            .host_config(dir.path(), registry(), &SessionOverrides::default())
            .unwrap();
        assert_eq!(config.model, "m1");
        assert!(
            config.approve_commands,
            "allow_shell enables the approval-gated run tool"
        );
        assert!(config.run_commands.is_empty(), "settings never auto-allow commands");
        assert!(!config.allow_write, "allow_write stays denied until the user grants it");
        assert!(
            !config.allow_network,
            "allow_network stays denied until the user grants it"
        );
        assert!(!config.bare);

        runtime
            .update(1, |s| {
                s.permissions.allow_write = true;
                s.permissions.allow_network = true;
                Ok(())
            })
            .unwrap();
        let granted = runtime
            .host_config(dir.path(), registry(), &SessionOverrides::default())
            .unwrap();
        assert!(granted.allow_write);
        assert!(granted.allow_network);
        runtime
            .update(2, |s| {
                s.permissions.allow_write = false;
                s.permissions.allow_network = false;
                Ok(())
            })
            .unwrap();

        // Without the grant, `run` stays unregistered.
        runtime
            .update(3, |s| {
                s.permissions.allow_shell = false;
                Ok(())
            })
            .unwrap();
        let config = runtime
            .host_config(dir.path(), registry(), &SessionOverrides::default())
            .unwrap();
        assert!(!config.approve_commands);
    }

    #[test]
    fn layering_session_beats_project_beats_user() {
        let dir = tempfile::tempdir().unwrap();
        let runtime = runtime(dir.path(), store_with_env(&[]));
        seed(&runtime);
        let project = dir.path().join("project");
        fs::create_dir_all(project.join(".mc")).unwrap();
        fs::write(
            ProjectDefaults::path_for(&project),
            "[general]\ndefault_model = \"m2\"\n",
        )
        .unwrap();

        let from_project = runtime
            .host_config(&project, registry(), &SessionOverrides::default())
            .unwrap();
        assert_eq!(from_project.model, "m2", "project layer overrides user");
        assert!(!from_project.allow_write, "a project file cannot grant writes");
        assert!(!from_project.allow_network, "a project file cannot grant network");

        let session = SessionOverrides {
            model: Some("m1".into()),
            ..Default::default()
        };
        let from_session = runtime.host_config(&project, registry(), &session).unwrap();
        assert_eq!(from_session.model, "m1", "session layer overrides project");

        let no_project = runtime
            .host_config(dir.path().join("elsewhere"), registry(), &SessionOverrides::default())
            .unwrap();
        assert_eq!(no_project.model, "m1", "missing project file falls through to user");
    }

    #[test]
    fn project_layer_cannot_grant_permissions_or_define_providers() {
        let dir = tempfile::tempdir().unwrap();
        let runtime = runtime(dir.path(), store_with_env(&[]));
        seed(&runtime);
        let project = dir.path().join("project");
        fs::create_dir_all(project.join(".mc")).unwrap();
        fs::write(
            ProjectDefaults::path_for(&project),
            "[permissions]\nallow_write = true\nallow_network = true\n",
        )
        .unwrap();
        let err = runtime
            .host_config(&project, registry(), &SessionOverrides::default())
            .err()
            .expect("expected an error");
        assert!(matches!(
            err,
            RuntimeSettingsError::Settings(SettingsError::Parse { .. })
        ));
    }

    #[test]
    fn unknown_model_and_missing_model_are_typed_errors() {
        let dir = tempfile::tempdir().unwrap();
        let runtime = runtime(dir.path(), store_with_env(&[]));
        seed(&runtime);
        let session = SessionOverrides {
            model: Some("not-in-registry".into()),
            ..Default::default()
        };
        assert!(matches!(
            runtime.host_config(dir.path(), registry(), &session).err().expect("expected an error"),
            RuntimeSettingsError::UnknownModel(m) if m == "not-in-registry"
        ));

        let empty = tempfile::tempdir().unwrap();
        let fresh = self::runtime(empty.path(), store_with_env(&[]));
        assert!(matches!(
            fresh
                .host_config(empty.path(), registry(), &SessionOverrides::default())
                .err()
                .expect("expected an error"),
            RuntimeSettingsError::Settings(SettingsError::Validation(_))
        ));
    }

    #[test]
    fn provider_factory_uses_settings_endpoint_and_key() {
        let mut providers = BTreeMap::new();
        providers.insert(
            "prov-a".to_owned(),
            ProviderDefinition {
                base_url: Some("http://127.0.0.1:9/v1".into()),
                api_key: Some(CredentialRef::env("PROV_A_KEY")),
                ..Default::default()
            },
        );
        let factory = settings_provider_factory(
            providers,
            Some(("prov-a".into(), "prov-a".into())),
            BTreeMap::new(),
            store_with_env(&[("PROV_A_KEY", "sk-from-env")]),
            RetryHandle::default(),
        );
        let spec = registry().models["m1"].clone();
        assert!(factory(&spec).is_ok());
    }

    #[test]
    fn provider_factory_reports_missing_store_without_secrets() {
        let mut providers = BTreeMap::new();
        providers.insert(
            "prov-a".to_owned(),
            ProviderDefinition {
                base_url: Some("http://127.0.0.1:9/v1".into()),
                api_key: Some(CredentialRef::store(CREDENTIAL_SERVICE, "prov-a")),
                ..Default::default()
            },
        );
        let credentials = CredentialStore::unavailable("no secret service").with_env_lookup(|_| None);
        let factory = settings_provider_factory(providers, None, BTreeMap::new(), credentials, RetryHandle::default());
        let spec = registry().models["m1"].clone();
        let Err(message) = factory(&spec) else {
            panic!("expected a missing-store error");
        };
        assert!(message.contains("no secure credential store"), "{message}");
        assert!(message.contains("MC_API_KEY_PROV_A"), "{message}");
    }

    #[test]
    fn registry_provider_name_may_differ_from_settings_provider_id() {
        let providers = BTreeMap::from([(
            "settings-id".to_owned(),
            ProviderDefinition {
                base_url: Some("http://x".into()),
                ..Default::default()
            },
        )]);
        let selected = Some(("prov-a".to_owned(), "settings-id".to_owned()));
        assert!(settings_provider(&providers, selected.as_ref(), "prov-a").is_some());
        assert!(settings_provider(&providers, selected.as_ref(), "prov-b").is_none());
        assert!(settings_provider(&providers, None, "prov-a").is_none());
    }

    #[test]
    fn credential_round_trip_and_status_through_the_runtime() {
        let dir = tempfile::tempdir().unwrap();
        let runtime = runtime(dir.path(), store_with_env(&[]));
        let reference = RuntimeSettings::provider_credential_ref("prov-a");
        assert_eq!(runtime.credential_status(&reference), CredentialStatus::Missing);
        runtime.save_credential(&reference, &"sk-secret-1".into()).unwrap();
        assert_eq!(
            runtime.credential_status(&reference),
            CredentialStatus::Configured(CredentialSource::Store)
        );
        assert_eq!(
            runtime.resolve_credential(&reference).unwrap().unwrap().expose(),
            "sk-secret-1"
        );
        assert!(runtime.delete_credential(&reference).unwrap());
        assert_eq!(runtime.credential_status(&reference), CredentialStatus::Missing);
    }

    #[test]
    fn set_provider_api_key_stores_secret_and_writes_only_a_reference() {
        let dir = tempfile::tempdir().unwrap();
        let runtime = runtime(dir.path(), store_with_env(&[]));
        let seeded = seed(&runtime);
        let saved = runtime
            .set_provider_api_key("prov-b", &"sk-never-in-file".into())
            .unwrap();
        assert_eq!(saved.revision, seeded.revision + 1);
        assert_eq!(
            saved.providers["prov-b"].api_key,
            Some(RuntimeSettings::provider_credential_ref("prov-b"))
        );
        let file = fs::read_to_string(runtime.paths().config_file()).unwrap();
        assert!(
            !file.contains("sk-never-in-file"),
            "secret leaked into config.toml:\n{file}"
        );
        assert!(file.contains("minimal-code"), "reference is stored:\n{file}");
        assert_eq!(
            runtime.provider_api_key("prov-b").unwrap().unwrap().expose(),
            "sk-never-in-file"
        );

        // Saving again with the reference already in place does not bump the revision.
        let again = runtime.set_provider_api_key("prov-b", &"sk-rotated".into()).unwrap();
        assert_eq!(again.revision, saved.revision);
        assert_eq!(
            runtime.provider_api_key("prov-b").unwrap().unwrap().expose(),
            "sk-rotated"
        );

        let cleared = runtime.clear_provider_api_key("prov-b").unwrap();
        assert_eq!(cleared.providers["prov-b"].api_key, None);
        assert_eq!(runtime.provider_api_key("prov-b").unwrap(), None);
        assert_eq!(
            runtime
                .resolve_credential(&RuntimeSettings::provider_credential_ref("prov-b"))
                .unwrap(),
            None,
            "the stored secret is deleted too"
        );
    }

    #[test]
    fn provider_accessors_and_unknown_provider() {
        let dir = tempfile::tempdir().unwrap();
        let runtime = runtime(dir.path(), store_with_env(&[("PROV_A_KEY", "sk-env-key")]));
        seed(&runtime);
        assert_eq!(
            runtime.provider_api_key("prov-a").unwrap().unwrap().expose(),
            "sk-env-key"
        );
        assert_eq!(runtime.provider_api_key("prov-b").unwrap(), None);
        assert_eq!(
            runtime.provider_endpoint("prov-a").as_deref(),
            Some("http://127.0.0.1:9/v1")
        );
        assert_eq!(runtime.provider_endpoint("prov-b"), None);
        assert_eq!(runtime.provider_endpoint("nope"), None);
        assert!(matches!(
            runtime.provider_api_key("nope").unwrap_err(),
            RuntimeSettingsError::UnknownProvider(_)
        ));
        assert!(matches!(
            runtime.set_provider_api_key("nope", &"s".into()).unwrap_err(),
            RuntimeSettingsError::UnknownProvider(_)
        ));
    }

    #[test]
    fn missing_secure_store_is_a_typed_error_for_save_and_status() {
        let dir = tempfile::tempdir().unwrap();
        let credentials = CredentialStore::unavailable("headless").with_env_lookup(|_| None);
        let runtime = runtime(dir.path(), credentials);
        seed(&runtime);
        let err = runtime.set_provider_api_key("prov-b", &"sk-x".into()).unwrap_err();
        assert!(matches!(
            err,
            RuntimeSettingsError::Credential(CredentialError::StoreUnavailable { .. })
        ));
        // Nothing was written to settings.
        assert_eq!(runtime.load().unwrap().providers["prov-b"].api_key, None);
        match runtime.credential_status(&RuntimeSettings::provider_credential_ref("prov-b")) {
            CredentialStatus::StoreUnavailable { fallback_env, .. } => {
                assert_eq!(fallback_env, "MC_API_KEY_PROV_B");
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn debug_output_of_runtime_types_never_shows_a_secret() {
        let dir = tempfile::tempdir().unwrap();
        let runtime = runtime(dir.path(), store_with_env(&[]));
        seed(&runtime);
        runtime.set_provider_api_key("prov-b", &"sk-debug-leak".into()).unwrap();
        let secret = runtime.provider_api_key("prov-b").unwrap();
        let shown = format!(
            "{runtime:?} {secret:?} {:?} {:?}",
            runtime.credential_status(&RuntimeSettings::provider_credential_ref("prov-b")),
            runtime.load().unwrap(),
        );
        assert!(!shown.contains("sk-debug-leak"), "{shown}");
    }

    #[test]
    fn a_stale_revision_does_not_write_a_project_command() {
        let dir = tempfile::tempdir().unwrap();
        let runtime = runtime(dir.path(), store_with_env(&[]));
        let seeded = seed(&runtime);
        let project = dir.path().join("project");
        fs::create_dir_all(&project).unwrap();
        let command = "echo keep";

        let stale = runtime.remember_project_command(&project, command, 0).unwrap_err();
        assert!(matches!(
            stale,
            RuntimeSettingsError::Settings(SettingsError::RevisionConflict { expected: 0, actual: 1 })
        ));
        assert!(runtime.load().unwrap().commands_for(&project).is_empty());

        let saved = runtime
            .remember_project_command(&project, command, seeded.revision)
            .unwrap();
        assert_eq!(saved.commands_for(&project), vec![command.to_owned()]);
        let again = runtime
            .remember_project_command(&project, command, saved.revision)
            .unwrap();
        assert_eq!(
            again.revision, saved.revision,
            "an exact duplicate does not bump the revision"
        );

        let forgotten = runtime
            .forget_project_command(&project, command, again.revision)
            .unwrap();
        assert!(forgotten.1);
        assert!(forgotten.0.commands_for(&project).is_empty());
        let missing = runtime
            .forget_project_command(&project, command, forgotten.0.revision)
            .unwrap();
        assert!(!missing.1);
        assert_eq!(missing.0.revision, forgotten.0.revision);
    }

    fn entry(url: Option<&str>, key: Option<&str>) -> ProviderEntry {
        ProviderEntry {
            base_url: url.map(Into::into),
            api_key: key.map(Into::into),
            auth: None,
            retry: None,
        }
    }

    #[test]
    fn endpoint_and_key_precedence_settings_then_registry() {
        let credentials = store_with_env(&[("PROV_A_KEY", "sk-settings")]);
        let def = ProviderDefinition {
            base_url: Some("http://settings/v1".into()),
            api_key: Some(CredentialRef::env("PROV_A_KEY")),
            ..Default::default()
        };
        let reg = entry(Some("http://registry/v1"), Some("sk-registry"));
        let (url, key) = layered_endpoint_key(Some(&def), Some(&reg), &credentials).unwrap();
        assert_eq!(url.as_deref(), Some("http://settings/v1"));
        assert_eq!(key.unwrap().expose(), "sk-settings");

        // Settings leave both unset: the registry entry fills them.
        let bare = ProviderDefinition::default();
        let (url, key) = layered_endpoint_key(Some(&bare), Some(&reg), &credentials).unwrap();
        assert_eq!(url.as_deref(), Some("http://registry/v1"));
        assert_eq!(key.unwrap().expose(), "sk-registry");

        // A reference that resolves to nothing also falls through to the registry key.
        let dangling = ProviderDefinition {
            api_key: Some(CredentialRef::env("NOT_SET")),
            ..Default::default()
        };
        let (_, key) = layered_endpoint_key(Some(&dangling), Some(&reg), &credentials).unwrap();
        assert_eq!(key.unwrap().expose(), "sk-registry");

        // Neither: None, so env / OpenCode apply inside provider_with.
        let (url, key) = layered_endpoint_key(None, None, &credentials).unwrap();
        assert!(url.is_none() && key.is_none());
    }

    #[test]
    fn factory_builds_from_registry_providers_alone() {
        let providers = BTreeMap::from([(
            "prov-a".to_owned(),
            entry(Some("http://127.0.0.1:9/v1"), Some("sk-reg")),
        )]);
        let factory = settings_provider_factory(
            BTreeMap::new(),
            None,
            providers,
            store_with_env(&[]),
            RetryHandle::default(),
        );
        assert!(factory(&registry().models["m1"]).is_ok());
    }

    #[test]
    fn import_registry_providers_round_trip_is_idempotent_and_keeps_keys_out_of_files() {
        let dir = tempfile::tempdir().unwrap();
        let runtime = runtime(dir.path(), store_with_env(&[]));
        seed(&runtime);
        let mut reg = registry();
        reg.providers
            .insert("prov-a".into(), entry(Some("http://other/v1"), Some("sk-ignored")));
        reg.providers
            .insert("prov-c".into(), entry(Some("http://c/v1"), Some("sk-secret-import")));
        reg.providers.insert("prov-d".into(), entry(Some("http://d/v1"), None));

        let report = runtime.import_registry_providers(&reg).unwrap();
        assert_eq!(report.imported, vec!["prov-c", "prov-d"]);
        assert_eq!(report.skipped, vec!["prov-a"]);
        assert!(!format!("{report:?}").contains("sk-"));

        let settings = runtime.load().unwrap();
        assert_eq!(settings.providers["prov-c"].base_url.as_deref(), Some("http://c/v1"));
        assert_eq!(settings.providers["prov-d"].api_key, None);
        assert_eq!(
            settings.providers["prov-a"].base_url.as_deref(),
            Some("http://127.0.0.1:9/v1"),
            "existing definitions are untouched"
        );
        assert_eq!(
            runtime.provider_api_key("prov-c").unwrap().unwrap().expose(),
            "sk-secret-import"
        );
        let on_disk = fs::read_to_string(dir.path().join("config").join("config.toml")).unwrap();
        assert!(
            !on_disk.contains("sk-secret-import") && !on_disk.contains("sk-ignored"),
            "{on_disk}"
        );
        assert!(!format!("{settings:?}").contains("sk-secret-import"));

        let revision = settings.revision;
        let again = runtime.import_registry_providers(&reg).unwrap();
        assert!(again.imported.is_empty());
        assert_eq!(again.skipped, vec!["prov-a", "prov-c", "prov-d"]);
        assert_eq!(
            runtime.load().unwrap().revision,
            revision,
            "no write when nothing to import"
        );
    }

    #[test]
    fn import_error_text_has_no_key() {
        let dir = tempfile::tempdir().unwrap();
        let credentials = CredentialStore::unavailable("no secret service").with_env_lookup(|_| None);
        let runtime = runtime(dir.path(), credentials);
        seed(&runtime);
        let mut reg = registry();
        reg.providers
            .insert("prov-c".into(), entry(Some("http://c/v1"), Some("sk-secret-err")));
        let err = runtime.import_registry_providers(&reg).unwrap_err();
        assert!(!err.to_string().contains("sk-secret-err") && !format!("{err:?}").contains("sk-secret-err"));
        assert!(!runtime.load().unwrap().providers.contains_key("prov-c"));
    }
}
