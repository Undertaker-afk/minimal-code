//! Validated atomic settings persistence with stale-writer detection (PLAN.md §23.3).
//!
//! Every write goes through a same-directory temp file, `fsync`, and rename, so a reader
//! always sees either the complete old document or the complete new one — never partial
//! TOML. A per-path process lock makes the compare-and-swap on `revision` deterministic
//! for all threads in the application. Writers that pass an outdated revision get
//! [`SettingsError::RevisionConflict`] and leave the file untouched.

use std::collections::HashMap;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use serde::Deserialize;
use tempfile::NamedTempFile;

use crate::error::{Result, SettingsError};
use crate::paths::normalise_key;
use crate::settings::Settings;

/// Delays used when Windows briefly holds the destination file open during rename.
const SHARING_RETRY_DELAYS_MS: &[u64] = &[5, 10, 20, 40, 80, 120, 180, 250, 350, 450];

static PATH_LOCKS: OnceLock<Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>> = OnceLock::new();

/// A validated settings document at a known path.
#[derive(Clone, Debug)]
pub struct SettingsStore {
    path: PathBuf,
}

impl SettingsStore {
    /// Create a store for `config.toml` at `path`; the file need not exist yet.
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// Path of the managed document.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Load and validate the document. A missing file is an empty, revision-0 document.
    pub fn load(&self) -> Result<Settings> {
        let lock = self.path_lock();
        let _guard = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        self.load_unlocked()
    }

    /// Atomically save `settings`, bumping the revision, if `expected_revision` is current.
    ///
    /// Returns the document actually written, with its new revision.
    pub fn save(&self, settings: &Settings, expected_revision: u64) -> Result<Settings> {
        let lock = self.path_lock();
        let _guard = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let current = self.read_revision_unlocked()?;
        if current != expected_revision {
            return Err(SettingsError::RevisionConflict {
                expected: expected_revision,
                actual: current,
            });
        }
        settings.validate()?;
        let mut next = settings.clone();
        next.revision = current.saturating_add(1);
        let bytes = next.to_toml()?;
        atomic_replace(&self.path, bytes.as_bytes())?;
        Ok(next)
    }

    /// Load, mutate and save under one lock — the natural read-modify-write operation.
    pub fn update<F>(&self, expected_revision: u64, mutate: F) -> Result<Settings>
    where
        F: FnOnce(&mut Settings) -> Result<()>,
    {
        let lock = self.path_lock();
        let _guard = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut settings = self.load_unlocked()?;
        if settings.revision != expected_revision {
            return Err(SettingsError::RevisionConflict {
                expected: expected_revision,
                actual: settings.revision,
            });
        }
        mutate(&mut settings)?;
        settings.validate()?;
        settings.revision = expected_revision.saturating_add(1);
        let bytes = settings.to_toml()?;
        atomic_replace(&self.path, bytes.as_bytes())?;
        Ok(settings)
    }

    fn load_unlocked(&self) -> Result<Settings> {
        let bytes = match fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Settings::default()),
            Err(source) => {
                return Err(SettingsError::Io {
                    path: self.path.clone(),
                    source,
                });
            }
        };
        let text = String::from_utf8(bytes)
            .map_err(|_| SettingsError::Validation(format!("{} is not UTF-8", self.path.display())))?;
        let settings: Settings = toml::from_str(&text).map_err(|source| SettingsError::Parse {
            path: self.path.clone(),
            source,
        })?;
        settings.validate()?;
        Ok(settings)
    }

    fn read_revision_unlocked(&self) -> Result<u64> {
        let bytes = match fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(0),
            Err(source) => {
                return Err(SettingsError::Io {
                    path: self.path.clone(),
                    source,
                });
            }
        };
        let text = String::from_utf8(bytes)
            .map_err(|_| SettingsError::Validation(format!("{} is not UTF-8", self.path.display())))?;
        let revision: RevisionOnly = toml::from_str(&text).map_err(|source| SettingsError::Parse {
            path: self.path.clone(),
            source,
        })?;
        Ok(revision.revision)
    }

    fn path_lock(&self) -> Arc<Mutex<()>> {
        let key = normalise_key(&self.path);
        let registry = PATH_LOCKS.get_or_init(|| Mutex::new(HashMap::new()));
        let mut registry = registry.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        registry.entry(key).or_insert_with(|| Arc::new(Mutex::new(()))).clone()
    }
}

