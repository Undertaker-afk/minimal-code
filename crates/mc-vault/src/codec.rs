//! A minimal length-prefixed binary codec. All integers are little-endian; byte strings carry a `u32` length.
//!
//! Hand-rolled on purpose: the format is small, fixed and security-relevant, so every field is read with an
//! explicit bound and no general-purpose deserializer sits between the file and the signature check.

use crate::error::VaultError;

/// Largest byte string the reader accepts (1 MiB): nothing in a vault comes close.
pub(crate) const MAX_BLOB: usize = 1 << 20;

#[derive(Default)]
pub(crate) struct Writer {
    buf: Vec<u8>,
}

impl Writer {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn raw(&mut self, bytes: &[u8]) -> &mut Self {
        self.buf.extend_from_slice(bytes);
        self
    }

    pub(crate) fn u8(&mut self, value: u8) -> &mut Self {
        self.buf.push(value);
        self
    }

    pub(crate) fn u16(&mut self, value: u16) -> &mut Self {
        self.raw(&value.to_le_bytes())
    }

    pub(crate) fn u32(&mut self, value: u32) -> &mut Self {
        self.raw(&value.to_le_bytes())
    }

    pub(crate) fn u64(&mut self, value: u64) -> &mut Self {
        self.raw(&value.to_le_bytes())
    }

    /// A `u32`-length-prefixed byte string.
    pub(crate) fn blob(&mut self, bytes: &[u8]) -> &mut Self {
        // Every blob written by this crate is far below 4 GiB.
        self.u32(u32::try_from(bytes.len()).unwrap_or(u32::MAX));
        self.raw(bytes)
    }

    pub(crate) fn as_slice(&self) -> &[u8] {
        &self.buf
    }

    pub(crate) fn into_vec(self) -> Vec<u8> {
        self.buf
    }
}

pub(crate) struct Reader<'a> {
    rest: &'a [u8],
}

impl<'a> Reader<'a> {
    pub(crate) fn new(bytes: &'a [u8]) -> Self {
        Self { rest: bytes }
    }

    pub(crate) fn take(&mut self, n: usize) -> Result<&'a [u8], VaultError> {
        if self.rest.len() < n {
            return Err(VaultError::Malformed("truncated data"));
        }
        let (head, tail) = self.rest.split_at(n);
        self.rest = tail;
        Ok(head)
    }

    pub(crate) fn array<const N: usize>(&mut self) -> Result<[u8; N], VaultError> {
        let mut out = [0u8; N];
        out.copy_from_slice(self.take(N)?);
        Ok(out)
    }

    pub(crate) fn u8(&mut self) -> Result<u8, VaultError> {
        Ok(self.array::<1>()?[0])
    }

    pub(crate) fn u16(&mut self) -> Result<u16, VaultError> {
        Ok(u16::from_le_bytes(self.array()?))
    }

    pub(crate) fn u32(&mut self) -> Result<u32, VaultError> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    pub(crate) fn u64(&mut self) -> Result<u64, VaultError> {
        Ok(u64::from_le_bytes(self.array()?))
    }

    pub(crate) fn blob(&mut self) -> Result<&'a [u8], VaultError> {
        let len = self.u32()? as usize;
        if len > MAX_BLOB {
            return Err(VaultError::Malformed("oversized field"));
        }
        self.take(len)
    }

    /// A blob that must have exactly `len` bytes.
    pub(crate) fn blob_exact(&mut self, len: usize) -> Result<&'a [u8], VaultError> {
        let bytes = self.blob()?;
        if bytes.len() != len {
            return Err(VaultError::Malformed("field has the wrong length"));
        }
        Ok(bytes)
    }

    pub(crate) fn finish(&self) -> Result<(), VaultError> {
        if self.rest.is_empty() {
            Ok(())
        } else {
            Err(VaultError::Malformed("trailing bytes"))
        }
    }
}
