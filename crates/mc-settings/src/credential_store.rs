//! Credential resolve/save/delete with an OS secure store and an environment fallback
//! (PLAN.md §22.1.2 item 4).
//!
//! [`CredentialStore`] is the one object the backend and the desktop use for secrets. It wraps a
//! [`CredentialBackend`] (the OS keychain in production, [`MemoryCredentialBackend`] in tests):
//!
//! * `env` references read the process environment and are never writable.
//! * `store` references read the backend. When the backend has no entry, or no secure store exists on this
//!   machine, the fallback variable [`fallback_env_name`] is consulted before giving up.
//! * [`CredentialStore::save`] and [`CredentialStore::delete`] never fall back to a file: with no secure store they
//!   return [`CredentialError::StoreUnavailable`].
//!
//! Errors carry the reference (`store:service/account`), never a secret value.

use std::collections::HashMap;
use std::env;
use std::fmt;
use std::sync::{Arc, Mutex};

use crate::credential::CredentialRef;
use crate::secret::SecretString;

/// Typed failures of credential operations.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum CredentialError {
    /// The reference itself is malformed (empty name, empty service...).
    #[error("invalid credential reference: {0}")]
    InvalidReference(String),
    /// There is no secure credential store on this machine (headless Linux CI, no Secret Service daemon, or a
    /// build without the `os-keyring` feature). Set the fallback environment variable instead.
    #[error(
        "no secure credential store is available ({reason}); set the environment variable `{fallback_env}` instead"
    )]
    StoreUnavailable {
        /// Why the store is unavailable.
        reason: String,
        /// Environment variable that supplies the secret when no store exists.
        fallback_env: String,
    },
    /// The store exists but refused the operation (locked keychain, access denied, ...).
    #[error("credential store failure for `{reference}`: {reason}")]
    Backend {
        /// Reference that failed.
        reference: String,
        /// Backend message (never contains the secret).
        reason: String,
    },
    /// An `env` reference cannot be saved or deleted through the store.
    #[error("`{0}` is an environment reference and cannot be saved or deleted; set the variable instead")]
    NotStorable(String),
    /// The secret to save was empty.
    #[error("refusing to save an empty secret for `{0}`")]
    EmptySecret(String),
}

/// Where a resolved secret came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CredentialSource {
    /// The OS credential store.
    Store,
    /// An environment variable (an `env` reference or the store fallback).
    Env,
}

/// Raw access to a secure store keyed by `(service, account)`.
///
/// Implementations return `Ok(None)` for a missing entry, [`CredentialError::StoreUnavailable`] when no store
/// exists, and [`CredentialError::Backend`] for everything else.
pub trait CredentialBackend: Send + Sync {
    /// Read a secret.
    fn get(&self, service: &str, account: &str) -> Result<Option<SecretString>, CredentialError>;
    /// Create or replace a secret.
    fn set(&self, service: &str, account: &str, secret: &SecretString) -> Result<(), CredentialError>;
    /// Remove a secret; `Ok(false)` when there was none.
    fn delete(&self, service: &str, account: &str) -> Result<bool, CredentialError>;
}

/// Name of the environment variable that stands in for a store entry: `MC_API_KEY_<ACCOUNT>`, with every
/// non-alphanumeric character of the account replaced by `_` and the rest upper-cased.
pub fn fallback_env_name(account: &str) -> String {
    let suffix: String = account
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_uppercase()
            } else {
                '_'
            }
        })
        .collect();
    format!("MC_API_KEY_{suffix}")
}

type EnvLookup = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

/// Resolve, save and delete secrets. Cheap to clone.
#[derive(Clone)]
pub struct CredentialStore {
    backend: Arc<dyn CredentialBackend>,
    env: EnvLookup,
}

impl fmt::Debug for CredentialStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CredentialStore").finish_non_exhaustive()
    }
}

impl CredentialStore {
    /// Use a specific backend and the process environment.
    pub fn new(backend: Arc<dyn CredentialBackend>) -> Self {
        Self {
            backend,
            env: Arc::new(|name| env::var(name).ok()),
        }
    }

    /// Replace the environment lookup (tests supply a fixed map instead of mutating the process environment).
    #[must_use]
    pub fn with_env_lookup(mut self, lookup: impl Fn(&str) -> Option<String> + Send + Sync + 'static) -> Self {
        self.env = Arc::new(lookup);
        self
    }

    /// The platform store: the OS keychain when built with `os-keyring`, otherwise a store that is always
    /// unavailable (so environment variables are the only source).
    pub fn platform() -> Self {
        Self::new(Arc::new(OsCredentialBackend::new()))
    }

    /// An empty in-memory store, for tests and previews.
    pub fn in_memory() -> Self {
        Self::new(Arc::new(MemoryCredentialBackend::default()))
    }

