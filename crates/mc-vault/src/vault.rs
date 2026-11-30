//! The vault file, public identities and share bundles.
//!
//! Layout of every container (vault file, public identity, share bundle), integers little-endian:
//!
//! ```text
//! magic (8) | format version u16 | body: u32 length + bytes | signature: u32 length + Falcon-512 signature
//! ```
//!
//! The signature covers everything before the signature field. See `docs/vault.md` for the body layouts.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use mc_settings::{Paths, SecretString};
use sha2::{Digest, Sha256};
use zeroize::{Zeroize, Zeroizing};

use crate::codec::{Reader, Writer};
use crate::crypto::{self, PrivateKeys, PublicKeys, Sealed};
use crate::error::VaultError;

/// File name of the default vault below the data directory.
pub const VAULT_FILE: &str = "vault.mcv";
/// The only format version this build reads and writes.
pub const FORMAT_VERSION: u16 = 1;

const VAULT_MAGIC: &[u8; 8] = b"MCVAULT\0";
const PUBLIC_MAGIC: &[u8; 8] = b"MCVPUB\0\0";
const SHARE_MAGIC: &[u8; 8] = b"MCVSHR\0\0";

const CTX_FILE: &[u8] = b"mc-vault/v1/file";
const CTX_PUBLIC: &[u8] = b"mc-vault/v1/public";
const CTX_SHARE: &[u8] = b"mc-vault/v1/share";

const AAD_KEYS: &[u8] = b"mc-vault/v1/keys\0";
const AAD_ENTRY: &[u8] = b"mc-vault/v1/entry\0";
const AAD_SHARE: &[u8] = b"mc-vault/v1/share\0";

const KDF_ARGON2ID_V13: u8 = 1;
const MAX_NAME_CHARS: usize = 128;

/// Default vault location: `<data dir>/vault.mcv`.
pub fn default_path(paths: &Paths) -> PathBuf {
    paths.data_dir().join(VAULT_FILE)
}

// ---- KDF parameters ---------------------------------------------------------------------------------------

/// Argon2id cost parameters, stored in the vault header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KdfParams {
    /// Memory cost in KiB.
    pub m_cost_kib: u32,
    /// Iterations.
    pub t_cost: u32,
    /// Parallel lanes.
    pub p_cost: u32,
}

impl KdfParams {
    /// RFC 9106 §4 second recommended option: 64 MiB, 3 passes, 4 lanes. The default for new vaults.
    pub const RFC9106_SECOND: Self = Self {
        m_cost_kib: 64 * 1024,
        t_cost: 3,
        p_cost: 4,
    };

    /// The weakest parameters a vault may use (OWASP's Argon2id minimum: 19 MiB, 2 passes).
    pub const FLOOR: Self = Self {
        m_cost_kib: 19 * 1024,
        t_cost: 2,
        p_cost: 1,
    };

    /// Far below [`FLOOR`](Self::FLOOR); only usable together with [`VaultOptions::insecure_for_tests`].
    pub const INSECURE_TEST: Self = Self {
        m_cost_kib: 64,
        t_cost: 1,
        p_cost: 1,
    };

    fn within_bounds(&self, allow_weak: bool) -> bool {
        let floor = if allow_weak { Self::INSECURE_TEST } else { Self::FLOOR };
        // The ceiling keeps a forged header from making unlock allocate unbounded memory or spin forever.
        self.m_cost_kib >= floor.m_cost_kib
            && self.t_cost >= floor.t_cost
            && self.p_cost >= floor.p_cost
            && self.m_cost_kib <= 4 * 1024 * 1024
            && self.t_cost <= 64
            && self.p_cost <= 64
            && self.m_cost_kib >= 8 * self.p_cost
    }

    fn check(&self, allow_weak: bool) -> Result<(), VaultError> {
        if self.within_bounds(allow_weak) {
            Ok(())
        } else {
            Err(VaultError::WeakKdf {
                m_cost_kib: self.m_cost_kib,
                t_cost: self.t_cost,
                p_cost: self.p_cost,
            })
        }
    }
}

impl Default for KdfParams {
    fn default() -> Self {
        Self::RFC9106_SECOND
    }
}

