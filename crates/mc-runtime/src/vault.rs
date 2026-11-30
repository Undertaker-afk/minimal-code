//! Opt-in provider keys from the encrypted vault (`docs/vault.md`).
//!
//! Provider resolution consults a vault after explicit settings/config keys and before environment variables,
//! but only when one is available:
//!
//! * a host unlocked one and called [`install_vault`] (the desktop after a passphrase prompt), or
//! * `MC_VAULT_PASSPHRASE` is set and a vault file exists at [`vault_path`]; it is unlocked once per process.
//!
//! With neither, nothing changes. Secrets never reach error text.

use std::env;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

use mc_settings::{Paths, SecretString};
use mc_vault::{Vault, VaultOptions};

/// Environment variable holding the vault passphrase for non-interactive use.
pub const PASSPHRASE_ENV: &str = "MC_VAULT_PASSPHRASE";
/// Environment variable that overrides the vault location.
pub const PATH_ENV: &str = "MC_VAULT_PATH";

type Shared = Arc<Mutex<Vault>>;

static INSTALLED: Mutex<Option<Shared>> = Mutex::new(None);
static AUTO: OnceLock<Result<Option<Shared>, String>> = OnceLock::new();

/// `MC_VAULT_PATH`, else `<data dir>/vault.mcv`.
pub fn vault_path() -> PathBuf {
    env::var_os(PATH_ENV)
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| mc_vault::default_path(&Paths::platform()))
}

/// Make an unlocked vault the process-wide key source for providers (replaces any earlier one).
pub fn install_vault(vault: Arc<Mutex<Vault>>) {
    *INSTALLED.lock().unwrap_or_else(|p| p.into_inner()) = Some(vault);
}

/// Stop using an installed vault.
pub fn clear_installed_vault() {
    *INSTALLED.lock().unwrap_or_else(|p| p.into_inner()) = None;
}

fn auto_unlocked() -> Result<Option<Shared>, String> {
    AUTO.get_or_init(|| {
        let Some(passphrase) = env::var(PASSPHRASE_ENV).ok().filter(|p| !p.is_empty()) else {
            return Ok(None);
        };
        let path = vault_path();
        if !path.exists() {
            return Ok(None);
        }
        Vault::unlock(&path, &SecretString::new(passphrase), &VaultOptions::default())
            .map(|vault| Some(Arc::new(Mutex::new(vault))))
            .map_err(|e| format!("vault {}: {e}", path.display()))
    })
    .clone()
}

/// The vault's key for `provider`: `Ok(None)` when no vault is in use or it has no such entry.
pub fn vault_key(provider: &str) -> Result<Option<SecretString>, String> {
    let installed = INSTALLED.lock().unwrap_or_else(|p| p.into_inner()).clone();
    let Some(vault) = installed.map_or_else(auto_unlocked, |v| Ok(Some(v)))? else {
        return Ok(None);
    };
    let vault = vault.lock().unwrap_or_else(|p| p.into_inner());
    vault.get(provider).map_err(|e| format!("vault: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installed_vault_supplies_provider_keys() {
        let dir = tempfile::tempdir().unwrap();
        let mut vault = Vault::create(
            dir.path().join("v.mcv"),
            &SecretString::new("pass"),
            &VaultOptions::insecure_for_tests(),
        )
        .unwrap();
        vault.set("vault-test-provider", &"sk-from-vault".into()).unwrap();
        install_vault(Arc::new(Mutex::new(vault)));
        assert_eq!(
            vault_key("vault-test-provider").unwrap().unwrap().expose(),
            "sk-from-vault"
        );
        assert_eq!(vault_key("vault-test-absent").unwrap(), None);
        clear_installed_vault();
    }
}
