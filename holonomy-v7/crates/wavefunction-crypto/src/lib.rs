//! Cryptographic building blocks for `.wavefunction`, implemented behind the
//! decisions recorded in `PROTECTED-DOCUMENT-DESIGN.md` §13.
//!
//! **Scope and honesty.** This crate currently implements only the *key
//! schedule* portion of the design: HKDF-SHA-256 subkey derivation
//! (RFC 5869) with the domain-separated labels and key-epoch structure from
//! §3. It deliberately does **not** yet provide AEAD, the X-Wing KEM, or
//! Argon2id — those need crates that are not in the pinned offline dependency
//! graph and so cannot be added under the `--locked` CI gate from this
//! environment (see `PROTECTED-DOCUMENT-DESIGN.md` §2.1 and the KAT harness).
//!
//! No AEAD is present, so **no confidentiality is provided** by this crate yet.
//! Nothing here is an independent security review, and no release claim may be
//! made from it. It *is* real, specified cryptography with deterministic test
//! vectors, not scaffolding.

use hkdf::Hkdf;
use sha2::Sha256;
use std::fmt;
use zeroize::Zeroize;

/// Fixed length of the 32-byte file key (FK) wrapped in the header (§3).
pub const FILE_KEY_LEN: usize = 32;
/// Fixed length of a per-epoch record key derived from FK.
pub const RECORD_KEY_LEN: usize = 32;

/// Domain-separation context for the record-key derivation (§3).
///
/// The design derives `record_key(epoch) = HKDF(FK, info = "wavefunction/v1/record-key" ‖ epoch)`.
/// We use a fixed literal label followed by the big-endian epoch so the info
/// string is unambiguous and versioned.
const RECORD_KEY_LABEL: &[u8] = b"wavefunction/v1/record-key";

/// Errors from key-schedule operations.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CryptoError {
    /// A provided key had the wrong length.
    WrongKeyLength,
    /// HKDF expansion failed (output longer than 255 * hash length).
    ExpandFailed,
}

impl std::fmt::Display for CryptoError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CryptoError::WrongKeyLength => write!(f, "wrong key length"),
            CryptoError::ExpandFailed => write!(f, "HKDF expand failed"),
        }
    }
}

impl std::error::Error for CryptoError {}

/// The 32-byte file key. Zeroised on drop.
#[derive(Clone)]
pub struct FileKey([u8; FILE_KEY_LEN]);

impl FileKey {
    /// Wrap raw bytes, rejecting anything that is not exactly 32 bytes.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, CryptoError> {
        if bytes.len() != FILE_KEY_LEN {
            return Err(CryptoError::WrongKeyLength);
        }
        let mut key = [0u8; FILE_KEY_LEN];
        key.copy_from_slice(bytes);
        Ok(Self(key))
    }

    /// Borrow the raw bytes (for KEM/AEAD wrapping, not for logging).
    pub fn as_bytes(&self) -> &[u8; FILE_KEY_LEN] {
        &self.0
    }

    /// Derive the record key for `epoch` via HKDF-SHA-256 with a
    /// domain-separated info string (design §3).
    pub fn derive_record_key(&self, epoch: u32) -> Result<RecordKey, CryptoError> {
        let mut info = Vec::with_capacity(RECORD_KEY_LABEL.len() + 4);
        info.extend_from_slice(RECORD_KEY_LABEL);
        info.extend_from_slice(&epoch.to_be_bytes());

        let hkdf = Hkdf::<Sha256>::new(None, &self.0);
        let mut out = [0u8; RECORD_KEY_LEN];
        hkdf.expand(&info, &mut out)
            .map_err(|_| CryptoError::ExpandFailed)?;
        info.zeroize();
        Ok(RecordKey(out))
    }
}

impl Drop for FileKey {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

/// Redacting `Debug`: key material must never appear in logs or panics.
impl fmt::Debug for FileKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("FileKey(<redacted>)")
    }
}

/// A per-epoch record key. Zeroised on drop.
pub struct RecordKey([u8; RECORD_KEY_LEN]);

impl RecordKey {
    /// Borrow the record-key bytes (to be handed to the AEAD, not logged).
    pub fn as_bytes(&self) -> &[u8; RECORD_KEY_LEN] {
        &self.0
    }
}

impl Drop for RecordKey {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

/// Redacting `Debug`: key material must never appear in logs or panics.
impl fmt::Debug for RecordKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("RecordKey(<redacted>)")
    }
}

