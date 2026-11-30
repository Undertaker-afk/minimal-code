//! [`CredentialBackend`] over an unlocked vault, so a [`mc_settings::CredentialStore`] can use the vault in place
//! of (or as a fallback for) the OS keychain.

use std::sync::{Arc, Mutex, MutexGuard};

use mc_settings::{CredentialBackend, CredentialError, SecretString};

use crate::vault::Vault;

/// A shared, unlocked vault used as a credential backend. Entries are keyed by the store reference's
/// `account` (normally the provider id); the `service` part is ignored. `set` and `delete` save immediately.
#[derive(Clone, Debug)]
pub struct VaultCredentialBackend {
    vault: Arc<Mutex<Vault>>,
}

impl VaultCredentialBackend {
    /// Wrap an unlocked vault.
    pub fn new(vault: Vault) -> Self {
        Self::shared(Arc::new(Mutex::new(vault)))
    }

    /// Use a vault handle shared with other code.
    pub fn shared(vault: Arc<Mutex<Vault>>) -> Self {
        Self { vault }
    }

    /// The shared handle.
    pub fn vault(&self) -> &Arc<Mutex<Vault>> {
        &self.vault
    }

    fn lock(&self) -> MutexGuard<'_, Vault> {
        self.vault.lock().unwrap_or_else(|p| p.into_inner())
    }
}

fn backend_error(account: &str, error: impl ToString) -> CredentialError {
    CredentialError::Backend {
        reference: format!("vault:{account}"),
        reason: error.to_string(),
    }
}

impl CredentialBackend for VaultCredentialBackend {
    fn get(&self, _service: &str, account: &str) -> Result<Option<SecretString>, CredentialError> {
        self.lock().get(account).map_err(|e| backend_error(account, e))
    }

    fn set(&self, _service: &str, account: &str, secret: &SecretString) -> Result<(), CredentialError> {
        self.lock()
            .update_entry(account, Some(secret))
            .map(|_| ())
            .map_err(|e| backend_error(account, e))
    }

    fn delete(&self, _service: &str, account: &str) -> Result<bool, CredentialError> {
        self.lock()
            .update_entry(account, None)
            .map_err(|e| backend_error(account, e))
    }
}