    /// A store that reports "no secure store", like headless Linux.
    pub fn unavailable(reason: impl Into<String>) -> Self {
        Self::new(Arc::new(UnavailableCredentialBackend { reason: reason.into() }))
    }

    /// Look the secret up. `Ok(None)` means it is not configured anywhere.
    pub fn resolve(&self, reference: &CredentialRef) -> Result<Option<SecretString>, CredentialError> {
        Ok(self.resolve_with_source(reference)?.map(|(secret, _)| secret))
    }

    /// Like [`resolve`](Self::resolve), also reporting where the secret came from.
    pub fn resolve_with_source(
        &self,
        reference: &CredentialRef,
    ) -> Result<Option<(SecretString, CredentialSource)>, CredentialError> {
        validate(reference)?;
        match reference {
            CredentialRef::Env(name) => Ok(self.read_env(name).map(|s| (s, CredentialSource::Env))),
            CredentialRef::Store { service, account } => {
                let fallback = fallback_env_name(account);
                match self.backend.get(service, account) {
                    Ok(Some(secret)) if !secret.is_blank() => Ok(Some((secret, CredentialSource::Store))),
                    Ok(_) => Ok(self.read_env(&fallback).map(|s| (s, CredentialSource::Env))),
                    Err(CredentialError::StoreUnavailable { reason, .. }) => match self.read_env(&fallback) {
                        Some(secret) => Ok(Some((secret, CredentialSource::Env))),
                        None => Err(CredentialError::StoreUnavailable {
                            reason,
                            fallback_env: fallback,
                        }),
                    },
                    Err(other) => Err(other),
                }
            }
        }
    }

    /// Save a secret to the secure store. Only `store` references are writable.
    pub fn save(&self, reference: &CredentialRef, secret: &SecretString) -> Result<(), CredentialError> {
        validate(reference)?;
        let CredentialRef::Store { service, account } = reference else {
            return Err(CredentialError::NotStorable(reference.to_string()));
        };
        if secret.is_blank() {
            return Err(CredentialError::EmptySecret(reference.to_string()));
        }
        self.backend
            .set(service, account, secret)
            .map_err(|e| with_fallback(e, account))
    }

    /// Delete a secret from the secure store; `Ok(false)` when there was none.
    pub fn delete(&self, reference: &CredentialRef) -> Result<bool, CredentialError> {
        validate(reference)?;
        let CredentialRef::Store { service, account } = reference else {
            return Err(CredentialError::NotStorable(reference.to_string()));
        };
        self.backend
            .delete(service, account)
            .map_err(|e| with_fallback(e, account))
    }

    fn read_env(&self, name: &str) -> Option<SecretString> {
        (self.env)(name).map(SecretString::new).filter(|s| !s.is_blank())
    }
}

fn validate(reference: &CredentialRef) -> Result<(), CredentialError> {
    reference
        .validate()
        .map_err(|e| CredentialError::InvalidReference(e.to_string()))
}

fn with_fallback(error: CredentialError, account: &str) -> CredentialError {
    match error {
        CredentialError::StoreUnavailable { reason, .. } => CredentialError::StoreUnavailable {
            reason,
            fallback_env: fallback_env_name(account),
        },
        other => other,
    }
}

/// In-memory backend for tests and previews. Never persists.
#[derive(Default)]
pub struct MemoryCredentialBackend {
    entries: Mutex<HashMap<(String, String), SecretString>>,
}

impl MemoryCredentialBackend {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<(String, String), SecretString>> {
        self.entries.lock().unwrap_or_else(|p| p.into_inner())
    }
}

impl CredentialBackend for MemoryCredentialBackend {
    fn get(&self, service: &str, account: &str) -> Result<Option<SecretString>, CredentialError> {
        Ok(self.lock().get(&(service.to_owned(), account.to_owned())).cloned())
    }

    fn set(&self, service: &str, account: &str, secret: &SecretString) -> Result<(), CredentialError> {
        self.lock()
            .insert((service.to_owned(), account.to_owned()), secret.clone());
        Ok(())
    }

    fn delete(&self, service: &str, account: &str) -> Result<bool, CredentialError> {
        Ok(self.lock().remove(&(service.to_owned(), account.to_owned())).is_some())
    }
}

/// A backend that always reports that no secure store exists.
struct UnavailableCredentialBackend {
    reason: String,
}

impl UnavailableCredentialBackend {
    fn error(&self) -> CredentialError {
        CredentialError::StoreUnavailable {
            reason: self.reason.clone(),
            fallback_env: String::new(),
        }
    }
}

