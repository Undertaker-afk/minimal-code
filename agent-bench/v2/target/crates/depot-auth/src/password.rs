use crate::hashing::hmac_sha256;
use depot_core::{DomainError, DomainResult};

/// Parameters for PBKDF2-HMAC-SHA256.
#[derive(Debug, Clone, Copy)]
pub struct Pbkdf2Params {
    /// Number of iterations (c). Must be >= 1.
    pub iterations: u32,
    /// Length of derived key in bytes.
    pub dk_len: usize,
}

impl Default for Pbkdf2Params {
    fn default() -> Self {
        Pbkdf2Params {
            iterations: 10_000,
            dk_len: 32,
        }
    }
}

/// PBKDF2-HMAC-SHA256 key derivation.
pub fn pbkdf2_hmac_sha256(password: &[u8], salt: &[u8], params: Pbkdf2Params) -> Vec<u8> {
    let h_len = 32usize;
    let dk_len = params.dk_len;
    let l = (dk_len + h_len - 1) / h_len;
    let mut dk = Vec::with_capacity(l * h_len);

    for block_idx in 1..=(l as u32) {
        let mut salt_block = Vec::with_capacity(salt.len() + 4);
        salt_block.extend_from_slice(salt);
        salt_block.extend_from_slice(&block_idx.to_be_bytes());
        let mut u = hmac_sha256(password, &salt_block);
        let mut t = u;

        for _ in 1..params.iterations {
            u = hmac_sha256(password, &u);
            for (ti, ui) in t.iter_mut().zip(u.iter()) {
                *ti ^= *ui;
            }
        }
        dk.extend_from_slice(&t);
    }

    dk.truncate(dk_len);
    dk
}

/// Hash a password with a caller-supplied salt using PBKDF2-HMAC-SHA256.
///
/// Returns a storage string in the format: `pbkdf2$<iterations>$<salt_hex>$<dk_hex>`.
pub fn hash_password(password: &str, salt: &[u8], params: Pbkdf2Params) -> String {
    let dk = pbkdf2_hmac_sha256(password.as_bytes(), salt, params);
    format!(
        "pbkdf2${}${}${}",
        params.iterations,
        hex_encode(salt),
        hex_encode(&dk)
    )
}

/// Verify a password against a stored PBKDF2 hash string.
///
/// Expected format: `pbkdf2$<iterations>$<salt_hex>$<dk_hex>`.
/// Returns `Ok(true)` on match, `Ok(false)` on mismatch, `Err` on malformed input.
pub fn verify_password(password: &str, stored: &str) -> DomainResult<bool> {
    let parts: Vec<&str> = stored.split('$').collect();
    if parts.len() != 4 || parts[0] != "pbkdf2" {
        return Err(DomainError::invalid(
            "password_hash",
            "expected format pbkdf2$<iterations>$<salt_hex>$<dk_hex>",
        ));
    }
    let iterations: u32 = parts[1]
        .parse()
        .map_err(|_| DomainError::invalid("password_hash", "invalid iterations"))?;
    if iterations == 0 {
        return Err(DomainError::invalid("password_hash", "iterations must be >= 1"));
    }
    let salt = hex_decode(parts[2])
        .map_err(|e| DomainError::invalid("password_hash", format!("invalid salt hex: {e}")))?;
    let expected_dk = hex_decode(parts[3])
        .map_err(|e| DomainError::invalid("password_hash", format!("invalid dk hex: {e}")))?;
    let params = Pbkdf2Params {
        iterations,
        dk_len: expected_dk.len(),
    };
    let computed = pbkdf2_hmac_sha256(password.as_bytes(), &salt, params);
    Ok(constant_time_eq(&computed, &expected_dk))
}

/// Constant-time equality comparison.
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff: u8 = 0;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Hex-encode bytes to a lowercase hex string.
pub fn hex_encode(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push(nibble_to_hex(b >> 4));
        s.push(nibble_to_hex(b & 0x0f));
    }
    s
}

/// Decode a hex string to bytes.
pub fn hex_decode(s: &str) -> Result<Vec<u8>, String> {
    if s.len() % 2 != 0 {
        return Err("odd-length hex string".to_string());
    }
    let mut out = Vec::with_capacity(s.len() / 2);
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let hi = hex_to_nibble(bytes[i])?;
        let lo = hex_to_nibble(bytes[i + 1])?;
        out.push((hi << 4) | lo);
        i += 2;
    }
    Ok(out)
}

fn nibble_to_hex(n: u8) -> char {
    match n {
        0..=9 => (b'0' + n) as char,
        10..=15 => (b'a' + (n - 10)) as char,
        _ => '0',
    }
}

fn hex_to_nibble(b: u8) -> Result<u8, String> {
    match b {
        b'0'..=b'9' => Ok(b - b'0'),
        b'a'..=b'f' => Ok(b - b'a' + 10),
        b'A'..=b'F' => Ok(b - b'A' + 10),
        _ => Err(format!("invalid hex char: {}", b as char)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_roundtrip() {
        let data = b"hello world";
        let enc = hex_encode(data);
        let dec = hex_decode(&enc).unwrap();
        assert_eq!(dec, data);
    }

    #[test]
    fn constant_time_eq_works() {
        assert!(constant_time_eq(b"abc", b"abc"));
        assert!(!constant_time_eq(b"abc", b"abd"));
        assert!(!constant_time_eq(b"abc", b"ab"));
    }
}
