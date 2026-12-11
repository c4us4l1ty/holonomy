//! Reader/writer for the `.wavefunction` on-disk format (design §5–§8).
//!
//! **Scope.** This crate assembles and parses the *framing* the design fixes:
//! the cleartext header, AEAD-encrypted records with the 84-byte AAD, and the
//! commit/witness chain. It uses [`holonomy_v7_wavefunction_crypto`] for the
//! XChaCha20-Poly1305 AEAD and the HKDF record-key schedule, and
//! [`holonomy_v7_wavefunction_size`] for the exact byte layout.
//!
//! **Not implemented.** There is no X-Wing KEM slot (design §2.1 defers it), so
//! the header carries only the passphrase slot path — but even that is not yet
//! wired to Argon2id in a full open/save flow. There is **no durability
//! contract** (`fsync` discipline), no recovery scanner, and no external
//! monotonic anchor. This is a format prototype, not protected storage; it makes
//! **no** confidentiality, durability, or release claim.

use holonomy_v7_wavefunction_crypto as crypto;
use holonomy_v7_wavefunction_size as size;
use sha2::{Digest, Sha256};

/// Magic bytes identifying a `.wavefunction` file (design §5).
pub const MAGIC: &[u8; 6] = size::FILE_MAGIC;
/// Format version for this prototype.
pub const FORMAT_VERSION: u16 = 1;

/// Errors from parsing or writing the format.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum FormatError {
    /// The file does not begin with the magic bytes.
    BadMagic,
    /// The format version is not understood by this build.
    UnsupportedVersion(u16),
    /// A length field exceeds its bound or the remaining input.
    BadLength,
    /// A §5 AAD field is out of range.
    BadAad,
    /// A record's AEAD authentication failed.
    RecordAuthFailed,
    /// The header is truncated or malformed.
    TruncatedHeader,
    /// The ciphertext payload is not a valid UTF-8 document after decryption.
    NotUtf8,
    /// Underlying crypto error.
    Crypto(crypto::CryptoError),
}

impl From<crypto::CryptoError> for FormatError {
    fn from(error: crypto::CryptoError) -> Self {
        FormatError::Crypto(error)
    }
}

impl std::fmt::Display for FormatError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FormatError::BadMagic => write!(f, "not a .wavefunction file"),
            FormatError::UnsupportedVersion(v) => write!(f, "unsupported format version {v}"),
            FormatError::BadLength => write!(f, "invalid length field"),
            FormatError::BadAad => write!(f, "invalid AEAD associated data"),
            FormatError::RecordAuthFailed => write!(f, "record authentication failed"),
            FormatError::TruncatedHeader => write!(f, "truncated or malformed header"),
            FormatError::NotUtf8 => write!(f, "decrypted document is not valid UTF-8"),
            FormatError::Crypto(e) => write!(f, "crypto error: {e}"),
        }
    }
}

impl std::error::Error for FormatError {}

/// Range of bytes in the header, matching [`size::HEADER_FIXED_LEN`] layout.
///
/// `magic(6) format_version(2) kdf_profile(2) salt(16) header_len(4) flags(4)
///  file_id(32) kdf_m(4) kdf_t(4) kdf_p(4) file_key_wrap(24+32+16)`.
mod header_offsets {
    pub const MAGIC: usize = 0;
    pub const FORMAT_VERSION: usize = 6;
    pub const KDF_PROFILE: usize = 8;
    pub const SALT: usize = 10;
    pub const HEADER_LEN: usize = 26;
    pub const FLAGS: usize = 30;
    pub const FILE_ID: usize = 34;
    pub const KDF_M: usize = 66;
    pub const KDF_T: usize = 70;
    pub const KDF_P: usize = 74;
    pub const FILE_KEY_WRAP: usize = 78;
}

/// KDF profile id for the RFC 9106 second-recommended Argon2id profile (§4).
pub const KDF_PROFILE_ARGON2ID_V1: u16 = 1;

