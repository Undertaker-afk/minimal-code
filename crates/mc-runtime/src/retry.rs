//! Live retry configuration: the settings' global [`RetryPolicy`] plus per-provider overrides, shared by every
//! provider built from them, so a saved change applies to the next request without a restart.

use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex, RwLock},
};

use mc_settings::{RetryPolicy, RetryPolicyOverrides, Settings};

/// Produces the policy for one provider; providers call it once per new request.
pub type RetryResolver = Arc<dyn Fn() -> RetryPolicy + Send + Sync>;

#[derive(Debug, Default)]
struct RetryState {
    global: RetryPolicy,
    /// Overrides of the settings' provider definitions, by settings provider id.
    providers: BTreeMap<String, RetryPolicyOverrides>,
}

/// Shared, refreshable view of the retry fields of the user settings.
#[derive(Clone, Debug, Default)]
pub(crate) struct RetryHandle(Arc<RwLock<RetryState>>);

/// One handle per config file in this process, so every `RuntimeSettings` over the same file (the desktop makes
/// several) sees a save made through any of them.
static HANDLES: LazyLock<Mutex<HashMap<PathBuf, RetryHandle>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

impl RetryHandle {
    /// The process-wide handle for `config_file`, seeded from `initial` when first created.
    pub(crate) fn shared_for(config_file: &Path, initial: Option<&Settings>) -> Self {
        let mut handles = HANDLES.lock().unwrap_or_else(|error| error.into_inner());
        handles
            .entry(config_file.to_path_buf())
            .or_insert_with(|| {
                let handle = Self::default();
                if let Some(settings) = initial {
                    handle.refresh(settings);
                }
                handle
            })
            .clone()
    }

    /// A handle that is not shared with anything, for hosts built from an [`EffectiveSettings`] snapshot.
    pub(crate) fn detached(
        global: &RetryPolicy,
        providers: &BTreeMap<String, mc_settings::ProviderDefinition>,
    ) -> Self {
        let handle = Self::default();
        handle.set(global, providers);
        handle
    }

    pub(crate) fn refresh(&self, settings: &Settings) {
        self.set(&settings.retry, &settings.providers);
    }

    fn set(&self, global: &RetryPolicy, providers: &BTreeMap<String, mc_settings::ProviderDefinition>) {
        let mut state = self.0.write().unwrap_or_else(|error| error.into_inner());
        state.global = global.clone();
        state.providers = providers
            .iter()
            .filter_map(|(id, definition)| Some((id.clone(), definition.retry.clone()?)))
            .collect();
    }

    /// The effective policy now: global, then the registry provider's overrides, then the settings provider's.
    pub(crate) fn policy(
        &self,
        settings_provider: Option<&str>,
        registry: Option<&RetryPolicyOverrides>,
    ) -> RetryPolicy {
        let state = self.0.read().unwrap_or_else(|error| error.into_inner());
        let mut policy = state.global.clone();
        if let Some(overrides) = registry {
            policy = overrides.apply_to(&policy);
        }
        if let Some(overrides) = settings_provider.and_then(|id| state.providers.get(id)) {
            policy = overrides.apply_to(&policy);
        }
        policy
    }

    /// A resolver for one provider, evaluated per request.
    pub(crate) fn resolver(
        &self,
        settings_provider: Option<String>,
        registry: Option<RetryPolicyOverrides>,
    ) -> RetryResolver {
        let handle = self.clone();
        Arc::new(move || handle.policy(settings_provider.as_deref(), registry.as_ref()))
    }
}
