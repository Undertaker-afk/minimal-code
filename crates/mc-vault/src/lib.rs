//! Encrypted, signed, post-quantum file vault for provider API keys (see `docs/vault.md`).
//!
//! * A passphrase becomes a key-encryption key with **Argon2id** (RFC 9106 second recommendation by default:
//!   64 MiB, t=3, p=4; parameters and a 16-byte salt live in the header; weaker parameters are refused).
//! * Each vault has an identity: **ML-KEM-768** (FIPS 203) + **X25519** for encryption and **FN-DSA / Falcon-512**
//!   for signatures. The private keys are sealed under the KEK with **XChaCha20-Poly1305**, bound to the header.
//! * Every entry is sealed with the hybrid KEM (X-Wing-style HKDF-SHA256 combiner over both shared secrets, both
//!   ciphertexts and the recipient keys) and XChaCha20-Poly1305 with a fresh random nonce and
//!   AAD = format version + vault id + entry name.
//! * Every save signs the whole serialized vault (header, entries, monotonically increasing revision). Unlock checks
//!   magic, version and signature before it spends any work on the passphrase.
//! * [`Vault::export_for`] seals one entry to another vault's [`PublicIdentity`] and signs it;
//!   [`Vault::import_shared`] verifies the bundle against a trusted sender identity before storing it.
//!
//! Secrets are [`mc_settings::SecretString`]s (redacted `Debug`/`Display`, zeroized on drop); decrypted buffers
//! are zeroized; no error carries a secret.

mod backend;
mod codec;
mod crypto;
mod error;
mod vault;

pub use backend::VaultCredentialBackend;
pub use error::VaultError;
pub use vault::{
    FORMAT_VERSION, KdfParams, PublicIdentity, VAULT_FILE, Vault, VaultOptions, default_path, verified_revision,
};