/// How a vault is created or unlocked.
#[derive(Clone, Debug, Default)]
pub struct VaultOptions {
    /// Argon2id parameters for [`Vault::create`] and [`Vault::change_passphrase`].
    pub kdf: KdfParams,
    /// Accept parameters below [`KdfParams::FLOOR`]. Tests only.
    pub allow_weak_kdf: bool,
    /// Reject a vault whose revision is lower than this (rollback detection across sessions).
    pub min_revision: Option<u64>,
}

impl VaultOptions {
    /// Cheap Argon2id parameters for unit tests. Never use these for a real vault.
    pub fn insecure_for_tests() -> Self {
        Self {
            kdf: KdfParams::INSECURE_TEST,
            allow_weak_kdf: true,
            min_revision: None,
        }
    }
}

// ---- Containers ---------------------------------------------------------------------------------------------

fn seal_container(magic: &[u8; 8], ctx: &[u8], body: &[u8], keys: &PrivateKeys) -> Result<Vec<u8>, VaultError> {
    let mut w = Writer::new();
    w.raw(magic).u16(FORMAT_VERSION).blob(body);
    let signature = keys.sign(ctx, w.as_slice())?;
    w.blob(&signature);
    Ok(w.into_vec())
}

/// A parsed but not yet verified container.
struct Container<'a> {
    signed: &'a [u8],
    body: &'a [u8],
    signature: &'a [u8],
}

impl Container<'_> {
    fn verify(&self, keys: &PublicKeys, ctx: &[u8]) -> Result<(), VaultError> {
        if keys.verify(ctx, self.signed, self.signature) {
            Ok(())
        } else {
            Err(VaultError::BadSignature)
        }
    }
}

fn read_container<'a>(bytes: &'a [u8], magic: &[u8; 8], what: &'static str) -> Result<Container<'a>, VaultError> {
    if bytes.len() < magic.len() || &bytes[..magic.len()] != magic {
        return Err(VaultError::NotAVault(what));
    }
    let mut r = Reader::new(&bytes[magic.len()..]);
    let version = r.u16()?;
    if version != FORMAT_VERSION {
        return Err(VaultError::UnsupportedVersion {
            found: version,
            supported: FORMAT_VERSION,
        });
    }
    let body = r.blob()?;
    let signed_len = magic.len() + 2 + 4 + body.len();
    if bytes.len() == signed_len {
        return Err(VaultError::Unsigned);
    }
    let signature = r.blob()?;
    r.finish()?;
    if signature.is_empty() {
        return Err(VaultError::Unsigned);
    }
    Ok(Container {
        signed: &bytes[..signed_len],
        body,
        signature,
    })
}

// ---- Vault --------------------------------------------------------------------------------------------------

/// Everything in the header that the sealed key block is bound to.
#[derive(Clone)]
struct Header {
    vault_id: [u8; 16],
    kdf: KdfParams,
    salt: [u8; 16],
    public: PublicKeys,
    keys_nonce: [u8; crypto::NONCE_LEN],
    keys_ct: Vec<u8>,
}

impl Header {
    fn write_core(&self, w: &mut Writer) {
        w.raw(&self.vault_id)
            .u8(KDF_ARGON2ID_V13)
            .u32(self.kdf.m_cost_kib)
            .u32(self.kdf.t_cost)
            .u32(self.kdf.p_cost)
            .raw(&self.salt);
        self.public.write(w);
    }