/// Derive `out_len` bytes from `ikm` with HKDF-SHA-256 and an explicit `info`.
///
/// A thin, testable wrapper used for the known-answer tests against RFC 5869.
pub fn hkdf_sha256(
    ikm: &[u8],
    salt: Option<&[u8]>,
    info: &[u8],
    out: &mut [u8],
) -> Result<(), CryptoError> {
    let hkdf = Hkdf::<Sha256>::new(salt, ikm);
    hkdf.expand(info, out)
        .map_err(|_| CryptoError::ExpandFailed)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RFC 5869 Test Case 1 (SHA-256): the canonical HKDF known-answer test.
    /// IKM=0x0b*22, salt=0x000102...0c, info=0xf0f1...f9, L=42.
    #[test]
    fn hkdf_matches_rfc5869_test_case_1() {
        let ikm = [0x0bu8; 22];
        let salt: [u8; 13] = [
            0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0a, 0x0b, 0x0c,
        ];
        let info: [u8; 10] = [0xf0, 0xf1, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8, 0xf9];
        let mut okm = [0u8; 42];
        hkdf_sha256(&ikm, Some(&salt), &info, &mut okm).unwrap();
        let expected = [
            0x3c, 0xb2, 0x5f, 0x25, 0xfa, 0xac, 0xd5, 0x7a, 0x90, 0x43, 0x4f, 0x64, 0xd0, 0x36,
            0x2f, 0x2a, 0x2d, 0x2d, 0x0a, 0x90, 0xcf, 0x1a, 0x5a, 0x4c, 0x5d, 0xb0, 0x2d, 0x56,
            0xec, 0xc4, 0xc5, 0xbf, 0x34, 0x00, 0x72, 0x08, 0xd5, 0xb8, 0x87, 0x18, 0x58, 0x65,
        ];
        assert_eq!(okm, expected);
    }

    /// RFC 5869 Test Case 3 (SHA-256): empty salt and info, IKM=0x0b*22, L=42.
    #[test]
    fn hkdf_matches_rfc5869_test_case_3() {
        let ikm = [0x0bu8; 22];
        let mut okm = [0u8; 42];
        hkdf_sha256(&ikm, None, &[], &mut okm).unwrap();
        let expected = [
            0x8d, 0xa4, 0xe7, 0x75, 0xa5, 0x63, 0xc1, 0x8f, 0x71, 0x5f, 0x80, 0x2a, 0x06, 0x3c,
            0x5a, 0x31, 0xb8, 0xa1, 0x1f, 0x5c, 0x5e, 0xe1, 0x87, 0x9e, 0xc3, 0x45, 0x4e, 0x5f,
            0x3c, 0x73, 0x8d, 0x2d, 0x9d, 0x20, 0x13, 0x95, 0xfa, 0xa4, 0xb6, 0x1a, 0x96, 0xc8,
        ];
        assert_eq!(okm, expected);
    }

    #[test]
    fn file_key_rejects_wrong_length() {
        assert_eq!(
            FileKey::from_bytes(&[0u8; 31]).unwrap_err(),
            CryptoError::WrongKeyLength
        );
        assert!(FileKey::from_bytes(&[0u8; 32]).is_ok());
    }

    #[test]
    fn record_key_is_deterministic_and_epoch_separated() {
        let fk = FileKey::from_bytes(&[7u8; 32]).unwrap();
        let k1a = fk.derive_record_key(1).unwrap();
        let k1b = fk.derive_record_key(1).unwrap();
        let k2 = fk.derive_record_key(2).unwrap();
        assert_eq!(k1a.as_bytes(), k1b.as_bytes());
        // Different epochs must produce different keys (domain separation).
        assert_ne!(k1a.as_bytes(), k2.as_bytes());
        assert_eq!(k1a.as_bytes().len(), RECORD_KEY_LEN);
    }

    #[test]
    fn debug_never_leaks_key_material() {
        let fk = FileKey::from_bytes(&[0xab; 32]).unwrap();
        let rk = fk.derive_record_key(0).unwrap();
        let fk_text = format!("{fk:?}");
        let rk_text = format!("{rk:?}");
        assert!(fk_text.contains("redacted"));
        assert!(rk_text.contains("redacted"));
        // Neither the raw key bytes nor the hex of 0xab may appear.
        // Neither the raw key bytes nor their hex may appear.
        assert!(!fk_text.contains("171"));
        assert!(!fk_text.contains("abab"));
        assert!(!rk_text.contains(&format!("{:02x}", rk.as_bytes()[0])));
    }

    #[test]
    fn different_file_keys_give_different_record_keys() {
        let a = FileKey::from_bytes(&[0x11; 32]).unwrap();
        let b = FileKey::from_bytes(&[0x22; 32]).unwrap();
        assert_ne!(
            a.derive_record_key(0).unwrap().as_bytes(),
            b.derive_record_key(0).unwrap().as_bytes()
        );
    }
}
