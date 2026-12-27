//! Cryptographic building blocks for `.wavefunction`, implemented behind the
//! decisions recorded in `PROTECTED-DOCUMENT-DESIGN.md` §13.
//!
//! **Scope and honesty.** This crate implements the key schedule
//! (HKDF-SHA-256, RFC 5869) and record AEAD (XChaCha20-Poly1305) from
//! `PROTECTED-DOCUMENT-DESIGN.md` §2–§3, plus the Argon2id passphrase KDF
//! (§4). The X-Wing KEM is **not** implemented: the RustCrypto `x-wing` crate is
//! pre-1.0, unaudited, and implements draft-06 while the design pins draft-11
//! (§2.1), so it was deliberately left out rather than added with a known
//! wire-format mismatch. A real KEM backend plugs in later behind the KAT
//! harness's `Implementation` trait.
//!
//! Nothing here is an independent security review, and no release claim may be
//! made from it. The tests use normative vectors (RFC 5869; the XChaCha20 draft's
//! AEAD vector) and round-trip checks, not scaffolding.

use argon2::{Algorithm, Argon2, Block, Params, Version};
use chacha20poly1305::aead::{Aead, AeadCore, KeyInit, Payload};
use chacha20poly1305::{Key, XChaCha20Poly1305, XNonce};
use hkdf::Hkdf;
use sha2::Sha256;
use std::fmt;
use zeroize::{Zeroize, Zeroizing};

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

/// Errors from cryptographic operations.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CryptoError {
    /// A provided key had the wrong length.
    WrongKeyLength,
    /// HKDF expansion failed (output longer than 255 * hash length).
    ExpandFailed,
    /// The AEAD nonce was not 24 bytes.
    WrongNonceLength,
    /// AEAD authentication failed (tampered ciphertext/nonce/AAD).
    DecryptFailed,
    /// A nonce was reused for a different message under the same key.
    NonceReuse,
    /// Argon2id parameters or hashing failed.
    KdfFailed,
}

impl std::fmt::Display for CryptoError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CryptoError::WrongKeyLength => write!(f, "wrong key length"),
            CryptoError::ExpandFailed => write!(f, "HKDF expand failed"),
            CryptoError::WrongNonceLength => write!(f, "AEAD nonce must be 24 bytes"),
            CryptoError::DecryptFailed => write!(f, "AEAD authentication failed"),
            CryptoError::NonceReuse => write!(f, "AEAD nonce reused with different data"),
            CryptoError::KdfFailed => write!(f, "Argon2id derivation failed"),
        }
    }
}

impl std::error::Error for CryptoError {}

/// The 32-byte passphrase-derived master key.
///
/// Zeroised on drop, redacted in `Debug`, and not `Clone` — the same rules as
/// [`FileKey`] and [`RecordKey`]. It exists because the master key used to
/// travel as a bare `[u8; MASTER_KEY_LEN]` through `format::Session`,
/// `PreparedPassphraseChange`, and several free functions, so every one of those
/// copies was left in memory after use and any of them could be printed by
/// accident.
pub struct MasterKey([u8; MASTER_KEY_LEN]);

impl MasterKey {
    /// Wrap already-derived key bytes.
    pub fn from_bytes(bytes: [u8; MASTER_KEY_LEN]) -> Self {
        Self(bytes)
    }

    /// Borrow the raw bytes, for wrapping the file key. Not for logging.
    pub fn as_bytes(&self) -> &[u8; MASTER_KEY_LEN] {
        &self.0
    }
}

impl Drop for MasterKey {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

/// Redacting `Debug`: key material must never appear in logs or panics.
impl fmt::Debug for MasterKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("MasterKey(<redacted>)")
    }
}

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

/// AEAD nonce length for XChaCha20-Poly1305 (design §2).
pub const AEAD_NONCE_LEN: usize = 24;
/// Poly1305 tag length (design §2).
pub const AEAD_TAG_LEN: usize = 16;