    fn keys_aad(&self) -> Vec<u8> {
        let mut w = Writer::new();
        w.raw(AAD_KEYS).u16(FORMAT_VERSION);
        self.write_core(&mut w);
        w.into_vec()
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, VaultError> {
        let vault_id = r.array()?;
        if r.u8()? != KDF_ARGON2ID_V13 {
            return Err(VaultError::Malformed("unknown key derivation function"));
        }
        let kdf = KdfParams {
            m_cost_kib: r.u32()?,
            t_cost: r.u32()?,
            p_cost: r.u32()?,
        };
        let salt = r.array()?;
        let public = PublicKeys::read(r)?;
        let keys_nonce = r.array()?;
        let keys_ct = r.blob()?.to_vec();
        Ok(Self {
            vault_id,
            kdf,
            salt,
            public,
            keys_nonce,
            keys_ct,
        })
    }

    fn seal_keys(&mut self, passphrase: &SecretString, keys: &PrivateKeys) -> Result<(), VaultError> {
        let kek = derive(passphrase, &self.salt, &self.kdf)?;
        let (nonce, ct) = crypto::aead_seal(&kek, &self.keys_aad(), &keys.to_bytes())?;
        self.keys_nonce = nonce;
        self.keys_ct = ct;
        Ok(())
    }
}

fn derive(passphrase: &SecretString, salt: &[u8; 16], kdf: &KdfParams) -> Result<Zeroizing<[u8; 32]>, VaultError> {
    crypto::derive_kek(
        passphrase.expose().as_bytes(),
        salt,
        kdf.m_cost_kib,
        kdf.t_cost,
        kdf.p_cost,
    )
}

struct Parsed {
    header: Header,
    revision: u64,
    entries: BTreeMap<String, Sealed>,
}

/// Parse a vault file and verify its signature with the public key it carries.
fn parse_vault(bytes: &[u8]) -> Result<Parsed, VaultError> {
    let container = read_container(bytes, VAULT_MAGIC, "bad magic")?;
    let mut r = Reader::new(container.body);
    let header = Header::read(&mut r)?;
    let revision = r.u64()?;
    let count = r.u32()?;
    let mut entries = BTreeMap::new();
    for _ in 0..count {
        let name = std::str::from_utf8(r.blob()?).map_err(|_| VaultError::Malformed("entry name is not UTF-8"))?;
        let sealed = Sealed::read(&mut r)?;
        if entries.insert(name.to_owned(), sealed).is_some() {
            return Err(VaultError::Malformed("duplicate entry name"));
        }
    }
    r.finish()?;
    container.verify(&header.public, CTX_FILE)?;
    Ok(Parsed {
        header,
        revision,
        entries,
    })
}

fn read_file(path: &Path) -> Result<Vec<u8>, VaultError> {
    fs::read(path).map_err(|source| {
        if source.kind() == io::ErrorKind::NotFound {
            VaultError::NotFound(path.to_path_buf())
        } else {
            VaultError::Io {
                path: path.to_path_buf(),
                source,
            }
        }
    })
}

fn validate_name(name: &str) -> Result<(), VaultError> {
    let count = name.chars().count();
    if count == 0 || count > MAX_NAME_CHARS || name.trim() != name || name.chars().any(char::is_control) {
        return Err(VaultError::InvalidName(name.chars().take(MAX_NAME_CHARS).collect()));
    }
    Ok(())
}

fn entry_aad(vault_id: &[u8; 16], name: &str) -> Vec<u8> {
    let mut w = Writer::new();
    w.raw(AAD_ENTRY).u16(FORMAT_VERSION).raw(vault_id).raw(name.as_bytes());
    w.into_vec()
}

fn share_aad(sender: &[u8; 16], recipient: &[u8; 16], name: &str) -> Vec<u8> {
    let mut w = Writer::new();
    w.raw(AAD_SHARE)
        .u16(FORMAT_VERSION)
        .raw(sender)
        .raw(recipient)
        .raw(name.as_bytes());
    w.into_vec()
}

fn into_secret(mut plaintext: Zeroizing<Vec<u8>>, name: &str) -> Result<SecretString, VaultError> {
    match String::from_utf8(std::mem::take(&mut *plaintext)) {
        Ok(text) => Ok(SecretString::new(text)),
        Err(error) => {
            error.into_bytes().zeroize();
            Err(VaultError::EntryCorrupt(name.to_owned()))
        }
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// An unlocked vault. Secrets stay sealed in memory and are decrypted one at a time by [`Vault::get`].
///
/// Mutations ([`set`](Self::set), [`remove`](Self::remove), [`import_shared`](Self::import_shared)) change the
/// in-memory state; [`save`](Self::save) signs and writes it atomically.
pub struct Vault {
    path: PathBuf,
    header: Header,
    keys: PrivateKeys,
    entries: BTreeMap<String, Sealed>,
    revision: u64,
}

impl fmt::Debug for Vault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Vault")
            .field("path", &self.path)
            .field("id", &self.id())
            .field("revision", &self.revision)
            .field("entries", &self.entries.len())
            .finish_non_exhaustive()
    }
}

impl Vault {
    /// Create a new vault at `path` and write it (revision 1). Refuses to overwrite an existing file.
    pub fn create(
        path: impl Into<PathBuf>,
        passphrase: &SecretString,
        options: &VaultOptions,
    ) -> Result<Self, VaultError> {
        let path = path.into();
        if passphrase.expose().is_empty() {
            return Err(VaultError::EmptySecret("passphrase".into()));
        }
        options.kdf.check(options.allow_weak_kdf)?;
        if path.exists() {
            return Err(VaultError::AlreadyExists(path));
        }
        let keys = PrivateKeys::generate()?;
        let mut header = Header {
            vault_id: crypto::random_array()?,
            kdf: options.kdf,
            salt: crypto::random_array()?,
            public: keys.public(),
            keys_nonce: [0; crypto::NONCE_LEN],
            keys_ct: Vec::new(),
        };
        header.seal_keys(passphrase, &keys)?;
        let mut vault = Self {
            path,
            header,
            keys,
            entries: BTreeMap::new(),
            revision: 0,
        };
        vault.save()?;
        Ok(vault)
    }

