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
    ProviderDefinition, SecretString, SessionOverrides, Settings, SettingsError, SettingsStore,
};
use mc_tokens::ModelRegistry;

use crate::{
    host::{HostConfig, ProjectCommandStore, ProjectStoreError},
    provider::{ProviderFactory, provider_with},
};

/// Service name under which the backend stores provider API keys.
pub const CREDENTIAL_SERVICE: &str = "minimal-code";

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
}

impl RuntimeSettings {
    /// Settings under `paths` with a given credential store (tests inject an in-memory one).
    pub fn new(paths: Paths, credentials: CredentialStore) -> Self {
        let store = SettingsStore::new(paths.config_file());
        Self {
            paths,
            store,
            credentials,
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
    pub fn save(&self, settings: &Settings, expected_revision: u64) -> Result<Settings, RuntimeSettingsError> {
        Ok(self.store.save(settings, expected_revision)?)
    }

    /// Read-modify-write under one lock.
    pub fn update(
        &self,
        expected_revision: u64,
        mutate: impl FnOnce(&mut Settings) -> Result<(), SettingsError>,
    ) -> Result<Settings, RuntimeSettingsError> {
        Ok(self.store.update(expected_revision, mutate)?)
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
        let project = ProjectDefaults::load(&ProjectDefaults::path_for(&root))?;
        let effective = EffectiveSettings::resolve(&user, Some(&project), session)?;
        let mut config = HostConfig::from_settings(root.clone(), registry, &effective, &self.credentials)?;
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
        let selected_provider = registry
            .models
            .get(&effective.model)
            .ok_or_else(|| RuntimeSettingsError::UnknownModel(effective.model.clone()))?
            .provider
            .clone();
        let mut config = Self::new(root, registry, effective.model.clone());
        config.approve_commands = effective.permissions.allow_shell;
        config.allow_write = effective.permissions.allow_write;
        config.allow_network = effective.permissions.allow_network;
        config.title_model = effective.roles.title.clone();
        config.providers = settings_provider_factory(
            effective.providers.clone(),
            effective.provider.clone().map(|id| (selected_provider, id)),
            credentials.clone(),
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
    selected: Option<&(String, String)>,
    registry_provider: &str,
) -> Option<&'a ProviderDefinition> {
    providers.get(registry_provider).or_else(|| {
        selected
            .filter(|(registry_name, _)| registry_name == registry_provider)
            .and_then(|(_, id)| providers.get(id))
    })
}

/// A [`ProviderFactory`] that takes endpoint and key from settings. Error text never contains a secret.
pub(crate) fn settings_provider_factory(
    providers: BTreeMap<String, ProviderDefinition>,
    selected: Option<(String, String)>,
    credentials: CredentialStore,
) -> ProviderFactory {
    Arc::new(move |spec| {
        let definition = settings_provider(&providers, selected.as_ref(), &spec.provider);
        let endpoint = definition.and_then(|d| d.base_url.clone());
        let key = match definition.and_then(|d| d.api_key.as_ref()) {
            Some(reference) => credentials
                .resolve(reference)
                .map_err(|e| format!("provider `{}`: {e}", spec.provider))?,
            None => None,
        };
        provider_with(spec, endpoint, key)
    })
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
            store_with_env(&[("PROV_A_KEY", "sk-from-env")]),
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
        let factory = settings_provider_factory(providers, None, credentials);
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
}