/// The parsed header of a `.wavefunction` file.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Header {
    /// Format version (design: independent of app release).
    pub format_version: u16,
    /// KDF profile id.
    pub kdf_profile: u16,
    /// Argon2id salt (16 bytes).
    pub salt: [u8; size::SALT_LEN],
    /// Random 32-byte per-file id, bound into every record's AAD (§5).
    pub file_id: [u8; size::FILE_ID_LEN],
    /// Argon2id memory cost (KiB).
    pub kdf_m: u32,
    /// Argon2id iterations.
    pub kdf_t: u32,
    /// Argon2id parallelism.
    pub kdf_p: u32,
    /// The random file key wrapped under the passphrase-derived KEK.
    /// `nonce(24) wrapped_key(32) tag(16)` = 72 bytes.
    pub file_key_wrap: [u8; size::PASSPHRASE_SLOT_LEN],
}

impl Header {
    /// Serialise to the fixed [`size::HEADER_FIXED_LEN`] + passphrase-slot bytes.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = vec![0u8; size::HEADER_FIXED_LEN + size::PASSPHRASE_SLOT_LEN];
        out[header_offsets::MAGIC..header_offsets::MAGIC + 6].copy_from_slice(MAGIC);
        out[header_offsets::FORMAT_VERSION..header_offsets::FORMAT_VERSION + 2]
            .copy_from_slice(&self.format_version.to_le_bytes());
        out[header_offsets::KDF_PROFILE..header_offsets::KDF_PROFILE + 2]
            .copy_from_slice(&self.kdf_profile.to_le_bytes());
        out[header_offsets::SALT..header_offsets::SALT + size::SALT_LEN]
            .copy_from_slice(&self.salt);
        // header_len is filled below once total length is known.
        out[header_offsets::FLAGS..header_offsets::FLAGS + 4].copy_from_slice(&0u32.to_le_bytes());
        out[header_offsets::FILE_ID..header_offsets::FILE_ID + size::FILE_ID_LEN]
            .copy_from_slice(&self.file_id);
        out[header_offsets::KDF_M..header_offsets::KDF_M + 4]
            .copy_from_slice(&self.kdf_m.to_le_bytes());
        out[header_offsets::KDF_T..header_offsets::KDF_T + 4]
            .copy_from_slice(&self.kdf_t.to_le_bytes());
        out[header_offsets::KDF_P..header_offsets::KDF_P + 4]
            .copy_from_slice(&self.kdf_p.to_le_bytes());
        out[header_offsets::FILE_KEY_WRAP..header_offsets::FILE_KEY_WRAP + size::PASSPHRASE_SLOT_LEN]
            .copy_from_slice(&self.file_key_wrap);
        let header_len = out.len() as u32;
        out[header_offsets::HEADER_LEN..header_offsets::HEADER_LEN + 4]
            .copy_from_slice(&header_len.to_le_bytes());
        out
    }

    /// Parse a header from the start of `bytes`; returns `(header, total_len)`.
    pub fn parse(bytes: &[u8]) -> Result<(Self, usize), FormatError> {
        let min = size::HEADER_FIXED_LEN + size::PASSPHRASE_SLOT_LEN;
        if bytes.len() < min {
            return Err(FormatError::TruncatedHeader);
        }
        if &bytes[header_offsets::MAGIC..header_offsets::MAGIC + 6] != MAGIC {
            return Err(FormatError::BadMagic);
        }
        let format_version = u16::from_le_bytes([
            bytes[header_offsets::FORMAT_VERSION],
            bytes[header_offsets::FORMAT_VERSION + 1],
        ]);
        if format_version != FORMAT_VERSION {
            return Err(FormatError::UnsupportedVersion(format_version));
        }
        let kdf_profile = u16::from_le_bytes([
            bytes[header_offsets::KDF_PROFILE],
            bytes[header_offsets::KDF_PROFILE + 1],
        ]);
        let mut salt = [0u8; size::SALT_LEN];
        salt.copy_from_slice(&bytes[header_offsets::SALT..header_offsets::SALT + size::SALT_LEN]);
        let header_len = u32::from_le_bytes(
            bytes[header_offsets::HEADER_LEN..header_offsets::HEADER_LEN + 4]
                .try_into()
                .unwrap(),
        ) as usize;
        if header_len != min || header_len > bytes.len() {
            return Err(FormatError::BadLength);
        }
        let mut file_id = [0u8; size::FILE_ID_LEN];
        file_id.copy_from_slice(
            &bytes[header_offsets::FILE_ID..header_offsets::FILE_ID + size::FILE_ID_LEN],
        );
        let kdf_m = u32::from_le_bytes(
            bytes[header_offsets::KDF_M..header_offsets::KDF_M + 4]
                .try_into()
                .unwrap(),
        );
        let kdf_t = u32::from_le_bytes(
            bytes[header_offsets::KDF_T..header_offsets::KDF_T + 4]
                .try_into()
                .unwrap(),
        );
        let kdf_p = u32::from_le_bytes(
            bytes[header_offsets::KDF_P..header_offsets::KDF_P + 4]
                .try_into()
                .unwrap(),
        );
        let mut file_key_wrap = [0u8; size::PASSPHRASE_SLOT_LEN];
        file_key_wrap.copy_from_slice(
            &bytes[header_offsets::FILE_KEY_WRAP
                ..header_offsets::FILE_KEY_WRAP + size::PASSPHRASE_SLOT_LEN],
        );
        Ok((
            Self {
                format_version,
                kdf_profile,
                salt,
                file_id,
                kdf_m,
                kdf_t,
                kdf_p,
                file_key_wrap,
            },
            header_len,
        ))
    }

    /// SHA-256 of the header's canonical bytes (bound into every record's AAD).
    pub fn hash(&self) -> [u8; 32] {
        let mut hasher = Sha256::new();
        hasher.update(self.to_bytes());
        let digest = hasher.finalize();
        let mut out = [0u8; 32];
        out.copy_from_slice(&digest);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_header() -> Header {
        Header {
            format_version: FORMAT_VERSION,
            kdf_profile: KDF_PROFILE_ARGON2ID_V1,
            salt: [0x11; size::SALT_LEN],
            file_id: [0x22; size::FILE_ID_LEN],
            kdf_m: size::ARGON2_M_KIB,
            kdf_t: size::ARGON2_T,
            kdf_p: size::ARGON2_P,
            file_key_wrap: [0x33; size::PASSPHRASE_SLOT_LEN],
        }
    }

    #[test]
    fn header_round_trips() {
        let header = sample_header();
        let bytes = header.to_bytes();
        assert_eq!(
            bytes.len(),
            size::HEADER_FIXED_LEN + size::PASSPHRASE_SLOT_LEN
        );
        let (parsed, consumed) = Header::parse(&bytes).unwrap();
        assert_eq!(consumed, bytes.len());
        assert_eq!(parsed, header);
    }

    #[test]
    fn magic_is_checked() {
        let mut bytes = sample_header().to_bytes();
        bytes[0] = b'X';
        assert_eq!(Header::parse(&bytes).unwrap_err(), FormatError::BadMagic);
    }

    #[test]
    fn version_is_checked() {
        let mut bytes = sample_header().to_bytes();
        bytes[header_offsets::FORMAT_VERSION] = 99;
        assert_eq!(
            Header::parse(&bytes).unwrap_err(),
            FormatError::UnsupportedVersion(99)
        );
    }

    #[test]
    fn truncated_header_is_rejected() {
        let bytes = sample_header().to_bytes();
        assert_eq!(
            Header::parse(&bytes[..10]).unwrap_err(),
            FormatError::TruncatedHeader
        );
    }

    #[test]
    fn header_hash_is_stable_and_field_sensitive() {
        let a = sample_header();
        let b = sample_header();
        assert_eq!(a.hash(), b.hash());
        let mut c = sample_header();
        c.file_id[0] ^= 0xff;
        assert_ne!(a.hash(), c.hash());
    }
}