    /// Open and unlock the vault at `path`.
    ///
    /// Order: magic and version, structure, signature (with the embedded verifying key), KDF bounds, Argon2id,
    /// key-block decryption, and finally a check that the decrypted private keys match the signed public keys.
    pub fn unlock(
        path: impl Into<PathBuf>,
        passphrase: &SecretString,
        options: &VaultOptions,
    ) -> Result<Self, VaultError> {
        let path = path.into();
        let bytes = read_file(&path)?;
        let Parsed {
            header,
            revision,
            entries,
        } = parse_vault(&bytes)?;
        if let Some(min) = options.min_revision
            && revision < min
        {
            return Err(VaultError::Rollback {
                found: revision,
                expected_at_least: min,
            });
        }
        header.kdf.check(options.allow_weak_kdf)?;
        let kek = derive(passphrase, &header.salt, &header.kdf)?;
        let plain = crypto::aead_open(&kek, &header.keys_nonce, &header.keys_aad(), &header.keys_ct)
            .ok_or(VaultError::WrongPassphrase)?;
        let keys = PrivateKeys::from_bytes(&plain)?;
        if keys.public() != header.public {
            return Err(VaultError::BadSignature);
        }
        Ok(Self {
            path,
            header,
            keys,
            entries,
            revision,
        })
    }

    /// Path of the vault file.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Random vault id, hex.
    pub fn id(&self) -> String {
        hex(&self.header.vault_id)
    }

    /// Revision of the file as last loaded or saved. Every save increments it.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Argon2id parameters in use.
    pub fn kdf(&self) -> KdfParams {
        self.header.kdf
    }

    /// Entry names, sorted.
    pub fn names(&self) -> Vec<&str> {
        self.entries.keys().map(String::as_str).collect()
    }

    /// True when an entry named `name` exists.
    pub fn contains(&self, name: &str) -> bool {
        self.entries.contains_key(name)
    }

    /// Decrypt one entry; `Ok(None)` when there is none.
    pub fn get(&self, name: &str) -> Result<Option<SecretString>, VaultError> {
        let Some(sealed) = self.entries.get(name) else {
            return Ok(None);
        };
        let plain = crypto::open(&self.keys, &entry_aad(&self.header.vault_id, name), sealed)
            .ok_or_else(|| VaultError::EntryCorrupt(name.to_owned()))?;
        into_secret(plain, name).map(Some)
    }

    /// Store or replace an entry (in memory; call [`save`](Self::save)).
    pub fn set(&mut self, name: &str, secret: &SecretString) -> Result<(), VaultError> {
        validate_name(name)?;
        if secret.is_blank() {
            return Err(VaultError::EmptySecret(name.to_owned()));
        }
        if secret.expose().len() > crate::codec::MAX_BLOB / 2 {
            return Err(VaultError::Malformed("secret too large"));
        }
        let sealed = crypto::seal(
            &self.header.public,
            &entry_aad(&self.header.vault_id, name),
            secret.expose().as_bytes(),
        )?;
        self.entries.insert(name.to_owned(), sealed);
        Ok(())
    }