impl CredentialBackend for UnavailableCredentialBackend {
    fn get(&self, _: &str, _: &str) -> Result<Option<SecretString>, CredentialError> {
        Err(self.error())
    }
    fn set(&self, _: &str, _: &str, _: &SecretString) -> Result<(), CredentialError> {
        Err(self.error())
    }
    fn delete(&self, _: &str, _: &str) -> Result<bool, CredentialError> {
        Err(self.error())
    }
}

/// The OS credential store: Windows Credential Manager, macOS Keychain, Linux Secret Service.
///
/// Compiled with the `os-keyring` feature on those platforms; otherwise every call reports
/// [`CredentialError::StoreUnavailable`].
#[derive(Clone, Copy, Debug, Default)]
pub struct OsCredentialBackend;

impl OsCredentialBackend {
    /// Create the backend (no I/O happens until first use).
    pub fn new() -> Self {
        Self
    }
}

#[cfg(all(feature = "os-keyring", any(windows, target_os = "macos", target_os = "linux")))]
mod os {
    use super::*;

    fn entry(service: &str, account: &str) -> Result<keyring::Entry, CredentialError> {
        keyring::Entry::new(service, account).map_err(|e| map_error(service, account, e))
    }

    fn map_error(service: &str, account: &str, error: keyring::Error) -> CredentialError {
        match error {
            keyring::Error::NoStorageAccess(e) => CredentialError::StoreUnavailable {
                reason: e.to_string(),
                fallback_env: fallback_env_name(account),
            },
            keyring::Error::PlatformFailure(e) if cfg!(target_os = "linux") => CredentialError::StoreUnavailable {
                reason: e.to_string(),
                fallback_env: fallback_env_name(account),
            },
            other => CredentialError::Backend {
                reference: format!("store:{service}/{account}"),
                reason: other.to_string(),
            },
        }
    }

    impl CredentialBackend for OsCredentialBackend {
        fn get(&self, service: &str, account: &str) -> Result<Option<SecretString>, CredentialError> {
            match entry(service, account)?.get_password() {
                Ok(value) => Ok(Some(SecretString::new(value))),
                Err(keyring::Error::NoEntry) => Ok(None),
                Err(e) => Err(map_error(service, account, e)),
            }
        }

        fn set(&self, service: &str, account: &str, secret: &SecretString) -> Result<(), CredentialError> {
            entry(service, account)?
                .set_password(secret.expose())
                .map_err(|e| map_error(service, account, e))
        }

        fn delete(&self, service: &str, account: &str) -> Result<bool, CredentialError> {
            match entry(service, account)?.delete_credential() {
                Ok(()) => Ok(true),
                Err(keyring::Error::NoEntry) => Ok(false),
                Err(e) => Err(map_error(service, account, e)),
            }
        }
    }
}

#[cfg(not(all(feature = "os-keyring", any(windows, target_os = "macos", target_os = "linux"))))]
mod os {
    use super::*;

    fn unavailable() -> CredentialError {
        CredentialError::StoreUnavailable {
            reason: "this build has no OS credential store support".into(),
            fallback_env: String::new(),
        }
    }

