//! Cryptographic building blocks: randomness, Argon2id, XChaCha20-Poly1305, the ML-KEM-768 + X25519 hybrid KEM
//! and FN-DSA (Falcon-512) signatures.
//!
//! Every function here is small and deterministic apart from explicit randomness, so the format code in
//! `vault.rs` only composes them. Intermediate secrets live in [`Zeroizing`] buffers.

use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use fn_dsa::{
    DomainContext, FN_DSA_LOGN_512, HASH_ID_RAW, KeyPairGenerator, KeyPairGeneratorStandard, SigningKey,
    SigningKeyStandard, VerifyingKey, VerifyingKeyStandard, sign_key_size, signature_size, vrfy_key_size,
};
use hkdf::Hkdf;
use ml_kem::array::Array;
use ml_kem::{Decapsulate, DecapsulationKey, EncapsulationKey, KeyExport, MlKem768};
use sha2::{Digest, Sha256};
use x25519_dalek::{PublicKey as XPublicKey, StaticSecret};
use zeroize::Zeroizing;

use crate::codec::Reader;
use crate::error::VaultError;

/// ML-KEM-768 encapsulation key size.
pub(crate) const MLKEM_EK_LEN: usize = 1184;
/// ML-KEM-768 ciphertext size.
pub(crate) const MLKEM_CT_LEN: usize = 1088;
/// ML-KEM decapsulation-key seed (`d || z`).
pub(crate) const MLKEM_SEED_LEN: usize = 64;
/// Falcon-512 verifying key size.
pub(crate) const FALCON_VK_LEN: usize = vrfy_key_size(FN_DSA_LOGN_512);
/// Falcon-512 signing key size.
pub(crate) const FALCON_SK_LEN: usize = sign_key_size(FN_DSA_LOGN_512);
/// Falcon-512 signature size.
pub(crate) const FALCON_SIG_LEN: usize = signature_size(FN_DSA_LOGN_512);
/// XChaCha20-Poly1305 nonce size.
pub(crate) const NONCE_LEN: usize = 24;

const HYBRID_SALT: &[u8] = b"mc-vault/v1/hybrid-kem";

/// Fill `dest` from the operating system CSPRNG.
pub(crate) fn random(dest: &mut [u8]) -> Result<(), VaultError> {
    getrandom::fill(dest).map_err(|_| VaultError::Rng)
}

pub(crate) fn random_array<const N: usize>() -> Result<[u8; N], VaultError> {
    let mut out = [0u8; N];
    random(&mut out)?;
    Ok(out)
}

/// `rand_core` 0.6 adapter over the OS CSPRNG for FN-DSA, which only calls `fill_bytes`.
///
/// `fill_bytes` cannot fail, so a failure is recorded and checked by the caller after the operation;
/// the output of an operation that saw a failure is discarded.
struct OsRng06 {
    failed: bool,
}

impl OsRng06 {
    fn new() -> Self {
        Self { failed: false }
    }

    fn check(&self) -> Result<(), VaultError> {
        if self.failed { Err(VaultError::Rng) } else { Ok(()) }
    }
}

impl fn_dsa::RngCore for OsRng06 {
    fn next_u32(&mut self) -> u32 {
        let mut b = [0u8; 4];
        self.fill_bytes(&mut b);
        u32::from_le_bytes(b)
    }

    fn next_u64(&mut self) -> u64 {
        let mut b = [0u8; 8];
        self.fill_bytes(&mut b);
        u64::from_le_bytes(b)
    }

    fn fill_bytes(&mut self, dest: &mut [u8]) {
        if getrandom::fill(dest).is_err() {
            dest.fill(0);
            self.failed = true;
        }
    }

    fn try_fill_bytes(&mut self, dest: &mut [u8]) -> Result<(), fn_dsa::RngError> {
        getrandom::fill(dest).map_err(|_| fn_dsa::RngError::from(core::num::NonZeroU32::MIN))
    }
}

impl fn_dsa::CryptoRng for OsRng06 {}

// ---- Argon2id -------------------------------------------------------------------------------------------