    pub(crate) fn update_entry(&mut self, name: &str, secret: Option<&SecretString>) -> Result<bool, VaultError> {
        let previous = self.entries.get(name).cloned();
        if let Some(secret) = secret {
            self.set(name, secret)?;
        } else if !self.remove(name) {
            return Ok(false);
        }

        if let Err(error) = self.save() {
            if let Some(previous) = previous {
                self.entries.insert(name.to_owned(), previous);
            } else {
                self.entries.remove(name);
            }
            return Err(error);
        }
        Ok(true)
    }

    /// Remove an entry (in memory); `false` when there was none.
    pub fn remove(&mut self, name: &str) -> bool {
        self.entries.remove(name).is_some()
    }

    /// Re-wrap the private keys under a new passphrase and new Argon2id parameters (in memory; call `save`).
    pub fn change_passphrase(
        &mut self,
        new_passphrase: &SecretString,
        options: &VaultOptions,
    ) -> Result<(), VaultError> {
        if new_passphrase.expose().is_empty() {
            return Err(VaultError::EmptySecret("passphrase".into()));
        }
        options.kdf.check(options.allow_weak_kdf)?;
        let mut header = self.header.clone();
        header.kdf = options.kdf;
        header.salt = crypto::random_array()?;
        header.seal_keys(new_passphrase, &self.keys)?;
        self.header = header;
        Ok(())
    }

