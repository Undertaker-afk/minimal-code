//! Session overrides and the resolved effective settings (PLAN.md §23.3).
//!
//! Precedence is **session > project > user**. A project file may tune model behaviour,
//! theme and keybindings, but permissions and provider/credential definitions always come
//! from the user document; a session only *selects* among them.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::credential::CredentialRef;
use crate::error::{Result, SettingsError};
use crate::project::ProjectDefaults;
use crate::settings::{
    ModelDefaults, PermissionSettings, ProviderDefinition, RetryPolicy, RoleSettings, SandboxMode, Settings,
};

/// Runtime, explicit overrides for one session. No grants and no new credentials.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SessionOverrides {
    /// Model id to use for this session.
    pub model: Option<String>,
    /// Already-defined provider id to use for this session.
    pub provider: Option<String>,
    /// Theme name to use for this session.
    pub theme: Option<String>,
    /// Additional or overridden keybindings.
    pub keybindings: BTreeMap<String, String>,
    /// Run this session's commands sandboxed or not, whatever the user document says.
    pub sandbox_mode: Option<SandboxMode>,
}

/// Fully resolved settings handed to CLI/TUI/GPUI.
#[derive(Clone, Debug, PartialEq)]
pub struct EffectiveSettings {
    /// Winning model id.
    pub model: String,
    /// Winning provider id, if one is defined or inferable.
    pub provider: Option<String>,
    /// Winning theme name.
    pub theme: String,
    /// Merged keybindings.
    pub keybindings: BTreeMap<String, String>,
    /// Merged model behaviour defaults.
    pub models: ModelDefaults,
    /// Global request retry policy.
    pub retry: RetryPolicy,
    /// Optional model ids for background roles.
    pub roles: RoleSettings,
    /// User-granted capabilities only.
    pub permissions: PermissionSettings,
    /// User-defined providers only.
    pub providers: BTreeMap<String, ProviderDefinition>,
    /// Winning sandbox mode: session override, else user setting. A project file cannot set it.
    pub sandbox_mode: SandboxMode,
    /// Hosts a sandboxed command may reach without asking (user document).
    pub network_allow: Vec<String>,
    /// Hosts a sandboxed command may never reach (user document).
    pub network_deny: Vec<String>,
    /// Seconds a sandboxed connection waits for an answer about an unknown host.
    pub network_ask_timeout_secs: u64,
}

impl EffectiveSettings {
    /// Merge user, project and session values with session taking precedence.
    pub fn resolve(user: &Settings, project: Option<&ProjectDefaults>, session: &SessionOverrides) -> Result<Self> {
        user.validate()?;
        if let Some(project) = project {
            project.validate()?;
        }

        let model = session
            .model
            .clone()
            .or_else(|| project.and_then(|project| project.general.default_model.clone()))
            .or_else(|| user.general.default_model.clone())
            .ok_or_else(|| SettingsError::Validation("no model selected".into()))?;

        let provider = session
            .provider
            .clone()
            .or_else(|| user.general.default_provider.clone())
            .or_else(|| infer_provider(&model, user));
        if let Some(id) = &provider
            && !user.providers.contains_key(id)
        {
            return Err(SettingsError::Validation(format!("provider `{id}` is not defined")));
        }

        let theme = session
            .theme
            .clone()
            .or_else(|| project.and_then(|project| project.theme.name.clone()))
            .or_else(|| user.theme.name.clone())
            .unwrap_or_else(|| "default".into());

        let mut keybindings = user.keybindings.clone();
        if let Some(project) = project {
            keybindings.extend(project.keybindings.clone());
        }
        keybindings.extend(session.keybindings.clone());

        let mut models = user.models.clone();
        if let Some(project) = project {
            models.overlay(&project.models);
        }
        models.validate()?;

        Ok(Self {
            model,
            provider,
            theme,
            keybindings,
            models,
            retry: user.retry.clone(),
            roles: user.roles.clone(),
            permissions: user.permissions,
            providers: user.providers.clone(),
            sandbox_mode: session.sandbox_mode.unwrap_or(user.sandbox_mode),
            network_allow: user.network_allow.clone(),
            network_deny: user.network_deny.clone(),
            network_ask_timeout_secs: user.network_ask_timeout_secs(),
        })
    }

    /// Credential reference for the selected provider, if it declares one.
    pub fn credential(&self) -> Option<&CredentialRef> {
        self.provider
            .as_ref()
            .and_then(|id| self.providers.get(id))
            .and_then(|provider| provider.api_key.as_ref())
    }
}

