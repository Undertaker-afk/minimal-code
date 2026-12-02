use mc_runtime::{CredentialStatus, RuntimeSettings, SecretString, Settings};

/// UI-free connection state. Never holds the secret.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Connection {
    pub(crate) base_url: String,
    pub(crate) model: String,
    pub(crate) key: KeyState,
}

/// Key state shown in the UI.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) enum KeyState {
    #[default]
    None,
    Saved,
    Unavailable(String),
}

/// How to change the stored key on save.
pub(crate) enum KeyChange {
    Keep,
    Replace(SecretString),
    Remove,
}

pub(crate) fn load(rt: &RuntimeSettings) -> Result<Connection, String> {
    let settings = rt.load().map_err(err_string)?;
    let provider_id = provider_id(&settings);
    let Some(def) = settings.providers.get(&provider_id) else {
        return Ok(Connection::default());
    };

    let base_url = def.base_url.clone().unwrap_or_default();
    let model = settings.general.default_model.clone().unwrap_or_default();

    let key = match &def.api_key {
        None => KeyState::None,
        Some(reference) => match rt.credential_status(reference) {
            CredentialStatus::Configured(_) => KeyState::Saved,
            CredentialStatus::Missing => KeyState::None,
            CredentialStatus::StoreUnavailable { reason, .. } => KeyState::Unavailable(short_reason(&reason)),
            CredentialStatus::Failed(reason) => KeyState::Unavailable(short_reason(&reason)),
        },
    };

    Ok(Connection { base_url, model, key })
}

pub(crate) fn save(rt: &RuntimeSettings, base_url: &str, model: &str, key: KeyChange) -> Result<Connection, String> {
    let base_url = normalize_base_url(base_url);
    let model = model.trim().to_owned();

    let mut settings = rt.load().map_err(err_string)?;
    let provider_id = provider_id(&settings);
    let old_base_url = settings
        .providers
        .get(&provider_id)
        .and_then(|d| d.base_url.as_deref())
        .map(normalize_base_url)
        .unwrap_or_default();
    let base_url_changed = base_url != old_base_url;
    let has_key = settings
        .providers
        .get(&provider_id)
        .and_then(|d| d.api_key.as_ref())
        .is_some();

    // SECURITY: clear the old key before writing a new URL or removing it, so a
    // failed replacement never leaves the old secret pointed at a new server.
    if has_key && (matches!(key, KeyChange::Remove) || base_url_changed) {
        settings = rt.clear_provider_api_key(&provider_id).map_err(err_string)?;
    }

    let id_for_update = provider_id.clone();
    let base_url_for_update = base_url.clone();
    let model_for_update = model.clone();

    rt.update(settings.revision, move |s: &mut Settings| {
        s.general.default_provider = Some(id_for_update.clone());
        s.general.default_model = if model_for_update.is_empty() {
            None
        } else {
            Some(model_for_update.clone())
        };
        let def = s.providers.entry(id_for_update.clone()).or_default();
        def.base_url = if base_url_for_update.is_empty() {
            None
        } else {
            Some(base_url_for_update.clone())
        };
        Ok(())
    })
    .map_err(err_string)?;

    if let KeyChange::Replace(secret) = key {
        rt.set_provider_api_key(&provider_id, &secret).map_err(err_string)?;
    }

    load(rt)
}

fn provider_id(settings: &Settings) -> String {
    settings
        .general
        .default_provider
        .clone()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "desktop".to_owned())
}

fn normalize_base_url(url: &str) -> String {
    url.trim().trim_end_matches('/').to_owned()
}

fn short_reason(reason: &str) -> String {
    let r = reason.trim();
    let mut chars = r.chars();
    let truncated: String = chars.by_ref().take(77).collect();
    if chars.next().is_some() {
        format!("{truncated}...")
    } else {
        r.to_owned()
    }
}