/// Derive a 32-byte key-encryption key from a passphrase with Argon2id (v1.3).
pub(crate) fn derive_kek(
    passphrase: &[u8],
    salt: &[u8],
    m_cost_kib: u32,
    t_cost: u32,
    p_cost: u32,
) -> Result<Zeroizing<[u8; 32]>, VaultError> {
    let params = Params::new(m_cost_kib, t_cost, p_cost, Some(32)).map_err(|e| VaultError::Kdf(e.to_string()))?;
    let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut out = Zeroizing::new([0u8; 32]);
    argon
        .hash_password_into(passphrase, salt, out.as_mut())
        .map_err(|e| VaultError::Kdf(e.to_string()))?;
    Ok(out)
}

// ---- AEAD -------------------------------------------------------------------------------------------------

/// Encrypt with XChaCha20-Poly1305 under a fresh random nonce; returns `(nonce, ciphertext || tag)`.
pub(crate) fn aead_seal(
    key: &[u8; 32],
    aad: &[u8],
    plaintext: &[u8],
) -> Result<([u8; NONCE_LEN], Vec<u8>), VaultError> {
    let nonce = random_array::<NONCE_LEN>()?;
    let cipher = XChaCha20Poly1305::new(&(*key).into());
    let ct = cipher
        .encrypt(&XNonce::from(nonce), Payload { msg: plaintext, aad })
        .map_err(|_| VaultError::Malformed("plaintext too long"))?;
    Ok((nonce, ct))
}

/// Decrypt and authenticate; `None` on any authentication failure.
pub(crate) fn aead_open(key: &[u8; 32], nonce: &[u8; NONCE_LEN], aad: &[u8], ct: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
    let cipher = XChaCha20Poly1305::new(&(*key).into());
    cipher
        .decrypt(&XNonce::from(*nonce), Payload { msg: ct, aad })
        .ok()
        .map(Zeroizing::new)
}

// ---- Keys -------------------------------------------------------------------------------------------------

/// Public half of a vault identity.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct PublicKeys {
    pub(crate) mlkem_ek: Vec<u8>,
    pub(crate) x25519: [u8; 32],
    pub(crate) falcon_vk: Vec<u8>,
}

impl PublicKeys {
    pub(crate) fn write(&self, w: &mut crate::codec::Writer) {
        w.blob(&self.mlkem_ek).raw(&self.x25519).blob(&self.falcon_vk);
    }

    pub(crate) fn read(r: &mut Reader<'_>) -> Result<Self, VaultError> {
        let mlkem_ek = r.blob_exact(MLKEM_EK_LEN)?.to_vec();
        let x25519 = r.array::<32>()?;
        let falcon_vk = r.blob_exact(FALCON_VK_LEN)?.to_vec();
        let keys = Self {
            mlkem_ek,
            x25519,
            falcon_vk,
        };
        keys.validate()?;
        Ok(keys)
    }

    fn validate(&self) -> Result<(), VaultError> {
        encapsulation_key(&self.mlkem_ek)?;
        VerifyingKeyStandard::decode(&self.falcon_vk).ok_or(VaultError::InvalidPublicKey)?;
        Ok(())
    }

    /// Verify a Falcon-512 signature over `message` in domain `ctx`.
    pub(crate) fn verify(&self, ctx: &[u8], message: &[u8], signature: &[u8]) -> bool {
        signature.len() == FALCON_SIG_LEN
            && VerifyingKeyStandard::decode(&self.falcon_vk)
                .is_some_and(|vk| vk.verify(signature, &DomainContext(ctx), &HASH_ID_RAW, message))
    }
}

fn encapsulation_key(bytes: &[u8]) -> Result<EncapsulationKey<MlKem768>, VaultError> {
    let key = Array::try_from(bytes).map_err(|_| VaultError::InvalidPublicKey)?;
    EncapsulationKey::<MlKem768>::new(&key).map_err(|_| VaultError::InvalidPublicKey)
}

/// Private half of a vault identity. Every field zeroizes on drop.
pub(crate) struct PrivateKeys {
    mlkem: DecapsulationKey<MlKem768>,
    mlkem_seed: Zeroizing<[u8; MLKEM_SEED_LEN]>,
    x25519: StaticSecret,
    falcon_sk: Zeroizing<Vec<u8>>,
}