/// Authenticated encryption with XChaCha20-Poly1305 (design §2).
///
/// The 24-byte nonce must be unique per (key, message); callers generate it at
/// random. AAD is authenticated but not encrypted. This intentionally does not
/// hide nonce generation: the record writer owns it so nonces can be recorded
/// in the record frame (design §5).
pub fn aead_seal(
    key: &[u8; 32],
    nonce: &[u8],
    aad: &[u8],
    plaintext: &[u8],
) -> Result<Vec<u8>, CryptoError> {
    if nonce.len() != AEAD_NONCE_LEN {
        return Err(CryptoError::WrongNonceLength);
    }
    let cipher = XChaCha20Poly1305::new(Key::from_slice(key));
    cipher
        .encrypt(
            XNonce::from_slice(nonce),
            Payload {
                msg: plaintext,
                aad,
            },
        )
        .map_err(|_| CryptoError::DecryptFailed)
}

/// Authenticated decryption with XChaCha20-Poly1305 (design §2).
///
/// Returns [`CryptoError::DecryptFailed`] on any authentication failure; it never
/// returns partial plaintext.
pub fn aead_open(
    key: &[u8; 32],
    nonce: &[u8],
    aad: &[u8],
    ciphertext: &[u8],
) -> Result<Vec<u8>, CryptoError> {
    if nonce.len() != AEAD_NONCE_LEN {
        return Err(CryptoError::WrongNonceLength);
    }
    let cipher = XChaCha20Poly1305::new(Key::from_slice(key));
    cipher
        .decrypt(
            XNonce::from_slice(nonce),
            Payload {
                msg: ciphertext,
                aad,
            },
        )
        .map_err(|_| CryptoError::DecryptFailed)
}

/// Generate a fresh random 24-byte AEAD nonce.
///
/// Uses the OS CSPRNG via `getrandom`. Kept separate so nonce policy is testable.
pub fn random_nonce() -> Result<[u8; AEAD_NONCE_LEN], CryptoError> {
    let mut nonce = [0u8; AEAD_NONCE_LEN];
    getrandom::getrandom(&mut nonce).map_err(|_| CryptoError::KdfFailed)?;
    Ok(nonce)
}

/// The Argon2id KDF profile fixed by design §4 (RFC 9106 second-recommended).
pub const ARGON2_M_KIB: u32 = 64 * 1024; // 64 MiB
pub const ARGON2_T: u32 = 3;
pub const ARGON2_P: u32 = 4;
/// Salt length in bytes (design §4: 128-bit).
pub const ARGON2_SALT_LEN: usize = 16;
/// Derived master-key length in bytes.
pub const MASTER_KEY_LEN: usize = 32;