    /// Sign and atomically write the vault, incrementing its revision.
    ///
    /// Fails with [`VaultError::RevisionConflict`] when the file on disk is not the revision this handle last
    /// loaded or saved (another process saved in between, or the file was replaced or deleted).
    pub fn save(&mut self) -> Result<(), VaultError> {
        let lock_path = self.path.with_added_extension("lock");
        let lock = (|| {
            if let Some(parent) = lock_path.parent().filter(|path| !path.as_os_str().is_empty()) {
                fs::create_dir_all(parent)?;
            }
            let file = fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(&lock_path)?;
            file.lock()?;
            Ok::<_, io::Error>(file)
        })()
        .map_err(|source| VaultError::Io {
            path: lock_path,
            source,
        })?;
        let on_disk = match fs::read(&self.path) {
            Ok(_) if self.revision == 0 => return Err(VaultError::AlreadyExists(self.path.clone())),
            Ok(bytes) => {
                let parsed = parse_vault(&bytes)?;
                if parsed.header.public != self.header.public || parsed.header.vault_id != self.header.vault_id {
                    return Err(VaultError::BadSignature);
                }
                parsed.revision
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => 0,
            Err(source) => {
                return Err(VaultError::Io {
                    path: self.path.clone(),
                    source,
                });
            }
        };
        if on_disk != self.revision {
            return Err(VaultError::RevisionConflict {
                expected: self.revision,
                on_disk,
            });
        }
        let next = self
            .revision
            .checked_add(1)
            .ok_or(VaultError::Malformed("revision overflow"))?;
        let bytes = self.serialize(next)?;
        mc_settings::atomic_write(&self.path, &bytes).map_err(|e| VaultError::Save(e.to_string()))?;
        drop(lock);
        self.revision = next;
        Ok(())
    }

    fn serialize(&self, revision: u64) -> Result<Vec<u8>, VaultError> {
        let mut w = Writer::new();
        self.header.write_core(&mut w);
        w.raw(&self.header.keys_nonce).blob(&self.header.keys_ct);
        w.u64(revision);
        w.u32(u32::try_from(self.entries.len()).map_err(|_| VaultError::Malformed("too many entries"))?);
        for (name, sealed) in &self.entries {
            w.blob(name.as_bytes());
            sealed.write(&mut w);
        }
        if w.as_slice().len() > crate::codec::MAX_BLOB {
            return Err(VaultError::Malformed("vault body too large"));
        }
        seal_container(VAULT_MAGIC, CTX_FILE, w.as_slice(), &self.keys)
    }

    /// This vault's public identity.
    pub fn public_identity(&self) -> PublicIdentity {
        PublicIdentity {
            vault_id: self.header.vault_id,
            keys: self.header.public.clone(),
        }
    }

    /// The self-signed public identity file to give to people who want to share keys with this vault.
    pub fn export_public(&self) -> Result<Vec<u8>, VaultError> {
        let mut w = Writer::new();
        w.raw(&self.header.vault_id);
        self.header.public.write(&mut w);
        seal_container(PUBLIC_MAGIC, CTX_PUBLIC, w.as_slice(), &self.keys)
    }

    /// Seal entry `name` to `recipient` and sign the bundle with this vault's key.
    pub fn export_for(&self, name: &str, recipient: &PublicIdentity) -> Result<Vec<u8>, VaultError> {
        let secret = self.get(name)?.ok_or_else(|| VaultError::NoEntry(name.to_owned()))?;
        let aad = share_aad(&self.header.vault_id, &recipient.vault_id, name);
        let sealed = crypto::seal(&recipient.keys, &aad, secret.expose().as_bytes())?;
        let mut w = Writer::new();
        w.raw(&self.header.vault_id)
            .raw(&recipient.vault_id)
            .blob(name.as_bytes());
        sealed.write(&mut w);
        seal_container(SHARE_MAGIC, CTX_SHARE, w.as_slice(), &self.keys)
    }

    /// Verify a share bundle against `trusted_sender`, decrypt it and store it under `store_as` (default: the
    /// sender's entry name). Returns the stored name. In memory; call [`save`](Self::save).
    pub fn import_shared(
        &mut self,
        bundle: &[u8],
        trusted_sender: &PublicIdentity,
        store_as: Option<&str>,
    ) -> Result<String, VaultError> {
        let container = read_container(bundle, SHARE_MAGIC, "not a share bundle")?;
        container
            .verify(&trusted_sender.keys, CTX_SHARE)
            .map_err(|_| VaultError::UntrustedSender)?;
        let mut r = Reader::new(container.body);
        let sender: [u8; 16] = r.array()?;
        let recipient: [u8; 16] = r.array()?;
        let name = std::str::from_utf8(r.blob()?)
            .map_err(|_| VaultError::Malformed("entry name is not UTF-8"))?
            .to_owned();
        let sealed = Sealed::read(&mut r)?;
        r.finish()?;
        if sender != trusted_sender.vault_id {
            return Err(VaultError::UntrustedSender);
        }
        if recipient != self.header.vault_id {
            return Err(VaultError::WrongRecipient);
        }
        let plain = crypto::open(&self.keys, &share_aad(&sender, &recipient, &name), &sealed)
            .ok_or_else(|| VaultError::EntryCorrupt(name.clone()))?;
        let secret = into_secret(plain, &name)?;
        let target = store_as.unwrap_or(&name).to_owned();
        self.set(&target, &secret)?;
        Ok(target)
    }
}

/// Peek at a vault file's revision after verifying its signature, without the passphrase.
pub fn verified_revision(path: &Path) -> Result<u64, VaultError> {
    Ok(parse_vault(&read_file(path)?)?.revision)
}

// ---- Public identity --------------------------------------------------------------------------------------

/// Another vault's public keys: ML-KEM-768 + X25519 for sealing, Falcon-512 for verifying its signatures.
///
/// Parsing checks the self-signature, which proves the file is intact but not *whose* it is: compare
/// [`fingerprint`](Self::fingerprint) with the owner over a separate channel before trusting it.
#[derive(Clone, PartialEq, Eq)]
pub struct PublicIdentity {
    vault_id: [u8; 16],
    keys: PublicKeys,
}

impl fmt::Debug for PublicIdentity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PublicIdentity")
            .field("vault_id", &self.vault_id())
            .field("fingerprint", &self.fingerprint())
            .finish()
    }
}

impl PublicIdentity {
    /// Parse and self-verify an identity produced by [`Vault::export_public`].
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, VaultError> {
        let container = read_container(bytes, PUBLIC_MAGIC, "not a public identity")?;
        let mut r = Reader::new(container.body);
        let vault_id = r.array()?;
        let keys = PublicKeys::read(&mut r)?;
        r.finish()?;
        container.verify(&keys, CTX_PUBLIC)?;
        Ok(Self { vault_id, keys })
    }

    /// Vault id, hex.
    pub fn vault_id(&self) -> String {
        hex(&self.vault_id)
    }

    /// SHA-256 over the vault id and all public keys, first 16 bytes as 8 groups of 4 hex digits.
    pub fn fingerprint(&self) -> String {
        let mut w = Writer::new();
        w.raw(&self.vault_id);
        self.keys.write(&mut w);
        let digest = Sha256::digest(w.as_slice());
        digest[..16].chunks(2).map(hex).collect::<Vec<_>>().join(":")
    }
}
