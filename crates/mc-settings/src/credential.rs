//! Credential references (PLAN.md §23.3).
//!
//! TOML never contains a secret: a provider's key is either an environment variable name
//! or an OS credential-store coordinate. The custom `Deserialize` implementation rejects
//! a bare string, so a pasted `api_key = "sk-..."` fails to parse instead of being stored.

use std::env;
use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::error::{Result, SettingsError};

/// A reference to a secret, never the secret itself.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum CredentialRef {
    /// Read the secret from an environment variable.
    Env(String),
    /// Read the secret from the OS credential store at `(service, account)`.
    Store {
        /// Credential-store service, e.g. `minimal-code`.
        service: String,
        /// Account within the service, e.g. a provider id.
        account: String,
    },
}

impl CredentialRef {
    /// Construct an environment reference.
    pub fn env(name: impl Into<String>) -> Self {
        Self::Env(name.into())
    }

    /// Construct an OS credential-store reference.
    pub fn store(service: impl Into<String>, account: impl Into<String>) -> Self {
        Self::Store {
            service: service.into(),
            account: account.into(),
        }
    }

    /// Reject malformed references without ever looking up a secret.
    pub fn validate(&self) -> Result<()> {
        match self {
            Self::Env(name)
                if name.is_empty() || name.contains('=') || name.contains('\0') || name.trim() != name.as_str() =>
            {
                Err(SettingsError::Validation(format!(
                    "invalid environment variable name `{name}`"
                )))
            }
            Self::Store { service, account } if service.trim().is_empty() || account.trim().is_empty() => Err(
                SettingsError::Validation("credential store service and account must be non-empty".into()),
            ),
            _ => Ok(()),
        }
    }

    /// Resolve through a caller-supplied store (env, OS keychain, test double, ...).
    pub fn resolve_with<R: CredentialResolver + ?Sized>(&self, resolver: &R) -> Result<Option<String>> {
        self.validate()?;
        resolver.resolve(self).map_err(|reason| SettingsError::Credential {
            reference: self.to_string(),
            reason,
        })
    }

    /// Resolve using the process environment; store references are left to the host.
    pub fn resolve_env(&self) -> Result<Option<String>> {
        self.resolve_with(&EnvCredentialResolver)
    }
}

impl fmt::Display for CredentialRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Env(name) => write!(f, "env:{name}"),
            Self::Store { service, account } => write!(f, "store:{service}/{account}"),
        }
    }
}

impl Serialize for CredentialRef {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        Repr::from(self).serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for CredentialRef {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        Repr::deserialize(deserializer).map(Into::into)
    }
}

/// Externally tagged representation: `{ env = "NAME" }` or
/// `{ store = { service = "...", account = "..." } }`. A bare string cannot match it.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Repr {
    Env(String),
    Store(StoreRepr),
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoreRepr {
    service: String,
    account: String,
}

impl From<&CredentialRef> for Repr {
    fn from(value: &CredentialRef) -> Self {
        match value {
            CredentialRef::Env(name) => Self::Env(name.clone()),
            CredentialRef::Store { service, account } => Self::Store(StoreRepr {
                service: service.clone(),
                account: account.clone(),
            }),
        }
    }
}

impl From<Repr> for CredentialRef {
    fn from(value: Repr) -> Self {
        match value {
            Repr::Env(env) => Self::Env(env),
            Repr::Store(store) => Self::Store {
                service: store.service,
                account: store.account,
            },
        }
    }
}

/// Pluggable secret lookup. The host application supplies the OS-keychain implementation.
pub trait CredentialResolver {
    /// Look up `reference`; `Ok(None)` means the secret is not currently available.
    fn resolve(&self, reference: &CredentialRef) -> std::result::Result<Option<String>, String>;
}

/// Resolves `env` references from the process environment; `store` references need a host.
#[derive(Clone, Copy, Debug, Default)]
pub struct EnvCredentialResolver;

impl CredentialResolver for EnvCredentialResolver {
    fn resolve(&self, reference: &CredentialRef) -> std::result::Result<Option<String>, String> {
        match reference {
            CredentialRef::Env(name) => Ok(env::var(name).ok()),
            CredentialRef::Store { .. } => Ok(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Serialize, Deserialize)]
    struct Holder {
        #[allow(dead_code)]
        api_key: Option<CredentialRef>,
    }

    #[test]
    fn env_reference_round_trips() {
        let reference = CredentialRef::env("OPENAI_API_KEY");
        let text = toml::to_string_pretty(&Holder {
            api_key: Some(reference.clone()),
        })
        .unwrap();
        assert!(text.contains("{ env = \"OPENAI_API_KEY\" }") || text.contains("env = \"OPENAI_API_KEY\""));
        let parsed: Holder = toml::from_str(&text).unwrap();
        assert_eq!(parsed.api_key, Some(reference));
    }

    #[test]
    fn store_reference_round_trips() {
        let reference = CredentialRef::store("minimal-code", "openai");
        let text = toml::to_string_pretty(&Holder {
            api_key: Some(reference.clone()),
        })
        .unwrap();
        let parsed: Holder = toml::from_str(&text).unwrap();
        assert_eq!(parsed.api_key, Some(reference));
    }

    #[test]
    fn raw_secret_string_is_rejected() {
        let result: std::result::Result<Holder, _> = toml::from_str("api_key = \"sk-live-secret\"");
        assert!(
            result.is_err(),
            "a literal secret must never deserialize into CredentialRef"
        );
    }

    #[test]
    fn unknown_reference_shape_is_rejected() {
        let result: std::result::Result<Holder, _> = toml::from_str("api_key = { value = \"secret\" }");
        assert!(result.is_err());
    }

    #[test]
    fn validation_rejects_bad_names() {
        assert!(CredentialRef::env("").validate().is_err());
        assert!(CredentialRef::env("BAD=NAME").validate().is_err());
        assert!(CredentialRef::store("", "acct").validate().is_err());
        assert!(CredentialRef::env("GOOD").validate().is_ok());
    }

    struct FakeResolver;
    impl CredentialResolver for FakeResolver {
        fn resolve(&self, reference: &CredentialRef) -> std::result::Result<Option<String>, String> {
            match reference {
                CredentialRef::Env(name) => Ok(Some(format!("value-of-{name}"))),
                CredentialRef::Store { account, .. } => Ok(Some(format!("keychain-{account}"))),
            }
        }
    }

    #[test]
    fn resolution_is_pluggable_without_embedding_secrets() {
        let key = CredentialRef::env("TOKEN");
        assert_eq!(
            key.resolve_with(&FakeResolver).unwrap().as_deref(),
            Some("value-of-TOKEN")
        );
        let key = CredentialRef::store("minimal-code", "anthropic");
        assert_eq!(
            key.resolve_with(&FakeResolver).unwrap().as_deref(),
            Some("keychain-anthropic")
        );
        assert_eq!(key.to_string(), "store:minimal-code/anthropic");
    }
}