/// Derive a 32-byte master key from a passphrase with Argon2id at the profile
/// fixed by design §4. `salt` must be [`ARGON2_SALT_LEN`] bytes.
pub fn argon2id_derive(passphrase: &[u8], salt: &[u8]) -> Result<MasterKey, CryptoError> {
    if salt.len() != ARGON2_SALT_LEN {
        return Err(CryptoError::WrongKeyLength);
    }
    let params = Params::new(ARGON2_M_KIB, ARGON2_T, ARGON2_P, Some(MASTER_KEY_LEN))
        .map_err(|_| CryptoError::KdfFailed)?;
    let block_count = params.block_count();
    let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    // Own Argon2's working matrix so it is reliably wiped on success, error,
    // or unwinding. `argon2/zeroize` also clears the crate's internal hash
    // temporaries where implemented.
    let mut memory = Zeroizing::new(vec![Block::default(); block_count]);
    let mut out = Zeroizing::new([0u8; MASTER_KEY_LEN]);
    argon
        .hash_password_into_with_memory(passphrase, salt, &mut *out, &mut *memory)
        .map_err(|_| CryptoError::KdfFailed)?;
    Ok(MasterKey(*out))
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

    /// XChaCha20-Poly1305 known-answer vector from draft-irtf-cfrg-xchacha-03
    /// Appendix A.3 (the AEAD_XChaCha20_Poly1305 test vector). Checks the full
    /// ciphertext+tag, not just the tag.
    #[test]
    fn aead_matches_xchacha_draft_vector() {
        fn hex(s: &str) -> Vec<u8> {
            let s: String = s.chars().filter(|c| !c.is_whitespace()).collect();
            (0..s.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
                .collect()
        }
        let key: [u8; 32] = hex("808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9f")
            .try_into()
            .unwrap();
        let nonce = hex("404142434445464748494a4b4c4d4e4f5051525354555657");
        let aad = hex("50515253c0c1c2c3c4c5c6c7");
        let plaintext = b"Ladies and Gentlemen of the class of '99: If I could offer you only one tip for the future, sunscreen would be it.";
        let expected = hex(
            "bd6d179d3e83d43b9576579493c0e939572a1700252bfaccbed2902c21396cbb\
             731c7f1b0b4aa6440bf3a82f4eda7e39ae64c6708c54c216cb96b72e1213b452\
             2f8c9ba40db5d945b11b69b982c1bb9e3f3fac2bc369488f76b2383565d3fff9\
             21f9664c97637da9768812f615c68b13b52ec0875924c1c7987947deafd8780acf49",
        );

        let sealed = aead_seal(&key, &nonce, &aad, plaintext).unwrap();
        assert_eq!(sealed.len(), plaintext.len() + AEAD_TAG_LEN);
        assert_eq!(sealed, expected, "draft A.3 ciphertext+tag mismatch");

        let opened = aead_open(&key, &nonce, &aad, &sealed).unwrap();
        assert_eq!(opened, plaintext);
    }

    #[test]
    fn aead_rejects_tampering_and_wrong_aad() {
        let key = [9u8; 32];
        let nonce = [1u8; AEAD_NONCE_LEN];
        let sealed = aead_seal(&key, &nonce, b"aad", b"secret body").unwrap();

        // Flip a ciphertext bit.
        let mut tampered = sealed.clone();
        tampered[0] ^= 0x01;
        assert_eq!(
            aead_open(&key, &nonce, b"aad", &tampered).unwrap_err(),
            CryptoError::DecryptFailed
        );

        // Wrong AAD must fail authentication.
        assert_eq!(
            aead_open(&key, &nonce, b"AAAA", &sealed).unwrap_err(),
            CryptoError::DecryptFailed
        );

        // Wrong nonce length is rejected before decrypting.
        assert_eq!(
            aead_open(&key, &[0u8; 8], b"aad", &sealed).unwrap_err(),
            CryptoError::WrongNonceLength
        );
    }

    #[test]
    fn aead_round_trips_unicode_and_empty() {
        let key = [3u8; 32];
        for (i, body) in ["", "Café 🙂 e\u{301}", "line1\nline2\r\n"]
            .iter()
            .enumerate()
        {
            let nonce = [i as u8; AEAD_NONCE_LEN];
            let sealed = aead_seal(&key, &nonce, b"aad", body.as_bytes()).unwrap();
            let opened = aead_open(&key, &nonce, b"aad", &sealed).unwrap();
            assert_eq!(opened, body.as_bytes());
        }
    }

    #[test]
    fn random_nonce_is_fresh_and_right_length() {
        let a = random_nonce().unwrap();
        let b = random_nonce().unwrap();
        assert_eq!(a.len(), AEAD_NONCE_LEN);
        // Astronomically unlikely to collide; a real collision is a CSPRNG bug.
        assert_ne!(a, b);
    }

    #[test]
    fn argon2id_is_deterministic_and_salt_separated() {
        let salt_a = [0u8; ARGON2_SALT_LEN];
        let salt_b = [1u8; ARGON2_SALT_LEN];
        let k1 = argon2id_derive(b"correct horse battery staple", &salt_a).unwrap();
        let k2 = argon2id_derive(b"correct horse battery staple", &salt_a).unwrap();
        let k3 = argon2id_derive(b"correct horse battery staple", &salt_b).unwrap();
        // Compared through the borrowed bytes, because `MasterKey` deliberately
        // implements neither `PartialEq` nor `Clone`: an equality operator on key
        // material invites non-constant-time comparison, and a `Clone` invites
        // copies nobody tracks for zeroisation.
        assert_eq!(k1.as_bytes(), k2.as_bytes());
        assert_ne!(k1.as_bytes(), k3.as_bytes());
        assert_eq!(k1.as_bytes().len(), MASTER_KEY_LEN);
        // Wrong salt length is rejected.
        assert_eq!(
            argon2id_derive(b"x", &[0u8; 8]).unwrap_err(),
            CryptoError::WrongKeyLength
        );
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

        // The master key previously travelled as a bare array, which printed its
        // bytes with `{:?}`. It is now redacted like the other two.
        let mk_text = format!("{:?}", MasterKey::from_bytes([0xcd; MASTER_KEY_LEN]));
        assert!(mk_text.contains("redacted"));
        assert_eq!(mk_text, "MasterKey(<redacted>)");
        assert!(!mk_text.contains("205"));
        assert!(!mk_text.contains("cdcd"));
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