/// Reads only the revision, tolerating all other fields.
#[derive(Deserialize, Default)]
#[serde(default)]
struct RevisionOnly {
    revision: u64,
}

/// Atomically replace `target` with `bytes`: readers see the whole old file or the whole new one.
///
/// Uses the same temp-file, `fsync` and rename sequence as [`SettingsStore`]; other crates that persist their own
/// files (the credential vault) reuse it instead of re-implementing it.
pub fn atomic_write(target: &Path, bytes: &[u8]) -> Result<()> {
    atomic_replace(target, bytes)
}

/// Same-dir temp file → write → fsync → preserve permissions → rename.
fn atomic_replace(target: &Path, bytes: &[u8]) -> Result<()> {
    let parent = target
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent).map_err(|source| SettingsError::Io {
        path: parent.to_path_buf(),
        source,
    })?;

    let mut temp = NamedTempFile::new_in(parent).map_err(|source| SettingsError::Io {
        path: parent.to_path_buf(),
        source,
    })?;
    let temp_path = temp.path().to_path_buf();
    {
        let file = temp.as_file_mut();
        file.write_all(bytes).map_err(|source| SettingsError::Io {
            path: temp_path.clone(),
            source,
        })?;
        file.flush().map_err(|source| SettingsError::Io {
            path: temp_path.clone(),
            source,
        })?;
        file.sync_all().map_err(|source| SettingsError::Io {
            path: temp_path.clone(),
            source,
        })?;
        if let Ok(meta) = fs::metadata(target) {
            file.set_permissions(meta.permissions())
                .map_err(|source| SettingsError::Io {
                    path: temp.path().to_path_buf(),
                    source,
                })?;
        }
    }

    let mut delays = SHARING_RETRY_DELAYS_MS.iter();
    loop {
        match temp.persist(target) {
            Ok(_) => {
                sync_parent(parent);
                return Ok(());
            }
            Err(error) => {
                if is_sharing_violation(&error.error)
                    && let Some(&delay_ms) = delays.next()
                {
                    std::thread::sleep(Duration::from_millis(delay_ms));
                    temp = error.file;
                    continue;
                }
                return Err(SettingsError::Io {
                    path: target.to_path_buf(),
                    source: error.error,
                });
            }
        }
    }
}

fn is_sharing_violation(error: &io::Error) -> bool {
    #[cfg(windows)]
    {
        matches!(error.raw_os_error(), Some(5 | 32 | 33))
    }
    #[cfg(not(windows))]
    {
        let _ = error;
        false
    }
}