fn err_string<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use mc_runtime::{CredentialStore, Paths, RuntimeSettings};
    use mc_settings::MemoryCredentialBackend;
    use std::sync::Arc;
    use tempfile::TempDir;

    fn runtime(dir: &TempDir) -> RuntimeSettings {
        let creds = CredentialStore::new(Arc::new(MemoryCredentialBackend::default()));
        RuntimeSettings::new(
            Paths::app_dirs(dir.path().join("data"), dir.path().join("config")),
            creds,
        )
    }

    #[test]
    fn round_trip() {
        let dir = TempDir::new().unwrap();
        let rt = runtime(&dir);

        let conn = save(
            &rt,
            "https://api.example.com",
            "gpt-4",
            KeyChange::Replace(SecretString::new("sk-secret")),
        )
        .unwrap();
        assert_eq!(conn.base_url, "https://api.example.com");
        assert_eq!(conn.model, "gpt-4");
        assert_eq!(conn.key, KeyState::Saved);

        let loaded = load(&rt).unwrap();
        assert_eq!(loaded, conn);
    }

    #[test]
    fn config_file_does_not_contain_key() {
        let dir = TempDir::new().unwrap();
        let rt = runtime(&dir);
        save(
            &rt,
            "https://api.example.com",
            "m",
            KeyChange::Replace(SecretString::new("super-secret-key")),
        )
        .unwrap();

        let config = std::fs::read_to_string(rt.paths().config_file()).unwrap();
        assert!(!config.contains("super-secret-key"));
    }

    #[test]
    fn changing_url_with_keep_drops_key() {
        let dir = TempDir::new().unwrap();
        let rt = runtime(&dir);
        save(
            &rt,
            "https://old.example.com",
            "m",
            KeyChange::Replace(SecretString::new("sk-secret")),
        )
        .unwrap();

        let conn = save(&rt, "https://new.example.com", "m", KeyChange::Keep).unwrap();
        assert_eq!(conn.key, KeyState::None);

        let loaded = load(&rt).unwrap();
        assert_eq!(loaded.key, KeyState::None);
    }

    #[test]
    fn same_url_with_trailing_slash_keeps_key() {
        let dir = TempDir::new().unwrap();
        let rt = runtime(&dir);
        save(
            &rt,
            "https://api.example.com",
            "m",
            KeyChange::Replace(SecretString::new("sk-secret")),
        )
        .unwrap();

        let conn = save(&rt, "https://api.example.com/", "m", KeyChange::Keep).unwrap();
        assert_eq!(conn.key, KeyState::Saved);
    }

    #[test]
    fn remove_drops_key() {
        let dir = TempDir::new().unwrap();
        let rt = runtime(&dir);
        save(
            &rt,
            "https://api.example.com",
            "m",
            KeyChange::Replace(SecretString::new("sk-secret")),
        )
        .unwrap();

        let conn = save(&rt, "https://api.example.com", "m", KeyChange::Remove).unwrap();
        assert_eq!(conn.key, KeyState::None);
    }

    #[test]
    fn unrelated_settings_survive() {
        let dir = TempDir::new().unwrap();
        let rt = runtime(&dir);
        // Set locale via update
        let settings = rt.load().unwrap();
        rt.update(settings.revision, |s: &mut Settings| {
            s.general.locale = Some("fr-FR".to_owned());
            Ok(())
        })
        .unwrap();

        save(
            &rt,
            "https://api.example.com",
            "m",
            KeyChange::Replace(SecretString::new("sk")),
        )
        .unwrap();

        let settings = rt.load().unwrap();
        assert_eq!(settings.general.locale.as_deref(), Some("fr-FR"));
    }

    #[test]
    fn empty_model_and_base_url_load_as_empty() {
        let dir = TempDir::new().unwrap();
        let rt = runtime(&dir);
        save(&rt, "", "", KeyChange::Keep).unwrap();
        let conn = load(&rt).unwrap();
        assert_eq!(conn.base_url, "");
        assert_eq!(conn.model, "");
    }

    #[test]
    fn a_damaged_settings_file_is_an_error_and_is_never_overwritten_by_a_read() {
        let dir = TempDir::new().unwrap();
        let rt = runtime(&dir);
        save(
            &rt,
            "https://api.example.com",
            "m",
            KeyChange::Replace(SecretString::new("sk")),
        )
        .unwrap();
        let file = rt.paths().config_file();
        std::fs::write(&file, "this is [not toml").unwrap();

        assert!(load(&rt).is_err());
        assert!(load(&rt).is_err(), "a second read fails the same way");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "this is [not toml");
    }

    #[test]
    fn load_missing_file_gives_default() {
        let dir = TempDir::new().unwrap();
        let rt = runtime(&dir);
        let conn = load(&rt).unwrap();
        assert_eq!(conn, Connection::default());
    }

    #[test]
    fn changing_url_with_replace_stores_new_key() {
        let dir = TempDir::new().unwrap();
        let rt = runtime(&dir);
        save(
            &rt,
            "https://old.example.com",
            "m",
            KeyChange::Replace(SecretString::new("sk-old")),
        )
        .unwrap();

        let conn = save(
            &rt,
            "https://new.example.com",
            "m",
            KeyChange::Replace(SecretString::new("sk-new")),
        )
        .unwrap();
        assert_eq!(conn.key, KeyState::Saved);
    }

    #[test]
    fn remove_deletes_secret_from_store() {
        let dir = TempDir::new().unwrap();
        let rt = runtime(&dir);
        save(
            &rt,
            "https://api.example.com",
            "m",
            KeyChange::Replace(SecretString::new("sk-secret")),
        )
        .unwrap();

        save(&rt, "https://api.example.com", "m", KeyChange::Remove).unwrap();
        let reference = RuntimeSettings::provider_credential_ref("desktop");
        assert!(rt.resolve_credential(&reference).unwrap().is_none());
    }
}
