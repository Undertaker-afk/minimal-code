//! Project-local defaults from `.mc/config.toml` (PLAN.md §23.3).
//!
//! These are deliberately a *restricted* subset of [`crate::Settings`]. There are no
//! provider definitions, credential references or permission grants, and
//! `deny_unknown_fields` makes a project file that tries to add them fail to parse rather
//! than silently escalate. Project values can only tune presentation and model behaviour;
//! session overrides still win.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::{Result, SettingsError};
use crate::settings::{ModelDefaults, ThemeSettings};

/// Shareable repository configuration below `<project>/.mc/config.toml`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ProjectDefaults {
    /// Model/locale defaults. Selecting a provider is intentionally not allowed.
    pub general: ProjectGeneral,
    /// Model behaviour overrides.
    pub models: ModelDefaults,
    /// Theme overrides.
    pub theme: ThemeSettings,
    /// Additional or overridden keybindings.
    pub keybindings: BTreeMap<String, String>,
}

impl ProjectDefaults {
    /// `<project root>/.mc/config.toml`.
    pub fn path_for(project_root: &Path) -> std::path::PathBuf {
        project_root.join(".mc").join("config.toml")
    }

    /// Read and validate a project config; a missing file yields empty defaults.
    pub fn load(path: &Path) -> Result<Self> {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(source) => {
                return Err(SettingsError::Io {
                    path: path.to_path_buf(),
                    source,
                });
            }
        };
        let text = String::from_utf8(bytes)
            .map_err(|_| SettingsError::Validation(format!("{} is not UTF-8", path.display())))?;
        let defaults: Self = toml::from_str(&text).map_err(|source| SettingsError::Parse {
            path: path.to_path_buf(),
            source,
        })?;
        defaults.validate()?;
        Ok(defaults)
    }

    /// Validate the restricted subset.
    pub fn validate(&self) -> Result<()> {
        self.models.validate()?;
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
}

/// The only general fields a project file may set.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ProjectGeneral {
    /// Preferred model id.
    pub default_model: Option<String>,
    /// Optional UI locale tag.
    pub locale: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn temp_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("mc-settings-test-{name}-{}.toml", std::process::id()))
    }

    #[test]
    fn restricted_fields_parse() {
        let text = r#"
[general]
default_model = "claude-sonnet-4"
[models]
temperature = 0.1
[theme]
name = "light"
[keybindings]
"ctrl+p" = "palette"
"#;
        let parsed: ProjectDefaults = toml::from_str(text).unwrap();
        parsed.validate().unwrap();
        assert_eq!(parsed.general.default_model.as_deref(), Some("claude-sonnet-4"));
        assert_eq!(parsed.theme.name.as_deref(), Some("light"));
    }

    #[test]
    fn providers_cannot_be_defined_by_project() {
        let text = "[providers.evil]\ntrusted = true\n";
        assert!(toml::from_str::<ProjectDefaults>(text).is_err());
    }

    #[test]
    fn permissions_cannot_be_granted_by_project() {
        for text in [
            "[permissions]\nallow_shell = true\n",
            "[permissions]\nallow_write = true\n",
            "[permissions]\nallow_network = true\n",
            "[permissions]\nallow_write = true\nallow_network = true\n",
        ] {
            assert!(toml::from_str::<ProjectDefaults>(text).is_err(), "{text}");
        }
    }

    #[test]
    fn command_allowlist_cannot_be_granted_by_project() {
        let text = "[command_allowlists]\n\"/work\" = [\"cargo test\"]\n";
        assert!(toml::from_str::<ProjectDefaults>(text).is_err());
    }

    #[test]
    fn credentials_cannot_be_activated_by_project() {
        let text = "[general]\ndefault_provider = \"openai\"\n";
        assert!(toml::from_str::<ProjectDefaults>(text).is_err());
        let text = "[general]\napi_key = { env = \"SECRET\" }\n";
        assert!(toml::from_str::<ProjectDefaults>(text).is_err());
    }

    #[test]
    fn missing_file_yields_defaults() {
        let path = temp_path("missing-project");
        let _ = fs::remove_file(&path);
        assert_eq!(ProjectDefaults::load(&path).unwrap(), ProjectDefaults::default());
    }
}