    impl CredentialBackend for OsCredentialBackend {
        fn get(&self, _: &str, _: &str) -> Result<Option<SecretString>, CredentialError> {
            Err(unavailable())
        }
        fn set(&self, _: &str, _: &str, _: &SecretString) -> Result<(), CredentialError> {
            Err(unavailable())
        }
        fn delete(&self, _: &str, _: &str) -> Result<bool, CredentialError> {
            Err(unavailable())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store_ref(account: &str) -> CredentialRef {
        CredentialRef::store("minimal-code-test", account)
    }

    fn env_of(pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<String> + Send + Sync {
        move |name| pairs.iter().find(|(k, _)| *k == name).map(|(_, v)| (*v).to_owned())
    }

    #[test]
    fn fallback_name_is_sanitised() {
        assert_eq!(fallback_env_name("tnt-flo"), "MC_API_KEY_TNT_FLO");
        assert_eq!(fallback_env_name("open.ai"), "MC_API_KEY_OPEN_AI");
    }

    #[test]
    fn round_trip_save_resolve_delete() {
        let store = CredentialStore::in_memory().with_env_lookup(|_| None);
        let reference = store_ref("rt-provider");
        assert_eq!(store.resolve(&reference).unwrap(), None);
        store.save(&reference, &"sk-one".into()).unwrap();
        let (secret, source) = store.resolve_with_source(&reference).unwrap().unwrap();
        assert_eq!(secret.expose(), "sk-one");
        assert_eq!(source, CredentialSource::Store);
        store.save(&reference, &"sk-two".into()).unwrap();
        assert_eq!(store.resolve(&reference).unwrap().unwrap().expose(), "sk-two");
        assert!(store.delete(&reference).unwrap());
        assert!(!store.delete(&reference).unwrap());
        assert_eq!(store.resolve(&reference).unwrap(), None);
    }

    #[test]
    fn env_references_resolve_from_environment_and_are_not_writable() {
        let store = CredentialStore::in_memory().with_env_lookup(env_of(&[("MY_KEY", "sk-env")]));
        let (secret, source) = store
            .resolve_with_source(&CredentialRef::env("MY_KEY"))
            .unwrap()
            .unwrap();
        assert_eq!(secret.expose(), "sk-env");
        assert_eq!(source, CredentialSource::Env);
        assert_eq!(store.resolve(&CredentialRef::env("UNSET")).unwrap(), None);
        assert!(matches!(
            store.save(&CredentialRef::env("X"), &"s".into()).unwrap_err(),
            CredentialError::NotStorable(_)
        ));
        assert!(matches!(
            store.delete(&CredentialRef::env("X")).unwrap_err(),
            CredentialError::NotStorable(_)
        ));
    }

    #[test]
    fn missing_store_is_a_typed_error_naming_the_fallback_variable() {
        let store = CredentialStore::unavailable("no secret service").with_env_lookup(|_| None);
        let reference = store_ref("headless-missing");
        match store.resolve(&reference).unwrap_err() {
            CredentialError::StoreUnavailable { reason, fallback_env } => {
                assert_eq!(reason, "no secret service");
                assert_eq!(fallback_env, "MC_API_KEY_HEADLESS_MISSING");
            }
            other => panic!("unexpected {other:?}"),
        }
        match store.save(&reference, &"s".into()).unwrap_err() {
            CredentialError::StoreUnavailable { fallback_env, .. } => {
                assert_eq!(fallback_env, "MC_API_KEY_HEADLESS_MISSING");
            }
            other => panic!("unexpected {other:?}"),
        }
        assert!(matches!(
            store.delete(&reference).unwrap_err(),
            CredentialError::StoreUnavailable { .. }
        ));
    }

    #[test]
    fn env_fallback_supplies_a_secret_when_the_store_is_missing_or_empty() {
        let lookup = env_of(&[("MC_API_KEY_FALLBACK_ACCT", "sk-fallback")]);
        let unavailable = CredentialStore::unavailable("none").with_env_lookup(lookup);
        let (secret, source) = unavailable
            .resolve_with_source(&store_ref("fallback-acct"))
            .unwrap()
            .unwrap();
        assert_eq!(secret.expose(), "sk-fallback");
        assert_eq!(source, CredentialSource::Env);

        let empty = CredentialStore::in_memory().with_env_lookup(env_of(&[("MC_API_KEY_FALLBACK_ACCT", "sk-fb")]));
        assert_eq!(
            empty.resolve(&store_ref("fallback-acct")).unwrap().unwrap().expose(),
            "sk-fb"
        );
        // A stored value wins over the fallback.
        empty.save(&store_ref("fallback-acct"), &"sk-stored".into()).unwrap();
        assert_eq!(
            empty.resolve(&store_ref("fallback-acct")).unwrap().unwrap().expose(),
            "sk-stored"
        );
    }

    #[test]
    fn empty_secret_and_invalid_reference_are_rejected() {
        let store = CredentialStore::in_memory();
        assert!(matches!(
            store.save(&store_ref("a"), &"  ".into()).unwrap_err(),
            CredentialError::EmptySecret(_)
        ));
        assert!(matches!(
            store.resolve(&CredentialRef::store("", "a")).unwrap_err(),
            CredentialError::InvalidReference(_)
        ));
    }

    #[test]
    fn errors_and_store_debug_never_contain_secret_values() {
        let store = CredentialStore::in_memory();
        store.save(&store_ref("redact"), &"sk-very-secret".into()).unwrap();
        assert!(!format!("{store:?}").contains("sk-very-secret"));
        let err = store
            .save(&CredentialRef::env("X"), &"sk-very-secret".into())
            .unwrap_err();
        assert!(!err.to_string().contains("sk-very-secret"));
        assert!(!format!("{err:?}").contains("sk-very-secret"));
    }

    /// Talks to the real OS keychain; run with
    /// `cargo test -p mc-settings --features os-keyring -- --ignored`.
    #[test]
    #[ignore = "uses the real OS credential store"]
    fn real_os_store_round_trip() {
        let store = CredentialStore::platform();
        let reference = CredentialRef::store("minimal-code-test", format!("ci-{}", std::process::id()));
        match store.save(&reference, &"sk-test-value".into()) {
            Err(CredentialError::StoreUnavailable { .. }) => return, // headless machine: nothing to verify
            other => other.unwrap(),
        }
        assert_eq!(store.resolve(&reference).unwrap().unwrap().expose(), "sk-test-value");
        assert!(store.delete(&reference).unwrap());
        assert_eq!(store.resolve(&reference).unwrap(), None);
    }
}