impl PrivateKeys {
    /// Generate a fresh identity.
    pub(crate) fn generate() -> Result<Self, VaultError> {
        let seed = Zeroizing::new(random_array::<MLKEM_SEED_LEN>()?);
        let x = Zeroizing::new(random_array::<32>()?);
        let mut falcon_sk = Zeroizing::new(vec![0u8; FALCON_SK_LEN]);
        let mut falcon_vk = vec![0u8; FALCON_VK_LEN];
        let mut rng = OsRng06::new();
        KeyPairGeneratorStandard::default().keygen(FN_DSA_LOGN_512, &mut rng, &mut falcon_sk, &mut falcon_vk);
        rng.check()?;
        Self::from_parts(&seed, &x, &falcon_sk)
    }

    fn from_parts(seed: &[u8; MLKEM_SEED_LEN], x: &[u8; 32], falcon_sk: &[u8]) -> Result<Self, VaultError> {
        SigningKeyStandard::decode(falcon_sk).ok_or(VaultError::Malformed("invalid signing key"))?;
        Ok(Self {
            mlkem: DecapsulationKey::<MlKem768>::from_seed(Array::from(*seed)),
            mlkem_seed: Zeroizing::new(*seed),
            x25519: StaticSecret::from(*x),
            falcon_sk: Zeroizing::new(falcon_sk.to_vec()),
        })
    }

    /// Serialized private keys: `mlkem seed (64) || x25519 (32) || falcon sk`.
    pub(crate) fn to_bytes(&self) -> Zeroizing<Vec<u8>> {
        let mut out = Zeroizing::new(Vec::with_capacity(MLKEM_SEED_LEN + 32 + FALCON_SK_LEN));
        out.extend_from_slice(self.mlkem_seed.as_ref());
        out.extend_from_slice(self.x25519.as_bytes());
        out.extend_from_slice(&self.falcon_sk);
        out
    }

    pub(crate) fn from_bytes(bytes: &[u8]) -> Result<Self, VaultError> {
        if bytes.len() != MLKEM_SEED_LEN + 32 + FALCON_SK_LEN {
            return Err(VaultError::Malformed("private key block has the wrong length"));
        }
        let mut seed = Zeroizing::new([0u8; MLKEM_SEED_LEN]);
        seed.copy_from_slice(&bytes[..MLKEM_SEED_LEN]);
        let mut x = Zeroizing::new([0u8; 32]);
        x.copy_from_slice(&bytes[MLKEM_SEED_LEN..MLKEM_SEED_LEN + 32]);
        Self::from_parts(&seed, &x, &bytes[MLKEM_SEED_LEN + 32..])
    }

    /// The public keys these private keys correspond to.
    pub(crate) fn public(&self) -> PublicKeys {
        let mut falcon_vk = vec![0u8; FALCON_VK_LEN];
        if let Some(sk) = SigningKeyStandard::decode(&self.falcon_sk) {
            sk.to_verifying_key(&mut falcon_vk);
        }
        PublicKeys {
            mlkem_ek: self.mlkem.encapsulation_key().to_bytes().to_vec(),
            x25519: XPublicKey::from(&self.x25519).to_bytes(),
            falcon_vk,
        }
    }

    /// Sign `message` with Falcon-512 in domain `ctx`.
    pub(crate) fn sign(&self, ctx: &[u8], message: &[u8]) -> Result<Vec<u8>, VaultError> {
        let mut sk = SigningKeyStandard::decode(&self.falcon_sk).ok_or(VaultError::Malformed("invalid signing key"))?;
        let mut sig = vec![0u8; FALCON_SIG_LEN];
        let mut rng = OsRng06::new();
        sk.sign(&mut rng, &DomainContext(ctx), &HASH_ID_RAW, message, &mut sig)
            .ok_or(VaultError::Malformed("signing failed"))?;
        rng.check()?;
        Ok(sig)
    }
}

// ---- Hybrid KEM + AEAD ("sealed box") ------------------------------------------------------------------

/// A secret sealed to one recipient's ML-KEM-768 + X25519 keys.
#[derive(Clone)]
pub(crate) struct Sealed {
    pub(crate) mlkem_ct: Vec<u8>,
    pub(crate) x25519_eph: [u8; 32],
    pub(crate) nonce: [u8; NONCE_LEN],
    pub(crate) ct: Vec<u8>,
}

