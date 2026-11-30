//! Typed vault failures. No variant ever carries a secret value, a passphrase or key material.

use std::io;
use std::path::PathBuf;

/// Everything that can go wrong opening, using or saving a vault or a share bundle.
#[derive(Debug, thiserror::Error)]
pub enum VaultError {
    /// No vault file exists at the path.
    #[error("no vault at {0}")]
    NotFound(PathBuf),
    /// `create` refuses to overwrite an existing vault.
    #[error("a vault already exists at {0}")]
    AlreadyExists(PathBuf),
    /// The data does not start with the expected magic bytes.
    #[error("not a minimal-code vault file ({0})")]
    NotAVault(&'static str),
    /// The data uses a format version this build cannot read.
    #[error("unsupported format version {found} (this build reads version {supported})")]
    UnsupportedVersion {
        /// Version in the file.
        found: u16,
        /// Version this build understands.
        supported: u16,
    },
    /// The data carries no signature.
    #[error("the file is not signed")]
    Unsigned,
    /// The signature does not verify: the data was modified or corrupted.
    #[error("signature check failed: the file was modified or corrupted")]
    BadSignature,
    /// Structurally invalid data (truncated, wrong field length, trailing bytes...).
    #[error("malformed data: {0}")]
    Malformed(&'static str),
    /// The passphrase is wrong, or the sealed key block was replaced.
    #[error("wrong passphrase, or the vault's key block was tampered with")]
    WrongPassphrase,
    /// The Argon2id parameters are below the accepted floor (or absurdly large).
    #[error("key derivation parameters m={m_cost_kib} KiB, t={t_cost}, p={p_cost} are outside the accepted range")]
    WeakKdf {
        /// Memory cost in KiB.
        m_cost_kib: u32,
        /// Iterations.
        t_cost: u32,
        /// Lanes.
        p_cost: u32,
    },
    /// The vault is older than a revision the caller has already seen.
    #[error("vault revision {found} is older than the last seen revision {expected_at_least}; possible rollback")]
    Rollback {
        /// Revision in the file.
        found: u64,
        /// Lowest acceptable revision.
        expected_at_least: u64,
    },
    /// Another writer saved the vault after this handle opened it (or the file was replaced).
    #[error("the vault changed on disk since it was opened (revision {on_disk}, expected {expected}); reopen it")]
    RevisionConflict {
        /// Revision this handle expected on disk.
        expected: u64,
        /// Revision actually on disk.
        on_disk: u64,
    },
    /// An entry failed authenticated decryption.
    #[error("entry `{0}` failed to decrypt: it was modified or corrupted")]
    EntryCorrupt(String),
    /// Entry names are 1–128 characters without control characters or surrounding whitespace.
    #[error("invalid entry name `{0}`")]
    InvalidName(String),
    /// Refusing to store an empty secret.
    #[error("refusing to store an empty secret for `{0}`")]
    EmptySecret(String),
    /// No entry with that name.
    #[error("no entry named `{0}`")]
    NoEntry(String),
    /// A share bundle or public identity was not signed by the expected key.
    #[error("not signed by the trusted sender")]
    UntrustedSender,
    /// A share bundle addressed to another vault.
    #[error("the share bundle is addressed to a different vault")]
    WrongRecipient,
    /// A public key failed validation.
    #[error("invalid public key")]
    InvalidPublicKey,
    /// The operating system's random number generator failed.
    #[error("the system random number generator failed")]
    Rng,
    /// Argon2id failed (allocation, parameters).
    #[error("key derivation failed: {0}")]
    Kdf(String),
    /// Reading the file failed.
    #[error("I/O error at {path}: {source}")]
    Io {
        /// File involved.
        path: PathBuf,
        /// Underlying error.
        #[source]
        source: io::Error,
    },
    /// Atomic replacement of the vault file failed.
    #[error("saving the vault failed: {0}")]
    Save(String),
}