fn sync_parent(parent: &Path) {
    #[cfg(unix)]
    {
        if let Ok(directory) = fs::File::open(parent) {
            let _ = directory.sync_all();
        }
    }
    #[cfg(not(unix))]
    {
        let _ = parent;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::ProviderKind;

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(tag: &str) -> Self {
            let path = std::env::temp_dir().join(format!("mc-settings-{tag}-{}-{}", std::process::id(), next_id()));
            fs::create_dir_all(&path).unwrap();
            Self { path }
        }
    }

    static COUNTER: Mutex<u64> = Mutex::new(0);

    fn next_id() -> u64 {
        let mut counter = COUNTER.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        *counter += 1;
        *counter
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn store(tag: &str) -> (TempDir, SettingsStore) {
        let dir = TempDir::new(tag);
        let path = dir.path.join("config.toml");
        (dir, SettingsStore::new(path))
    }

    fn sample() -> Settings {
        let mut settings = Settings::default();
        settings.general.default_model = Some("m".into());
        settings.general.default_provider = Some("p".into());
        settings.providers.insert(
            "p".into(),
            crate::settings::ProviderDefinition {
                kind: Some(ProviderKind::Custom),
                api_key: Some(crate::CredentialRef::env("K")),
                models: vec!["m".into()],
                trusted: true,
                ..Default::default()
            },
        );
        settings
    }

    #[test]
    fn missing_file_loads_as_empty_document() {
        let (_dir, store) = store("missing");
        assert_eq!(store.load().unwrap(), Settings::default());
    }

    #[test]
    fn save_then_load_bumps_revision_and_persists_typed_fields() {
        let (_dir, store) = store("save-load");
        let written = store.save(&sample(), 0).unwrap();
        assert_eq!(written.revision, 1);
        let loaded = store.load().unwrap();
        assert_eq!(loaded, written);
        assert_eq!(loaded.providers["p"].api_key, Some(crate::CredentialRef::env("K")));
        let raw = fs::read_to_string(store.path()).unwrap();
        assert!(toml::from_str::<toml::Value>(&raw).is_ok());
    }

    #[test]
    fn stale_writer_gets_conflict_and_leaves_file_untouched() {
        let (_dir, store) = store("stale");
        let first = store.save(&sample(), 0).unwrap();
        let mut newer = sample();
        newer.theme.name = Some("dark".into());
        let second = store.save(&newer, first.revision).unwrap();

        let stale = store.save(&sample(), first.revision);
        match stale {
            Err(SettingsError::RevisionConflict { expected, actual }) => {
                assert_eq!(expected, first.revision);
                assert_eq!(actual, second.revision);
            }
            other => panic!("expected a revision conflict, got {other:?}"),
        }
        assert_eq!(store.load().unwrap(), second);
    }

    #[test]
    fn update_uses_compare_and_swap() {
        let (_dir, store) = store("update");
        store.save(&sample(), 0).unwrap();
        let updated = store
            .update(1, |settings| {
                settings.keybindings.insert("ctrl+k".into(), "search".into());
                Ok(())
            })
            .unwrap();
        assert_eq!(updated.revision, 2);
        assert_eq!(updated.keybindings["ctrl+k"], "search");
        assert!(store.update(1, |_| Ok(())).is_err());
    }

    #[test]
    fn invalid_document_is_not_written() {
        let (_dir, store) = store("invalid");
        let mut invalid = sample();
        invalid.theme.accent = Some("not-a-colour".into());
        assert!(store.save(&invalid, 0).is_err());
        assert_eq!(store.load().unwrap(), Settings::default());
    }

    #[test]
    fn validation_failure_in_update_leaves_file_untouched() {
        let (_dir, store) = store("invalid-update");
        let original = store.save(&sample(), 0).unwrap();
        let result = store.update(1, |settings| {
            settings.general.default_provider = Some("missing".into());
            Ok(())
        });
        assert!(result.is_err());
        assert_eq!(store.load().unwrap(), original);
    }

    #[test]
    fn readers_never_observe_partial_toml() {
        let (_dir, store) = store("atomic");
        let initial = store.save(&sample(), 0).unwrap();
        let writer_store = store.clone();
        let writer = std::thread::spawn(move || {
            let mut expected = initial.revision;
            for i in 0..40 {
                let mut candidate = sample();
                candidate.keybindings.insert(format!("key-{i}"), format!("action-{i}"));
                let written = writer_store.save(&candidate, expected).unwrap();
                expected = written.revision;
            }
        });

        let mut observed = 0;
        while !writer.is_finished() {
            let raw = fs::read_to_string(store.path()).unwrap();
            let value: toml::Value =
                toml::from_str(&raw).unwrap_or_else(|error| panic!("reader saw partial TOML: {error}\n---\n{raw}"));
            assert!(value.get("revision").is_some());
            observed += 1;
        }
        writer.join().unwrap();
        assert!(observed > 0);
        assert_eq!(store.load().unwrap().revision, 41);
    }
}