impl Sealed {
    pub(crate) fn write(&self, w: &mut crate::codec::Writer) {
        w.blob(&self.mlkem_ct)
            .raw(&self.x25519_eph)
            .raw(&self.nonce)
            .blob(&self.ct);
    }

    pub(crate) fn read(r: &mut Reader<'_>) -> Result<Self, VaultError> {
        Ok(Self {
            mlkem_ct: r.blob_exact(MLKEM_CT_LEN)?.to_vec(),
            x25519_eph: r.array()?,
            nonce: r.array()?,
            ct: r.blob()?.to_vec(),
        })
    }
}

/// X-Wing-style combiner: HKDF-SHA256 over both shared secrets, bound to both ciphertexts and the recipient's
/// public keys, so neither component can be swapped or replayed against another recipient.
fn combine(
    ss_mlkem: &[u8],
    ss_x25519: &[u8],
    mlkem_ct: &[u8],
    x25519_eph: &[u8; 32],
    recipient: &PublicKeys,
) -> Zeroizing<[u8; 32]> {
    let mut ikm = Zeroizing::new(Vec::with_capacity(64));
    ikm.extend_from_slice(ss_mlkem);
    ikm.extend_from_slice(ss_x25519);
    let ek_hash = Sha256::digest(&recipient.mlkem_ek);
    let hk = Hkdf::<Sha256>::new(Some(HYBRID_SALT), &ikm);
    let mut key = Zeroizing::new([0u8; 32]);
    // 32 bytes is always a valid HKDF-SHA256 output length.
    let _ = hk.expand_multi_info(
        &[mlkem_ct, x25519_eph, &recipient.x25519, ek_hash.as_slice()],
        key.as_mut(),
    );
    key
}

/// Seal `plaintext` to `recipient` with associated data `aad`.
pub(crate) fn seal(recipient: &PublicKeys, aad: &[u8], plaintext: &[u8]) -> Result<Sealed, VaultError> {
    let ek = encapsulation_key(&recipient.mlkem_ek)?;
    // FIPS 203 encapsulation takes 32 fresh uniform bytes. Obtain them through our fallible OS RNG.
    let mut randomness = Zeroizing::new(ml_kem::B32::default());
    random(randomness.as_mut())?;
    let (mlkem_ct, ss_mlkem) = ek.encapsulate_deterministic(&randomness);
    let ss_mlkem = Zeroizing::new(ss_mlkem);
    let eph = StaticSecret::from(*Zeroizing::new(random_array::<32>()?));
    let x25519_eph = XPublicKey::from(&eph).to_bytes();
    let ss_x = eph.diffie_hellman(&XPublicKey::from(recipient.x25519));
    if !ss_x.was_contributory() {
        return Err(VaultError::InvalidPublicKey);
    }
    let key = combine(
        ss_mlkem.as_slice(),
        ss_x.as_bytes(),
        mlkem_ct.as_slice(),
        &x25519_eph,
        recipient,
    );
    let (nonce, ct) = aead_seal(&key, aad, plaintext)?;
    Ok(Sealed {
        mlkem_ct: mlkem_ct.to_vec(),
        x25519_eph,
        nonce,
        ct,
    })
}

/// Open a [`Sealed`] secret addressed to `keys`; `None` when it does not authenticate.
pub(crate) fn open(keys: &PrivateKeys, aad: &[u8], sealed: &Sealed) -> Option<Zeroizing<Vec<u8>>> {
    let ss_mlkem = Zeroizing::new(keys.mlkem.decapsulate_slice(&sealed.mlkem_ct).ok()?);
    let ss_x = keys.x25519.diffie_hellman(&XPublicKey::from(sealed.x25519_eph));
    if !ss_x.was_contributory() {
        return None;
    }
    let me = keys.public();
    let key = combine(
        ss_mlkem.as_slice(),
        ss_x.as_bytes(),
        &sealed.mlkem_ct,
        &sealed.x25519_eph,
        &me,
    );
    aead_open(&key, &sealed.nonce, aad, &sealed.ct)
}
