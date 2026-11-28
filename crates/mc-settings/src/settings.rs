//! Typed user preferences stored in `config.toml` (PLAN.md §23.3).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::credential::CredentialRef;
use crate::error::{Result, SettingsError};

/// Revision of a never-written document; the first successful save writes revision 1.
pub const DEFAULT_REVISION: u64 = 0;

/// The complete user preference document.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    /// Monotonic revision used for stale-writer detection.
    pub revision: u64,
    /// General defaults.
    pub general: GeneralSettings,
    /// Default sampling/limit values for models.
    pub models: ModelDefaults,
    /// Optional model ids for background roles (PLAN.md §21.9).
    pub roles: RoleSettings,
    /// Provider definitions. Keys are treated as trusted provider ids.
    pub providers: BTreeMap<String, ProviderDefinition>,
    /// Theme selection.
    pub theme: ThemeSettings,
    /// Key chord to command name.
    pub keybindings: BTreeMap<String, String>,
    /// User-granted capabilities; project defaults cannot set these.
    pub permissions: PermissionSettings,
}

impl Settings {
    /// Validate semantic constraints before serializing or after parsing.
    pub fn validate(&self) -> Result<()> {
        if let Some(provider) = &self.general.default_provider
            && !self.providers.contains_key(provider)
        {
            return Err(SettingsError::Validation(format!(
                "default provider `{provider}` is not defined"
            )));
        }
        self.models.validate()?;
        self.roles.validate()?;
        for (id, provider) in &self.providers {
            if id.trim().is_empty() || id == "." || id == ".." || id.contains('/') || id.contains('\\') {
                return Err(SettingsError::Validation(format!("invalid provider id `{id}`")));
            }
            if let Some(url) = &provider.base_url
                && !(url.starts_with("http://") || url.starts_with("https://"))
            {
                return Err(SettingsError::Validation(format!(
                    "provider `{id}` base_url must be an http(s) URL"
                )));
            }
            if let Some(key) = &provider.api_key {
                key.validate()?;
            }
        }
        self.theme.validate()?;
        for (chord, action) in &self.keybindings {
            if chord.trim().is_empty() || action.trim().is_empty() {
                return Err(SettingsError::Validation(
                    "keybindings need a chord and an action".into(),
                ));
            }
        }
        Ok(())
    }

    /// Serialize to the canonical TOML form used by [`crate::SettingsStore`].
    pub fn to_toml(&self) -> Result<String> {
        Ok(toml::to_string_pretty(self)?)
    }
}

/// Broad defaults that apply when nothing more specific is set.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GeneralSettings {
    /// Model id used when neither project nor session selects one.
    pub default_model: Option<String>,
    /// Provider id used when neither session nor inference selects one.
    pub default_provider: Option<String>,
    /// Optional UI locale tag.
    pub locale: Option<String>,
}

/// Sampling and limit defaults.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ModelDefaults {
    /// Sampling temperature, 0.0–2.0.
    pub temperature: Option<f64>,
    /// Maximum output tokens.
    pub max_tokens: Option<u64>,
    /// Per-request timeout in milliseconds.
    pub timeout_ms: Option<u64>,
}

impl ModelDefaults {
    /// Overlay fields set in `other` onto `self`.
    pub fn overlay(&mut self, other: &Self) {
        if other.temperature.is_some() {
            self.temperature = other.temperature;
        }
        if other.max_tokens.is_some() {
            self.max_tokens = other.max_tokens;
        }
        if other.timeout_ms.is_some() {
            self.timeout_ms = other.timeout_ms;
        }
    }

    pub(crate) fn validate(&self) -> Result<()> {
        if let Some(temperature) = self.temperature
            && !(0.0..=2.0).contains(&temperature)
        {
            return Err(SettingsError::Validation("temperature must be between 0 and 2".into()));
        }
        if self.max_tokens == Some(0) {
            return Err(SettingsError::Validation("max_tokens must be positive".into()));
        }
        if self.timeout_ms == Some(0) {
            return Err(SettingsError::Validation("timeout_ms must be positive".into()));
        }
        Ok(())
    }
}

/// Model ids for optional background roles (PLAN.md §21.9). A role without a model id is disabled: the
/// host falls back to a local, network-free behaviour and never calls a provider for it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RoleSettings {
    /// Cheap model used to write a chat title from its first turn.
    pub title: Option<String>,
}

impl RoleSettings {
    pub(crate) fn validate(&self) -> Result<()> {
        if let Some(model) = &self.title {
            validate_role_model("title", model)?;
        }
        Ok(())
    }
}

fn validate_role_model(role: &str, model: &str) -> Result<()> {
    if model.trim().is_empty() {
        return Err(SettingsError::Validation(format!("role `{role}` model is empty")));
    }
    if model.chars().count() > 256 || model.chars().any(char::is_control) {
        return Err(SettingsError::Validation(format!("invalid model id for role `{role}`")));
    }
    Ok(())
}