fn infer_provider(model: &str, user: &Settings) -> Option<String> {
    user.providers
        .iter()
        .find(|(_, provider)| provider.models.iter().any(|offered| offered == model))
        .map(|(id, _)| id.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::credential::CredentialRef;
    use crate::settings::ProviderKind;

    fn user() -> Settings {
        let mut user = Settings::default();
        user.general.default_model = Some("user-model".into());
        user.general.default_provider = Some("user-provider".into());
        user.roles.title = Some("cheap-model".into());
        user.theme.name = Some("user-theme".into());
        user.keybindings.insert("a".into(), "user-a".into());
        user.permissions.allow_network = true;
        user.providers.insert(
            "user-provider".into(),
            ProviderDefinition {
                kind: Some(ProviderKind::OpenAi),
                api_key: Some(CredentialRef::env("KEY")),
                models: vec!["user-model".into()],
                trusted: true,
                ..Default::default()
            },
        );
        user
    }

    fn project() -> ProjectDefaults {
        let mut project = ProjectDefaults::default();
        project.general.default_model = Some("project-model".into());
        project.theme.name = Some("project-theme".into());
        project.keybindings.insert("a".into(), "project-a".into());
        project.keybindings.insert("b".into(), "project-b".into());
        project
    }

    #[test]
    fn user_defaults_apply_when_alone() {
        let effective = EffectiveSettings::resolve(&user(), None, &SessionOverrides::default()).unwrap();
        assert_eq!(effective.model, "user-model");
        assert_eq!(effective.roles.title.as_deref(), Some("cheap-model"));
        assert_eq!(effective.provider.as_deref(), Some("user-provider"));
        assert_eq!(effective.theme, "user-theme");
        assert_eq!(effective.keybindings["a"], "user-a");
        assert!(effective.permissions.allow_network);
        assert_eq!(effective.credential(), Some(&CredentialRef::env("KEY")));
    }

    #[test]
    fn project_overrides_user_but_not_permissions_or_providers() {
        let user = user();
        let effective = EffectiveSettings::resolve(&user, Some(&project()), &SessionOverrides::default()).unwrap();
        assert_eq!(effective.model, "project-model");
        assert_eq!(effective.theme, "project-theme");
        assert_eq!(effective.provider.as_deref(), Some("user-provider"));
        assert_eq!(effective.keybindings["a"], "project-a");
        assert_eq!(effective.keybindings["b"], "project-b");
        assert!(effective.permissions.allow_network);
        assert!(
            !effective.permissions.allow_write,
            "a project file has no permission fields, so a denied write stays denied"
        );
        assert_eq!(effective.providers.len(), 1);
    }

    #[test]
    fn session_overrides_project_and_user() {
        let session = SessionOverrides {
            model: Some("session-model".into()),
            theme: Some("session-theme".into()),
            keybindings: BTreeMap::from([("a".into(), "session-a".into())]),
            ..Default::default()
        };
        let effective = EffectiveSettings::resolve(&user(), Some(&project()), &session).unwrap();
        assert_eq!(effective.model, "session-model");
        assert_eq!(effective.theme, "session-theme");
        assert_eq!(effective.keybindings["a"], "session-a");
        assert_eq!(effective.keybindings["b"], "project-b");
    }

    #[test]
    fn sandbox_mode_defaults_to_unsandboxed_and_a_session_override_wins() {
        let mut user = user();
        let effective = EffectiveSettings::resolve(&user, None, &SessionOverrides::default()).unwrap();
        assert_eq!(effective.sandbox_mode, SandboxMode::Unsandboxed);
        assert_eq!(effective.network_ask_timeout_secs, 120);

        user.sandbox_mode = SandboxMode::Sandboxed;
        let effective = EffectiveSettings::resolve(&user, Some(&project()), &SessionOverrides::default()).unwrap();
        assert_eq!(effective.sandbox_mode, SandboxMode::Sandboxed);

        let session = SessionOverrides {
            sandbox_mode: Some(SandboxMode::Unsandboxed),
            ..Default::default()
        };
        let effective = EffectiveSettings::resolve(&user, None, &session).unwrap();
        assert_eq!(effective.sandbox_mode, SandboxMode::Unsandboxed);
    }

    #[test]
    fn provider_is_inferred_from_model_when_unset() {
        let mut user = user();
        user.general.default_provider = None;
        let effective = EffectiveSettings::resolve(&user, None, &SessionOverrides::default()).unwrap();
        assert_eq!(effective.provider.as_deref(), Some("user-provider"));
    }

    #[test]
    fn unknown_session_provider_is_rejected() {
        let session = SessionOverrides {
            provider: Some("missing".into()),
            ..Default::default()
        };
        assert!(EffectiveSettings::resolve(&user(), None, &session).is_err());
    }

    #[test]
    fn no_model_is_an_error() {
        let user = Settings::default();
        assert!(EffectiveSettings::resolve(&user, None, &SessionOverrides::default()).is_err());
    }
}