/// Supported provider families.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    /// OpenAI-compatible chat API.
    OpenAi,
    /// Anthropic Messages API.
    Anthropic,
    /// Local Ollama daemon.
    Ollama,
    /// User-defined custom endpoint.
    Custom,
}

/// One configured provider. API keys are references only.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ProviderDefinition {
    /// API family; absent means [`ProviderKind::Custom`].
    pub kind: Option<ProviderKind>,
    /// Optional endpoint override.
    pub base_url: Option<String>,
    /// Credential reference — a literal secret cannot be represented here.
    pub api_key: Option<CredentialRef>,
    /// Models offered by this provider.
    pub models: Vec<String>,
    /// Marked trusted by the user; project files cannot change this.
    pub trusted: bool,
}

/// Theme selection and accent colour.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ThemeSettings {
    /// Theme name; `default` when unset.
    pub name: Option<String>,
    /// `#RRGGBB` accent colour.
    pub accent: Option<String>,
}

impl ThemeSettings {
    pub(crate) fn validate(&self) -> Result<()> {
        if let Some(accent) = &self.accent {
            let bytes = accent.as_bytes();
            if bytes.len() != 7 || bytes[0] != b'#' || !bytes[1..].iter().all(|byte| byte.is_ascii_hexdigit()) {
                return Err(SettingsError::Validation(format!("invalid accent colour `{accent}`")));
            }
        }
        Ok(())
    }
}

/// Explicitly user-granted capabilities. Everything defaults to denied.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PermissionSettings {
    /// Allow outbound network access.
    pub allow_network: bool,
    /// Allow shell commands.
    pub allow_shell: bool,
    /// Allow workspace writes.
    pub allow_write: bool,
    /// Cap on shell commands per session.
    pub max_shell_commands: Option<u32>,
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL: &str = r##"
revision = 1

[general]
default_model = "gpt-4o-mini"
default_provider = "openai"

[models]
temperature = 0.2
max_tokens = 4096

[roles]
title = "gpt-4o-mini"

[providers.openai]
kind = "open_ai"
base_url = "https://api.openai.com/v1"
api_key = { env = "OPENAI_API_KEY" }
models = ["gpt-4o-mini"]
trusted = true

[theme]
name = "dark"
accent = "#7C3AED"

[keybindings]
"ctrl+k" = "search"

[permissions]
allow_shell = true
"##;

    #[test]
    fn typed_toml_round_trips() {
        let settings: Settings = toml::from_str(FULL).unwrap();
        settings.validate().unwrap();
        assert_eq!(settings.revision, 1);
        assert_eq!(settings.general.default_model.as_deref(), Some("gpt-4o-mini"));
        assert_eq!(settings.roles.title.as_deref(), Some("gpt-4o-mini"));
        assert_eq!(
            settings.providers["openai"].api_key,
            Some(CredentialRef::env("OPENAI_API_KEY"))
        );
        assert!(settings.permissions.allow_shell);
        assert!(!settings.permissions.allow_network);
        let text = settings.to_toml().unwrap();
        let reparsed: Settings = toml::from_str(&text).unwrap();
        assert_eq!(reparsed, settings);
    }

    #[test]
    fn unknown_field_is_rejected() {
        let bad = FULL.replace("trusted = true", "trusted = true\napi_secret = \"literal\"");
        assert!(toml::from_str::<Settings>(&bad).is_err());
    }

    #[test]
    fn literal_secret_in_provider_is_rejected() {
        let bad = FULL.replace("{ env = \"OPENAI_API_KEY\" }", "\"sk-live-key\"");
        assert!(toml::from_str::<Settings>(&bad).is_err());
    }

    #[test]
    fn semantic_validation_catches_unknown_default_provider() {
        let bad = FULL.replace("default_provider = \"openai\"", "default_provider = \"missing\"");
        let settings: Settings = toml::from_str(&bad).unwrap();
        assert!(settings.validate().is_err());
    }

    #[test]
    fn default_document_has_revision_zero() {
        let settings = Settings::default();
        assert_eq!(settings.revision, DEFAULT_REVISION);
        settings.validate().unwrap();
    }

    #[test]
    fn roles_are_optional_and_validated() {
        let settings = Settings::default();
        assert_eq!(settings.roles, RoleSettings::default());
        settings.validate().unwrap();

        let bad = FULL.replace("title = \"gpt-4o-mini\"", "title = \"  \"");
        let settings: Settings = toml::from_str(&bad).unwrap();
        assert!(settings.validate().is_err());
    }

    #[test]
    fn model_defaults_overlay_only_present_fields() {
        let mut base = ModelDefaults {
            temperature: Some(0.1),
            max_tokens: Some(100),
            timeout_ms: Some(1000),
        };
        base.overlay(&ModelDefaults {
            temperature: Some(0.9),
            ..Default::default()
        });
        assert_eq!(base.temperature, Some(0.9));
        assert_eq!(base.max_tokens, Some(100));
        assert_eq!(base.timeout_ms, Some(1000));
    }
}
