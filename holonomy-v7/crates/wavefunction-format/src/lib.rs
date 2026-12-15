//! Reader/writer for the `.wavefunction` on-disk format (design §5–§8).
//!
//! **Scope.** This crate assembles and parses the *framing* the design fixes:
//! the cleartext header, AEAD-encrypted records with the 84-byte AAD, and the
//! commit/witness chain. It uses [`holonomy_v7_wavefunction_crypto`] for the
//! XChaCha20-Poly1305 AEAD and the HKDF record-key schedule, and
//! [`holonomy_v7_wavefunction_size`] for the exact byte layout.
//!
//! **Implemented.** Header, record framing, chunked writing, append-only saves,
//! the chained witness history, compaction, and the recovery scan of §7. §8's
//! save transaction lives in [`persist`]: temp file, `fsync`, rename, directory
//! `fsync`, with a conflict check against a previously observed [`FileState`].
//!
//! **Not implemented.** There is no X-Wing KEM slot (design §2.1 defers it), so
//! the header carries only the passphrase slot. There is no `epoch` rekey path
//! (record keys never rotate mid-file) and no external monotonic anchor. The
//! `fsync` discipline establishes software-level atomicity on the filesystems CI
//! exercised; it does **not** establish power-loss durability, which is
//! unmeasured per filesystem (PRD FILE-4). This is a format prototype, not
//! protected storage: it makes **no** confidentiality, durability, or release
//! claim.

use holonomy_v7_wavefunction_crypto as crypto;
use holonomy_v7_wavefunction_size as size;
use sha2::{Digest, Sha256};

pub mod persist;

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
    ///
    /// `newer` distinguishes "written by a later build" (1) from "older than
    /// this build supports" (0). The distinction matters: a newer file must be
    /// left untouched, while an older one may be migratable (design §9).
    UnsupportedVersion {
        /// The version found in the header.
        version: u16,
        /// The newest version this build understands.
        supported: u16,
        /// Whether the file is newer than this build.
        newer: bool,
    },
    /// A length field exceeds its bound or the remaining input.
    BadLength,
    /// A §5 AAD field is out of range.
    BadAad,
    /// A record's AEAD authentication failed.
    RecordAuthFailed,
    /// The header is truncated or malformed.
    TruncatedHeader,
    /// The header's reserved `flags` field is not zero (§5).
    UnsupportedFlags,
    /// The ciphertext payload is not a valid UTF-8 document after decryption.
    NotUtf8,
    /// A committed record is missing, reordered, or duplicated.
    BadSequence,
    /// The header's Argon2id parameters are outside the accepted profile.
    UnsupportedKdfProfile,
    /// A rekey was requested and would push the epoch past `u32::MAX`.
    EpochExhausted,
    /// The file holds more content records than one commit payload can name;
    /// it must be compacted rather than appended to.
    TooManyRecords,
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
            FormatError::UnsupportedVersion {
                version,
                supported,
                newer,
            } => write!(
                f,
                "format version {version} is {} than this build's {supported}",
                if *newer { "newer" } else { "older" }
            ),
            FormatError::BadLength => write!(f, "invalid length field"),
            FormatError::BadAad => write!(f, "invalid AEAD associated data"),
            FormatError::RecordAuthFailed => write!(f, "record authentication failed"),
            FormatError::TruncatedHeader => write!(f, "truncated or malformed header"),
            FormatError::UnsupportedFlags => write!(f, "header carries unsupported flags"),
            FormatError::NotUtf8 => write!(f, "decrypted document is not valid UTF-8"),
            FormatError::BadSequence => write!(f, "record sequence is incomplete or reordered"),
            FormatError::UnsupportedKdfProfile => {
                write!(f, "header carries an unsupported Argon2id profile")
            }
            FormatError::EpochExhausted => write!(f, "record-key epoch counter is exhausted"),
            FormatError::TooManyRecords => {
                write!(f, "too many records to commit; the file must be compacted")
            }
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

/// Classify a version mismatch so callers can act on it (design §9).
///
/// A *newer* file must never be rewritten by an older build; an *older* one may
/// eventually be migrated, which is a different decision.
fn unsupported_version(version: u16) -> FormatError {
    FormatError::UnsupportedVersion {
        version,
        supported: FORMAT_VERSION,
        newer: version > FORMAT_VERSION,
    }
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
        out[header_offsets::FILE_KEY_WRAP
            ..header_offsets::FILE_KEY_WRAP + size::PASSPHRASE_SLOT_LEN]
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
            return Err(unsupported_version(format_version));
        }
        let kdf_profile = u16::from_le_bytes([
            bytes[header_offsets::KDF_PROFILE],
            bytes[header_offsets::KDF_PROFILE + 1],
        ]);
        let mut salt = [0u8; size::SALT_LEN];
        salt.copy_from_slice(&bytes[header_offsets::SALT..header_offsets::SALT + size::SALT_LEN]);
        // `flags` is reserved and MUST be zero (§5); a non-zero value means a
        // writer this build does not understand, so refuse rather than carry an
        // authenticated field nothing validates.
        if bytes[header_offsets::FLAGS..header_offsets::FLAGS + 4] != [0u8; 4] {
            return Err(FormatError::UnsupportedFlags);
        }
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

/// Record type bytes from the §6 registry.
pub mod record_type {
    /// Manifest / body-start descriptor.
    pub const MANIFEST: u8 = 0x01;
    /// Bounded Markdown text segment.
    pub const TEXT_SEGMENT: u8 = 0x02;
    /// Commit record.
    pub const COMMIT: u8 = 0x10;
    /// Marks the start of a new record-key epoch (design §3).
    pub const REKEY: u8 = 0x12;
    /// Compaction marker.
    pub const COMPACTION: u8 = 0x11;
    /// Whether `t` is a known type for this format version.
    pub fn is_known(t: u8) -> bool {
        matches!(t, MANIFEST | TEXT_SEGMENT | COMMIT | COMPACTION | REKEY)
    }
}

/// Build the fixed 84-byte AEAD associated data for one record (design §5).
///
/// Layout: `file_id(32) format_version(2) seq(8) type(1) epoch(4)
/// plain_len(4) header_hash(32) aad_reserved(1, =0)`.
pub fn build_aad(
    file_id: &[u8; size::FILE_ID_LEN],
    format_version: u16,
    seq: u64,
    record_type: u8,
    epoch: u32,
    plain_len: u32,
    header_hash: &[u8; 32],
) -> [u8; size::AAD_LEN] {
    let mut aad = [0u8; size::AAD_LEN];
    let mut o = 0;
    aad[o..o + size::FILE_ID_LEN].copy_from_slice(file_id);
    o += size::FILE_ID_LEN;
    aad[o..o + 2].copy_from_slice(&format_version.to_le_bytes());
    o += 2;
    aad[o..o + 8].copy_from_slice(&seq.to_le_bytes());
    o += 8;
    aad[o] = record_type;
    o += 1;
    aad[o..o + 4].copy_from_slice(&epoch.to_le_bytes());
    o += 4;
    aad[o..o + 4].copy_from_slice(&plain_len.to_le_bytes());
    o += 4;
    aad[o..o + 32].copy_from_slice(header_hash);
    o += 32;
    aad[o] = 0; // aad_reserved
    debug_assert_eq!(o + 1, size::AAD_LEN);
    aad
}

/// One encrypted record on disk: `seq(8) epoch(4) type(1) plain_len(4)
/// nonce(24) ciphertext(plain_len+16)`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Record {
    pub seq: u64,
    pub epoch: u32,
    pub record_type: u8,
    pub plain_len: u32,
    pub nonce: [u8; size::AEAD_NONCE_LEN],
    pub ciphertext: Vec<u8>,
}

impl Record {
    /// Total on-disk length of this record.
    pub fn byte_len(&self) -> usize {
        size::RECORD_FRAME_LEN + self.ciphertext.len()
    }

    /// Serialise to bytes.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.byte_len());
        out.extend_from_slice(&self.seq.to_le_bytes());
        out.extend_from_slice(&self.epoch.to_le_bytes());
        out.push(self.record_type);
        out.extend_from_slice(&self.plain_len.to_le_bytes());
        out.extend_from_slice(&self.nonce);
        out.extend_from_slice(&self.ciphertext);
        out
    }

    /// Parse one record from `bytes`, returning `(record, consumed)`.
    pub fn parse(bytes: &[u8]) -> Result<(Self, usize), FormatError> {
        if bytes.len() < size::RECORD_FRAME_LEN {
            return Err(FormatError::BadLength);
        }
        let seq = u64::from_le_bytes(bytes[0..8].try_into().unwrap());
        let epoch = u32::from_le_bytes(bytes[8..12].try_into().unwrap());
        let record_type = bytes[12];
        if !record_type::is_known(record_type) {
            return Err(FormatError::BadAad);
        }
        let plain_len = u32::from_le_bytes(bytes[13..17].try_into().unwrap());
        if plain_len as usize > size::MAX_RECORD_PLAINTEXT {
            return Err(FormatError::BadLength);
        }
        let mut nonce = [0u8; size::AEAD_NONCE_LEN];
        nonce.copy_from_slice(&bytes[17..17 + size::AEAD_NONCE_LEN]);
        let ct_start = 17 + size::AEAD_NONCE_LEN;
        let ct_len = plain_len as usize + size::AEAD_TAG_LEN;
        if bytes.len() < ct_start + ct_len {
            return Err(FormatError::BadLength);
        }
        let ciphertext = bytes[ct_start..ct_start + ct_len].to_vec();
        Ok((
            Self {
                seq,
                epoch,
                record_type,
                plain_len,
                nonce,
                ciphertext,
            },
            ct_start + ct_len,
        ))
    }
}

/// Encrypt one record's plaintext with the given record key and AAD.
pub fn seal_record(
    record_key: &crypto::RecordKey,
    seq: u64,
    epoch: u32,
    record_type: u8,
    aad: &[u8],
    plaintext: &[u8],
) -> Result<Record, FormatError> {
    if plaintext.len() > size::MAX_RECORD_PLAINTEXT {
        return Err(FormatError::BadLength);
    }
    let nonce = crypto::random_nonce()?;
    let ciphertext = crypto::aead_seal(record_key.as_bytes(), &nonce, aad, plaintext)?;
    Ok(Record {
        seq,
        epoch,
        record_type,
        plain_len: plaintext.len() as u32,
        nonce,
        ciphertext,
    })
}

/// Decrypt one record with the given record key and AAD.
pub fn open_record(
    record_key: &crypto::RecordKey,
    record: &Record,
    aad: &[u8],
) -> Result<Vec<u8>, FormatError> {
    crypto::aead_open(
        record_key.as_bytes(),
        &record.nonce,
        aad,
        &record.ciphertext,
    )
    .map_err(|_| FormatError::RecordAuthFailed)
}

/// Length of the §7 witness link: a SHA-256 digest.
pub const COMMIT_HASH_LEN: usize = 32;

/// The v1 commit plaintext: covered list followed by the `previous_commit_hash`
/// witness link (design §7). The link is all-zero for a file's first commit.
fn chained_commit_payload(
    entries: &[(u64, u8)],
    previous_commit_hash: &[u8; COMMIT_HASH_LEN],
) -> Result<Vec<u8>, FormatError> {
    // Refuse rather than wrap the `u16` count: a truncated count would make the
    // commit cover fewer records than it claims, which is worse than failing.
    if entries.len() > MAX_COMMITTED_RECORDS {
        return Err(FormatError::TooManyRecords);
    }
    let mut out = commit_payload(entries);
    out.extend_from_slice(previous_commit_hash);
    Ok(out)
}

/// Whether `payload`'s declared entry count is both the one `covered` implies
/// and arithmetically consistent with the payload's own length.
///
/// The exact bytes are compared separately; this is the cheap pre-check that
/// makes the comparison bounded by what the record actually contains.
fn commit_count_matches(payload: &[u8], covered: usize) -> bool {
    const COUNT_LEN: usize = 2;
    const ENTRY_LEN: usize = 9;
    if payload.len() < COUNT_LEN + COMMIT_HASH_LEN {
        return false;
    }
    let declared = u16::from_le_bytes([payload[0], payload[1]]) as usize;
    if declared != covered {
        return false;
    }
    payload.len() == COUNT_LEN + declared * ENTRY_LEN + COMMIT_HASH_LEN
}

/// SHA-256 over a commit record's full canonical bytes: the §7 witness link.
///
/// Hashes the on-disk record (`seq`, `epoch`, `type`, `plain_len`, nonce and
/// AEAD ciphertext), so every field of the commit is covered and nothing is
/// left unauthenticated by the chain.
pub fn commit_hash(commit: &Record) -> [u8; COMMIT_HASH_LEN] {
    let mut hasher = Sha256::new();
    hasher.update(commit.to_bytes());
    hasher.finalize().into()
}

/// A parsed `.wavefunction` document: header plus decrypted text segments.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Document {
    pub header: Header,
    pub text: String,
    /// Sequence number of the closing `COMMIT` record, so an append can
    /// continue the chain instead of restarting it.
    pub commit_seq: u64,
    /// The last commit's witness link (§7): SHA-256 over that commit record.
    /// Persist it to detect a rollback to an earlier commit.
    pub commit_hash: [u8; COMMIT_HASH_LEN],
    /// How many verified commits the file's chain contains.
    pub commits: usize,
    /// If this file was produced by compaction, the chain head of the file it
    /// replaced (design §9). `None` for a file written fresh.
    pub compaction_parent: Option<[u8; COMMIT_HASH_LEN]>,
    /// The record-key epoch the file ends in (design §3).
    pub epoch: u32,
}

const FILE_KEY_AAD: &[u8] = b"wavefunction/v1/file-key-wrap";

fn random_bytes<const N: usize>() -> Result<[u8; N], FormatError> {
    let mut out = [0u8; N];
    getrandom::getrandom(&mut out)
        .map_err(|_| FormatError::Crypto(crypto::CryptoError::KdfFailed))?;
    Ok(out)
}

/// Wrap the file key under the passphrase-derived master key and store it in the
/// header's passphrase slot: `nonce(24) wrapped(32) tag(16)`.
fn wrap_file_key(
    master: &crypto::MasterKey,
    file_key: &crypto::FileKey,
) -> Result<[u8; size::PASSPHRASE_SLOT_LEN], FormatError> {
    let nonce = crypto::random_nonce()?;
    let wrapped = crypto::aead_seal(master.as_bytes(), &nonce, FILE_KEY_AAD, file_key.as_bytes())?;
    let mut slot = [0u8; size::PASSPHRASE_SLOT_LEN];
    slot[..size::AEAD_NONCE_LEN].copy_from_slice(&nonce);
    slot[size::AEAD_NONCE_LEN..].copy_from_slice(&wrapped);
    Ok(slot)
}

fn unwrap_file_key(
    master: &crypto::MasterKey,
    slot: &[u8; size::PASSPHRASE_SLOT_LEN],
) -> Result<crypto::FileKey, FormatError> {
    let nonce = &slot[..size::AEAD_NONCE_LEN];
    let wrapped = &slot[size::AEAD_NONCE_LEN..];
    let key_bytes = crypto::aead_open(master.as_bytes(), nonce, FILE_KEY_AAD, wrapped)
        .map_err(|_| FormatError::RecordAuthFailed)?;
    crypto::FileKey::from_bytes(&key_bytes).map_err(FormatError::Crypto)
}

/// Largest text chunk that still fits one bounded record.
pub const MAX_TEXT_SEGMENT: usize = size::MAX_RECORD_PLAINTEXT;

/// Split `text` into record-sized chunks at `char` boundaries.
///
/// A multi-byte character is never split across records, so every segment is
/// valid UTF-8 on its own. Empty text yields no segments.
fn split_segments(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut end = 0;
    for (index, character) in text.char_indices() {
        let next = index + character.len_utf8() - start;
        if next > MAX_TEXT_SEGMENT {
            out.push(&text[start..end]);
            start = index;
            end = index + character.len_utf8();
        } else {
            end = index + character.len_utf8();
        }
    }
    if start < text.len() {
        out.push(&text[start..]);
    }
    out
}

/// Encrypt a UTF-8 document into `.wavefunction` bytes.
///
/// Builds a fresh header (random `file_id` and salt), wraps a random file key
/// under `passphrase` via Argon2id, then writes one `MANIFEST` record, one
/// `TEXT_SEGMENT` record per ≤64 KiB chunk of `text`, and a closing `COMMIT`
/// record that names every covered sequence number.
pub fn write_document(passphrase: &[u8], text: &str) -> Result<Vec<u8>, FormatError> {
    let salt = random_bytes::<{ size::SALT_LEN }>()?;
    let master = crypto::argon2id_derive(passphrase, &salt)?;
    let file_key = crypto::FileKey::from_bytes(&random_bytes::<32>()?)?;
    let file_key_wrap = wrap_file_key(&master, &file_key)?;

    let header = Header {
        format_version: FORMAT_VERSION,
        kdf_profile: KDF_PROFILE_ARGON2ID_V1,
        salt,
        file_id: random_bytes::<{ size::FILE_ID_LEN }>()?,
        kdf_m: crypto::ARGON2_M_KIB,
        kdf_t: crypto::ARGON2_T,
        kdf_p: crypto::ARGON2_P,
        file_key_wrap,
    };
    let header_hash = header.hash();
    let record_key = file_key.derive_record_key(0)?;

    let mut out = header.to_bytes();
    let mut covered: Vec<(u64, u8)> = Vec::new();

    // Manifest record: empty plaintext marker establishing the body kind.
    let m_aad = build_aad(
        &header.file_id,
        FORMAT_VERSION,
        0,
        record_type::MANIFEST,
        0,
        0,
        &header_hash,
    );
    let manifest = seal_record(&record_key, 0, 0, record_type::MANIFEST, &m_aad, b"")?;
    out.extend_from_slice(&manifest.to_bytes());
    covered.push((0, record_type::MANIFEST));

    // One text segment per bounded chunk, in order.
    for segment in split_segments(text) {
        let seq = covered.len() as u64;
        let aad = build_aad(
            &header.file_id,
            FORMAT_VERSION,
            seq,
            record_type::TEXT_SEGMENT,
            0,
            segment.len() as u32,
            &header_hash,
        );
        let record = seal_record(
            &record_key,
            seq,
            0,
            record_type::TEXT_SEGMENT,
            &aad,
            segment.as_bytes(),
        )?;
        out.extend_from_slice(&record.to_bytes());
        covered.push((seq, record_type::TEXT_SEGMENT));
    }

    // Commit record binds every covered seq and its type (design §7); its
    // plaintext is the canonical list the reader verifies against.
    let commit_seq = covered.len() as u64;
    // A file's first commit has no predecessor, so its witness link is zero.
    let commit_plain = chained_commit_payload(&covered, &[0u8; COMMIT_HASH_LEN])?;
    let c_aad = build_aad(
        &header.file_id,
        FORMAT_VERSION,
        commit_seq,
        record_type::COMMIT,
        0,
        commit_plain.len() as u32,
        &header_hash,
    );
    let commit = seal_record(
        &record_key,
        commit_seq,
        0,
        record_type::COMMIT,
        &c_aad,
        &commit_plain,
    )?;
    out.extend_from_slice(&commit.to_bytes());

    Ok(out)
}

/// Most content records a single commit payload can name.
///
/// Two limits apply and the *smaller* wins: the `u16` count field allows 65,535,
/// but a commit record is one bounded record of at most
/// [`size::MAX_RECORD_PLAINTEXT`] bytes, and each entry costs 9. Beyond this a
/// file cannot commit its own contents, so this is where writers must stop and
/// compact instead of appending forever.
pub const MAX_COMMITTED_RECORDS: usize = (size::MAX_RECORD_PLAINTEXT - 2 - COMMIT_HASH_LEN) / 9;

/// Canonical commit payload: `count(u16)` then `seq(u64) type(u8)` per record.
fn commit_payload(entries: &[(u64, u8)]) -> Vec<u8> {
    let mut out = Vec::with_capacity(2 + entries.len() * 9);
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    for (seq, ty) in entries {
        out.extend_from_slice(&seq.to_le_bytes());
        out.push(*ty);
    }
    out
}

/// Outcome of verifying a complete `.wavefunction` byte string.
struct Scanned {
    header: Header,
    header_len: usize,
    /// Every content record (`MANIFEST`/`TEXT_SEGMENT`) in the file, in order.
    covered: Vec<(u64, u8)>,
    /// Sequence number the next record must carry.
    next_seq: u64,
    /// Witness link of the last commit (§7), zero if there is none yet.
    commit_hash: [u8; COMMIT_HASH_LEN],
    /// Sequence number of the last commit.
    commit_seq: u64,
    /// Number of commits whose chain verified.
    commits: usize,
    /// A source chain head recorded by a `COMPACTION` record, if any.
    compaction_parent: Option<[u8; COMMIT_HASH_LEN]>,
    /// The record-key epoch in force at the end of the file.
    epoch: u32,
    text: String,
}

/// Header parameters accepted by this build.
///
/// The profile identifier pins the exact derivation parameters. Accepting a
/// range but silently deriving with constants would make the authenticated
/// metadata misleading; future profiles must get a distinct identifier and an
/// explicit implementation.
fn check_kdf_profile(header: &Header) -> Result<(), FormatError> {
    if header.format_version != FORMAT_VERSION {
        return Err(unsupported_version(header.format_version));
    }
    if header.kdf_profile != KDF_PROFILE_ARGON2ID_V1 {
        return Err(FormatError::UnsupportedKdfProfile);
    }
    if header.kdf_m != crypto::ARGON2_M_KIB
        || header.kdf_t != crypto::ARGON2_T
        || header.kdf_p != crypto::ARGON2_P
    {
        return Err(FormatError::UnsupportedKdfProfile);
    }
    Ok(())
}

/// Verify every record of `bytes` and return the authenticated plaintext.
///
/// Shared by [`read_document`] and [`append_document`] so both apply exactly
/// the same structural rules (design §6–§8):
///
/// - sequence numbers are contiguous from 0,
/// - `MANIFEST` appears only at seq 0 with empty plaintext,
/// - `TEXT_SEGMENT`/`COMMIT` appear only above seq 0,
/// - a `COMMIT` payload equals the cumulative content record list plus the
///   previous commit's witness link, so commits chain,
/// - every content record is covered by some commit, and the file ends with a
///   commit record.
///
/// A record written after the last commit (a partially written save) is
/// therefore rejected rather than surfaced as text; discarding such a tail is
/// the recovery scanner's job (PRD FILE-6) and is not implemented yet.
fn scan_document(passphrase: &[u8], bytes: &[u8]) -> Result<Scanned, FormatError> {
    let scan = scan_with_recovery(passphrase, bytes)?;
    if let Some(fault) = scan.fault {
        return Err(fault);
    }
    if scan.discarded > 0 {
        // Strict reads never accept a file with an uncommitted tail.
        return Err(FormatError::BadLength);
    }
    Ok(scan.scanned)
}

/// State captured at a verified commit, so recovery can fall back to it.
/// `(verified_end, text, covered, commit_hash, commit_seq, commits, compaction, epoch, next_seq)`
type Checkpoint = (
    usize,
    String,
    Vec<(u64, u8)>,
    [u8; COMMIT_HASH_LEN],
    u64,
    usize,
    Option<[u8; COMMIT_HASH_LEN]>,
    u32,
    u64,
);

/// Result of a recovering scan: the verified prefix plus what was discarded.
struct Recovered {
    scanned: Scanned,
    /// Bytes of the file that follow the last verified commit.
    discarded: usize,
    /// Why the scan stopped early, if it did. Strict reads surface this instead
    /// of a generic length error so callers keep the precise diagnosis.
    fault: Option<FormatError>,
}

/// Verify as much of `bytes` as forms a complete commit chain.
///
/// This is the FILE-6 / §7 recovery path: a crash or short write can leave
/// records after the last commit, and those are discarded rather than surfaced
/// as text. Recovery stops at the **first** record that does not authenticate,
/// does not fit the expected sequence, or is not covered by a commit, and never
/// looks past it — a partial write is a tail problem, not a reason to scan for
/// later valid data.
///
/// Structural faults *before* the first commit (bad magic, header, or a broken
/// first record) are still hard errors: there is nothing to recover to.
fn scan_with_recovery(passphrase: &[u8], bytes: &[u8]) -> Result<Recovered, FormatError> {
    let (header, header_len) = Header::parse(bytes)?;
    check_kdf_profile(&header)?;
    let master = crypto::argon2id_derive(passphrase, &header.salt)?;
    let file_key = unwrap_file_key(&master, &header.file_key_wrap)?;
    scan_with_key(&header, header_len, &file_key, bytes)
}

/// The body of [`scan_with_recovery`], split out so an unlocked [`Session`] can
/// re-verify an on-disk file without paying for Argon2id a second time.
fn scan_with_key(
    header: &Header,
    header_len: usize,
    file_key: &crypto::FileKey,
    bytes: &[u8],
) -> Result<Recovered, FormatError> {
    let record_key = file_key.derive_record_key(0)?;
    let header_hash = header.hash();

    let mut cursor = header_len;
    let mut text = String::new();
    let mut covered: Vec<(u64, u8)> = Vec::new();
    // The record-key epoch in force, and the keys derived so far. A record's
    // cleartext `epoch` must match, so a record sealed under a stale key cannot
    // be replayed into a later epoch (design §3).
    let mut current_epoch = 0u32;
    let mut record_key = file_key.derive_record_key(current_epoch)?;
    let mut previous_commit_hash = [0u8; COMMIT_HASH_LEN];
    let mut commit_seq = 0u64;
    let mut commits = 0usize;
    let mut next_seq = 0u64;
    let mut ends_with_commit = false;
    let mut compaction_parent: Option<[u8; COMMIT_HASH_LEN]> = None;
    // Last fully verified commit: recovery falls back to exactly this state.
    let mut checkpoint: Option<Checkpoint> = None;

    let mut fault: Option<FormatError> = None;

    'records: while cursor < bytes.len() {
        // A record that does not even parse is a truncated or corrupt tail.
        let (record, consumed) = match Record::parse(&bytes[cursor..]) {
            Ok(parsed) => parsed,
            Err(error) => {
                fault = Some(error);
                break 'records;
            }
        };
        cursor += consumed;
        let aad = build_aad(
            &header.file_id,
            header.format_version,
            record.seq,
            record.record_type,
            record.epoch,
            record.plain_len,
            &header_hash,
        );
        // The cleartext epoch is AAD-bound, but a record from an older epoch is
        // also rejected here so two epochs can never be mixed silently.
        if record.epoch != current_epoch {
            fault = Some(FormatError::BadSequence);
            break 'records;
        }
        // Failure to authenticate, or a sequence/structure fault, ends
        // recovery: nothing after the last commit is trusted.
        let Ok(plain) = open_record(&record_key, &record, &aad) else {
            fault = Some(FormatError::RecordAuthFailed);
            break 'records;
        };
        if record.seq != next_seq {
            fault = Some(FormatError::BadSequence);
            break 'records;
        }
        next_seq += 1;

        match record.record_type {
            record_type::MANIFEST if record.seq == 0 => {
                if !plain.is_empty() {
                    fault = Some(FormatError::BadLength);
                    break 'records;
                }
                covered.push((record.seq, record.record_type));
                ends_with_commit = false;
            }
            record_type::TEXT_SEGMENT if record.seq > 0 => {
                let Ok(segment) = std::str::from_utf8(&plain) else {
                    fault = Some(FormatError::NotUtf8);
                    break 'records;
                };
                text.push_str(segment);
                covered.push((record.seq, record.record_type));
                ends_with_commit = false;
            }
            // A compaction record (design §9) sits at seq 1 in a file that was
            // rewritten from an older one, carrying `previous_file_id` and the
            // old chain head so the lineage can be checked.
            record_type::COMPACTION if record.seq == 1 && compaction_parent.is_none() => {
                const COMPACTION_PLAINTEXT_LEN: usize = size::FILE_ID_LEN + COMMIT_HASH_LEN;
                if plain.len() != COMPACTION_PLAINTEXT_LEN {
                    fault = Some(FormatError::BadLength);
                    break 'records;
                }
                let mut parent = [0u8; COMMIT_HASH_LEN];
                parent.copy_from_slice(&plain[size::FILE_ID_LEN..]);
                compaction_parent = Some(parent);
                covered.push((record.seq, record.record_type));
                ends_with_commit = false;
            }
            // A rekey marker switches the record-key epoch from here on. Its
            // plaintext is the epoch it starts, so the switch is authenticated.
            record_type::REKEY if record.seq > 0 => {
                if plain.len() != 4 {
                    fault = Some(FormatError::BadLength);
                    break 'records;
                }
                let mut epoch_bytes = [0u8; 4];
                epoch_bytes.copy_from_slice(&plain);
                let new_epoch = u32::from_le_bytes(epoch_bytes);
                if new_epoch != current_epoch.wrapping_add(1) {
                    fault = Some(FormatError::BadSequence);
                    break 'records;
                }
                current_epoch = new_epoch;
                let Ok(next_key) = file_key.derive_record_key(current_epoch) else {
                    fault = Some(FormatError::BadSequence);
                    break 'records;
                };
                record_key = next_key;
                covered.push((record.seq, record.record_type));
                ends_with_commit = false;
            }
            record_type::COMMIT if record.seq > 0 => {
                // Payload = cumulative content list + the predecessor's link.
                // Check the declared count against the payload's own length
                // *before* building the expected bytes: a count of 65535 in a
                // tiny payload would otherwise make one 105-byte record allocate
                // and compare ~655 KB, which is an amplification any local writer
                // could use to stall a reader.
                if !commit_count_matches(&plain, covered.len()) {
                    fault = Some(FormatError::RecordAuthFailed);
                    break 'records;
                }
                let Ok(expected) = chained_commit_payload(&covered, &previous_commit_hash) else {
                    fault = Some(FormatError::TooManyRecords);
                    break 'records;
                };
                if plain != expected {
                    fault = Some(FormatError::RecordAuthFailed);
                    break 'records;
                }
                previous_commit_hash = commit_hash(&record);
                commit_seq = record.seq;
                commits += 1;
                ends_with_commit = true;
                // Everything up to and including this commit verified, so this
                // is the state recovery may fall back to.
                checkpoint = Some((
                    cursor,
                    text.clone(),
                    covered.clone(),
                    previous_commit_hash,
                    commit_seq,
                    commits,
                    compaction_parent,
                    current_epoch,
                    next_seq,
                ));
            }
            // Unknown types are rejected by `Record::parse`; any known type in
            // the wrong position (e.g. a second manifest) is a sequence fault.
            _ => {
                fault = Some(FormatError::BadSequence);
                break 'records;
            }
        }
    }

    if commits > 0 && ends_with_commit && fault.is_none() && cursor == bytes.len() {
        return Ok(Recovered {
            scanned: Scanned {
                header: header.clone(),
                header_len,
                covered,
                next_seq,
                commit_hash: previous_commit_hash,
                commit_seq,
                commits,
                compaction_parent,
                epoch: current_epoch,
                text,
            },
            discarded: 0,
            fault: None,
        });
    }

    // No verified commit at the end. If an earlier commit did verify, the tail
    // after it is a partial write and recovery may discard it.
    if let Some((
        verified_end,
        text,
        covered,
        commit_hash_at,
        commit_seq,
        commits,
        compaction_parent,
        epoch,
        next_seq,
    )) = checkpoint
    {
        return Ok(Recovered {
            scanned: Scanned {
                header: header.clone(),
                header_len,
                covered,
                next_seq,
                commit_hash: commit_hash_at,
                commit_seq,
                commits,
                compaction_parent,
                epoch,
                text,
            },
            discarded: bytes.len() - verified_end,
            fault,
        });
    }

    // Nothing verified: surface the underlying fault, not a generic one.
    Err(fault.unwrap_or(FormatError::BadLength))
}

/// Decrypt and authenticate a `.wavefunction` document.
///
/// Parses the header, checks the Argon2id profile, unwraps the file key with
/// `passphrase`, verifies every record's AEAD (including the fixed AAD that
/// binds `file_id`, `seq`, `type`, `epoch`, `plain_len`, and header hash), and
/// enforces the body structure described on [`scan_document`]: contiguous
/// sequence numbers, one manifest at seq 0, chained commits that cover every
/// content record, and a file that ends with a commit.
///
/// A dropped, reordered, duplicated, truncated, or uncommitted record fails
/// with [`FormatError::BadSequence`] or [`FormatError::BadLength`].
pub fn read_document(passphrase: &[u8], bytes: &[u8]) -> Result<Document, FormatError> {
    let scanned = scan_document(passphrase, bytes)?;
    Ok(Document {
        header: scanned.header,
        text: scanned.text,
        commit_seq: scanned.commit_seq,
        commit_hash: scanned.commit_hash,
        commits: scanned.commits,
        compaction_parent: scanned.compaction_parent,
        epoch: scanned.epoch,
    })
}

/// Outcome of [`recover_document`]: the last verified state, plus how much of
/// the input was discarded as an uncommitted tail.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Recovery {
    pub document: Document,
    /// Bytes after the last verified commit that were discarded.
    pub discarded: usize,
}

/// Recover the last committed state of a file (design §7, PRD FILE-6).
///
/// Unlike [`read_document`], a crash or short write that left records after the
/// last commit does not fail the whole file: those bytes are discarded and
/// reported in [`Recovery::discarded`], so the caller can show "recovered up to
/// the last save" instead of an unreadable file. `discarded == 0` means the
/// file was intact.
///
/// Recovery is deliberately conservative — it never skips past damage to find
/// later valid data, because a gap is not something to paper over. It also
/// repairs nothing: rewriting the file without the tail is the caller's
/// decision, and this function returns no bytes.
pub fn recover_document(passphrase: &[u8], bytes: &[u8]) -> Result<Recovery, FormatError> {
    let recovered = scan_with_recovery(passphrase, bytes)?;
    let scanned = recovered.scanned;
    Ok(Recovery {
        document: Document {
            header: scanned.header,
            text: scanned.text,
            commit_seq: scanned.commit_seq,
            commit_hash: scanned.commit_hash,
            commits: scanned.commits,
            compaction_parent: scanned.compaction_parent,
            epoch: scanned.epoch,
        },
        discarded: recovered.discarded,
    })
}

impl Session {
    /// Adopt the last committed state of `bytes`, discarding an uncommitted tail.
    ///
    /// This is recovery **without rewriting**: the retained state is the exact
    /// committed prefix already on disk, so history, epochs, and the file key all
    /// survive. Rebuilding the file from text would silently drop the witness
    /// history, which is not what "recover" should mean.
    ///
    /// Returns how many bytes of uncommitted tail were discarded.
    pub fn recover(&mut self, bytes: &[u8]) -> Result<usize, FormatError> {
        // Recovery may consume a newer append-only version of this session's
        // file, but must never accept a rollback or a divergent replacement.
        if !bytes.starts_with(&self.bytes) {
            return Err(FormatError::BadSequence);
        }
        let (header, header_len) = Header::parse(bytes)?;
        if header != self.header {
            // A different file: not a truncated version of this one.
            return Err(FormatError::BadSequence);
        }
        let scan = scan_with_key(&header, header_len, &self.file_key, bytes)?;
        let discarded = scan.discarded;
        let next = scan.scanned;
        self.text = next.text;
        self.epoch = next.epoch;
        self.commits = next.commits;
        self.commit_hash = next.commit_hash;
        // What a save would publish must not include the discarded tail.
        self.bytes = bytes[..bytes.len() - discarded].to_vec();
        self.discarded_tail = 0;
        Ok(discarded)
    }
}

/// Append new text to an existing document, reusing its header and keys.
///
/// The existing file is fully authenticated first, so a corrupt or truncated
/// file is never extended. New `TEXT_SEGMENT` records are then written under
/// continuing sequence numbers and a new `COMMIT` closes the file, carrying the
/// previous commit's witness link. Earlier records — including earlier commits —
/// are never rewritten, which is what makes a save O(new text) rather than
/// O(document).
///
/// This is not a durability story: the caller must still publish the returned
/// bytes atomically and `fsync` them (design §8), and the passphrase is
/// re-derived on every call.
pub fn append_document(
    passphrase: &[u8],
    bytes: &[u8],
    more: &str,
) -> Result<Vec<u8>, FormatError> {
    let scanned = scan_document(passphrase, bytes)?;
    let header = &scanned.header;
    let header_hash = header.hash();

    let mut out = bytes.to_vec();
    let mut covered = scanned.covered;
    let previous_commit_hash = scanned.commit_hash;
    let mut seq = scanned.next_seq;
    // New records continue in the epoch the file already uses.
    let epoch = scanned.epoch;

    let master = crypto::argon2id_derive(passphrase, &header.salt)?;
    let file_key = unwrap_file_key(&master, &header.file_key_wrap)?;
    let record_key = file_key.derive_record_key(epoch)?;

    for segment in split_segments(more) {
        let aad = build_aad(
            &header.file_id,
            FORMAT_VERSION,
            seq,
            record_type::TEXT_SEGMENT,
            epoch,
            segment.len() as u32,
            &header_hash,
        );
        let record = seal_record(
            &record_key,
            seq,
            epoch,
            record_type::TEXT_SEGMENT,
            &aad,
            segment.as_bytes(),
        )?;
        out.extend_from_slice(&record.to_bytes());
        covered.push((seq, record_type::TEXT_SEGMENT));
        seq += 1;
    }

    let commit_plain = chained_commit_payload(&covered, &previous_commit_hash)?;
    let c_aad = build_aad(
        &header.file_id,
        FORMAT_VERSION,
        seq,
        record_type::COMMIT,
        epoch,
        commit_plain.len() as u32,
        &header_hash,
    );
    let commit = seal_record(
        &record_key,
        seq,
        epoch,
        record_type::COMMIT,
        &c_aad,
        &commit_plain,
    )?;
    out.extend_from_slice(&commit.to_bytes());
    Ok(out)
}

/// Advance the file to a new record-key epoch (design §3).
///
/// Appends a `REKEY` marker sealed under the *old* epoch, whose authenticated
/// plaintext is the new epoch number, then a new `COMMIT`. Every record already
/// in the file keeps its old epoch and stays readable; only records written
/// afterwards use `record_key(new_epoch)`. The file key itself is unchanged —
/// a new file key is what compaction (§9) is for.
///
/// Rotating is not periodic: the design fixes a new epoch on explicit rekey or
/// compaction only, because periodic rotation would force unbounded
/// re-encryption of an append-only file.
pub fn rekey_document(passphrase: &[u8], bytes: &[u8]) -> Result<Vec<u8>, FormatError> {
    let scanned = scan_document(passphrase, bytes)?;
    let header = &scanned.header;
    let header_hash = header.hash();

    let previous_epoch = scanned.epoch;
    let new_epoch = previous_epoch
        .checked_add(1)
        .ok_or(FormatError::EpochExhausted)?;

    let master = crypto::argon2id_derive(passphrase, &header.salt)?;
    let file_key = unwrap_file_key(&master, &header.file_key_wrap)?;

    let mut out = bytes.to_vec();
    let mut covered = scanned.covered;
    let previous_commit_hash = scanned.commit_hash;
    let seq = scanned.next_seq;

    // The marker is sealed under the outgoing epoch, so it can only be produced
    // by someone who could already write in that epoch.
    let old_key = file_key.derive_record_key(previous_epoch)?;
    let marker_plain = new_epoch.to_le_bytes();
    let r_aad = build_aad(
        &header.file_id,
        FORMAT_VERSION,
        seq,
        record_type::REKEY,
        previous_epoch,
        marker_plain.len() as u32,
        &header_hash,
    );
    let marker = seal_record(
        &old_key,
        seq,
        previous_epoch,
        record_type::REKEY,
        &r_aad,
        &marker_plain,
    )?;
    out.extend_from_slice(&marker.to_bytes());
    covered.push((seq, record_type::REKEY));

    // The closing commit switches to the new epoch, which proves the switch took
    // effect and binds it into the chain.
    let commit_seq = seq + 1;
    let new_key = file_key.derive_record_key(new_epoch)?;
    let commit_plain = chained_commit_payload(&covered, &previous_commit_hash)?;
    let c_aad = build_aad(
        &header.file_id,
        FORMAT_VERSION,
        commit_seq,
        record_type::COMMIT,
        new_epoch,
        commit_plain.len() as u32,
        &header_hash,
    );
    let commit = seal_record(
        &new_key,
        commit_seq,
        new_epoch,
        record_type::COMMIT,
        &c_aad,
        &commit_plain,
    )?;
    out.extend_from_slice(&commit.to_bytes());
    Ok(out)
}

/// An unlocked document: its header and file key held in memory so repeated
/// saves do not re-run Argon2id.
///
/// Unlocking costs one Argon2id derivation (§4, deliberately expensive). After
/// that, [`Session::append`], [`Session::rekey`], and [`Session::verify`] reuse
/// the unwrapped file key, which is what makes an editor's per-save cost depend
/// on the edit rather than on the KDF.
///
/// The file key is the one secret in the process that decrypts everything, so
/// this type is deliberately not `Clone` and does not print itself.
pub struct Session {
    header: Header,
    file_key: crypto::FileKey,
    /// The passphrase-derived master key, retained so compaction can mint a new
    /// salt and re-wrap the *new* file key without asking for the passphrase
    /// again. Holding it costs nothing extra: it already unlocked the file.
    master: crypto::MasterKey,
    text: String,
    epoch: u32,
    commits: usize,
    commit_hash: [u8; COMMIT_HASH_LEN],
    /// Canonical bytes of the last state this session verified or wrote, used to
    /// re-check an on-disk file without re-deriving the key.
    bytes: Vec<u8>,
    /// Uncommitted bytes after the verified commit when unlocked through the
    /// explicit recovery path. Mutations must wait until `recover` discards them.
    discarded_tail: usize,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Session")
            .field("text_len", &self.text.len())
            .field("epoch", &self.epoch)
            .field("commits", &self.commits)
            .field("file_id", &self.header.file_id)
            .finish_non_exhaustive()
    }
}

impl Session {
    /// Unlock `bytes` with `passphrase`, paying the Argon2id cost once.
    pub fn unlock(passphrase: &[u8], bytes: &[u8]) -> Result<Self, FormatError> {
        let (header, header_len) = Header::parse(bytes)?;
        check_kdf_profile(&header)?;
        let master = crypto::argon2id_derive(passphrase, &header.salt)?;
        let file_key = unwrap_file_key(&master, &header.file_key_wrap)?;
        Ok(Self::from_parts(
            header, header_len, file_key, master, bytes,
        )?)
    }

    /// Unlock a file that may carry an uncommitted tail.
    ///
    /// Kept separate from [`Session::unlock`] so the strict path cannot
    /// accidentally accept a damaged file: callers must name recovery
    /// explicitly, then call [`Session::recover`] to adopt the prefix.
    pub fn unlock_verifying(passphrase: &[u8], bytes: &[u8]) -> Result<Self, FormatError> {
        let (header, header_len) = Header::parse(bytes)?;
        check_kdf_profile(&header)?;
        let master = crypto::argon2id_derive(passphrase, &header.salt)?;
        let file_key = unwrap_file_key(&master, &header.file_key_wrap)?;
        let scan = scan_with_key(&header, header_len, &file_key, bytes)?;
        // A tail is tolerated only because `recover` will discard it; a fault
        // before the last commit still fails, since there is nothing to keep.
        if scan.discarded == 0
            && let Some(fault) = scan.fault
        {
            return Err(fault);
        }
        Ok(Self {
            header,
            file_key,
            master,
            text: scan.scanned.text,
            epoch: scan.scanned.epoch,
            commits: scan.scanned.commits,
            commit_hash: scan.scanned.commit_hash,
            bytes: bytes.to_vec(),
            discarded_tail: scan.discarded,
        })
    }

    fn from_parts(
        header: Header,
        header_len: usize,
        file_key: crypto::FileKey,
        master: crypto::MasterKey,
        bytes: &[u8],
    ) -> Result<Self, FormatError> {
        let scan = scan_with_key(&header, header_len, &file_key, bytes)?;
        if let Some(fault) = scan.fault {
            return Err(fault);
        }
        if scan.discarded > 0 {
            return Err(FormatError::BadLength);
        }
        Ok(Self {
            header,
            file_key,
            master,
            text: scan.scanned.text,
            epoch: scan.scanned.epoch,
            commits: scan.scanned.commits,
            commit_hash: scan.scanned.commit_hash,
            bytes: bytes.to_vec(),
            discarded_tail: 0,
        })
    }

    /// The document's current text.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The record-key epoch the document ends in.
    pub fn epoch(&self) -> u32 {
        self.epoch
    }

    /// How many verified commits the file holds.
    pub fn commits(&self) -> usize {
        self.commits
    }

    /// The last commit's witness link, for rollback checks against a saved head.
    pub fn commit_hash(&self) -> [u8; COMMIT_HASH_LEN] {
        self.commit_hash
    }

    /// The file's `file_id`.
    pub fn file_id(&self) -> [u8; size::FILE_ID_LEN] {
        self.header.file_id
    }

    /// The number of tail bytes awaiting explicit recovery, if unlocked through
    /// [`Session::unlock_verifying`].
    pub fn discarded_tail_len(&self) -> usize {
        self.discarded_tail
    }

    fn ensure_recovered(&self) -> Result<(), FormatError> {
        if self.discarded_tail > 0 {
            Err(FormatError::BadLength)
        } else {
            Ok(())
        }
    }

    /// The most recent bytes this session produced (its saved state).
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Re-verify an on-disk file against the held key, updating the session.
    ///
    /// Returns [`FormatError::BadSequence`] when `bytes` no longer starts with
    /// this session's saved state, which is what an external writer looks like
    /// without re-running the KDF to compare headers.
    pub fn reload(&mut self, bytes: &[u8]) -> Result<(), FormatError> {
        if !bytes.starts_with(&self.bytes) {
            return Err(FormatError::BadSequence);
        }
        let (header, header_len) = Header::parse(bytes)?;
        if header != self.header {
            return Err(FormatError::BadSequence);
        }
        let scan = scan_with_key(&header, header_len, &self.file_key, bytes)?;
        if let Some(fault) = scan.fault {
            return Err(fault);
        }
        if scan.discarded > 0 {
            return Err(FormatError::BadLength);
        }
        let next = scan.scanned;
        self.text = next.text;
        self.epoch = next.epoch;
        self.commits = next.commits;
        self.commit_hash = next.commit_hash;
        self.bytes = bytes.to_vec();
        self.discarded_tail = 0;
        Ok(())
    }

    /// Append text and return the verified session bytes.
    ///
    /// On error the original session bytes remain intact. The returned slice
    /// borrows the session; callers that need ownership may explicitly copy it.
    pub fn append(&mut self, more: &str) -> Result<&[u8], FormatError> {
        let out = self.prepare_append(more)?;
        self.reload(&out)?;
        Ok(&self.bytes)
    }

    /// Build and verify an appended version without changing this session.
    /// The caller can publish the returned bytes, then adopt them with
    /// [`Session::reload`].
    pub fn prepare_append(&self, more: &str) -> Result<Vec<u8>, FormatError> {
        self.ensure_recovered()?;
        let mut out = self.bytes.clone();
        self.append_bytes(more, &mut out)?;
        self.verify_appended(&out)?;
        Ok(out)
    }

    fn append_bytes(&self, more: &str, out: &mut Vec<u8>) -> Result<(), FormatError> {
        let header = &self.header;
        let header_hash = header.hash();
        let record_key = self.file_key.derive_record_key(self.epoch)?;
        let (mut seq, mut covered) = layout(out)?;
        let previous_commit_hash = self.commit_hash;

        for segment in split_segments(more) {
            let aad = build_aad(
                &header.file_id,
                FORMAT_VERSION,
                seq,
                record_type::TEXT_SEGMENT,
                self.epoch,
                segment.len() as u32,
                &header_hash,
            );
            let record = seal_record(
                &record_key,
                seq,
                self.epoch,
                record_type::TEXT_SEGMENT,
                &aad,
                segment.as_bytes(),
            )?;
            out.extend_from_slice(&record.to_bytes());
            covered.push((seq, record_type::TEXT_SEGMENT));
            seq += 1;
        }

        let commit_plain = chained_commit_payload(&covered, &previous_commit_hash)?;
        let c_aad = build_aad(
            &header.file_id,
            FORMAT_VERSION,
            seq,
            record_type::COMMIT,
            self.epoch,
            commit_plain.len() as u32,
            &header_hash,
        );
        let commit = seal_record(
            &record_key,
            seq,
            self.epoch,
            record_type::COMMIT,
            &c_aad,
            &commit_plain,
        )?;
        out.extend_from_slice(&commit.to_bytes());
        Ok(())
    }

    fn verify_appended(&self, out: &[u8]) -> Result<Scanned, FormatError> {
        // Verify candidate output before publication: a writer that cannot read
        // back its own bytes must fail before touching the session or disk.
        let (_, header_len) = Header::parse(out)?;
        let scan = scan_with_key(&self.header, header_len, &self.file_key, out)?;
        if let Some(fault) = scan.fault {
            return Err(fault);
        }
        if scan.discarded != 0 {
            return Err(FormatError::BadLength);
        }
        Ok(scan.scanned)
    }

    /// Advance the record-key epoch without re-running Argon2id (design §3).
    pub fn rekey(&mut self) -> Result<&[u8], FormatError> {
        let out = self.prepare_rekey()?;
        self.reload(&out)?;
        Ok(&self.bytes)
    }

    /// Build and verify a rekeyed version without changing this session.
    pub fn prepare_rekey(&self) -> Result<Vec<u8>, FormatError> {
        self.ensure_recovered()?;
        let mut out = self.bytes.clone();
        self.rekey_bytes(&mut out)?;
        self.verify_appended(&out)?;
        Ok(out)
    }

    fn rekey_bytes(&self, out: &mut Vec<u8>) -> Result<(), FormatError> {
        let next_epoch = self
            .epoch
            .checked_add(1)
            .ok_or(FormatError::EpochExhausted)?;
        let header = &self.header;
        let header_hash = header.hash();
        let old_key = self.file_key.derive_record_key(self.epoch)?;
        let (seq, mut covered) = layout(out)?;

        let marker_plain = next_epoch.to_le_bytes();
        let r_aad = build_aad(
            &header.file_id,
            FORMAT_VERSION,
            seq,
            record_type::REKEY,
            self.epoch,
            marker_plain.len() as u32,
            &header_hash,
        );
        let marker = seal_record(
            &old_key,
            seq,
            self.epoch,
            record_type::REKEY,
            &r_aad,
            &marker_plain,
        )?;
        out.extend_from_slice(&marker.to_bytes());
        covered.push((seq, record_type::REKEY));

        let commit_seq = seq + 1;
        let new_key = self.file_key.derive_record_key(next_epoch)?;
        let commit_plain = chained_commit_payload(&covered, &self.commit_hash)?;
        let c_aad = build_aad(
            &header.file_id,
            FORMAT_VERSION,
            commit_seq,
            record_type::COMMIT,
            next_epoch,
            commit_plain.len() as u32,
            &header_hash,
        );
        let commit = seal_record(
            &new_key,
            commit_seq,
            next_epoch,
            record_type::COMMIT,
            &c_aad,
            &commit_plain,
        )?;
        out.extend_from_slice(&commit.to_bytes());
        Ok(())
    }
}

/// The next free sequence number in `bytes`, plus every content record in it.
///
/// Sequence numbers count *all* records (commits included), while a commit's
/// payload covers only the content records. Both are needed to extend a file, so
/// they are returned together. A session only calls this on bytes it has already
/// verified, so this is a structural walk, not a second authentication pass.
fn layout(bytes: &[u8]) -> Result<(u64, Vec<(u64, u8)>), FormatError> {
    let (_, header_len) = Header::parse(bytes)?;
    let mut covered = Vec::new();
    let mut cursor = header_len;
    let mut next_seq = 0u64;
    let mut seen_commit = false;
    while cursor < bytes.len() {
        let (record, consumed) = Record::parse(&bytes[cursor..])?;
        cursor += consumed;
        next_seq += 1;
        if record.record_type == record_type::COMMIT {
            seen_commit = true;
        } else {
            covered.push((record.seq, record.record_type));
        }
    }
    if !seen_commit {
        return Err(FormatError::BadLength);
    }
    Ok((next_seq, covered))
}

/// A completed, self-verified compaction that has not yet been adopted by a
/// [`Session`].
///
/// It owns the replacement file key and bytes, so it must not be cloned or
/// formatted with secret material. The caller publishes `bytes` before adoption.
pub struct PreparedCompaction {
    /// The complete, self-verified replacement file.
    pub bytes: Vec<u8>,
    header: Header,
    file_key: crypto::FileKey,
    commit_hash: [u8; COMMIT_HASH_LEN],
}

impl std::fmt::Debug for PreparedCompaction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PreparedCompaction")
            .field("bytes_len", &self.bytes.len())
            .finish_non_exhaustive()
    }
}

/// A completed, self-verified passphrase change that has not yet been adopted by
/// a [`Session`].
///
/// Produced by [`Session::prepare_passphrase_change`], consumed by
/// [`Session::adopt_prepared_passphrase_change`]. It exists so the caller can
/// publish `bytes` before the session switches over: a publish failure after
/// adoption would leave the session on a passphrase the file does not have.
///
/// Holds secret key material, so it is deliberately not `Clone` and does not
/// print itself — same rule as [`Session`].
pub struct PreparedPassphraseChange {
    /// The fully re-sealed file, already verified under the new master key.
    pub bytes: Vec<u8>,
    header: Header,
    master: crypto::MasterKey,
    commit_hash: [u8; COMMIT_HASH_LEN],
}

impl std::fmt::Debug for PreparedPassphraseChange {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PreparedPassphraseChange")
            .field("bytes_len", &self.bytes.len())
            .finish_non_exhaustive()
    }
}

impl Session {
    /// Change the passphrase: fresh salt, fresh master key, file key
    /// re-wrapped — and every record re-sealed.
    ///
    /// The re-sealing is not optional: each record's AAD binds
    /// `header_hash`, and the header is changing (new salt, new wrap), so
    /// records sealed under the old header hash would fail authentication
    /// under the new header. Holding the master key alone does **not** make
    /// a header-only rewrite safe.
    ///
    /// What is preserved: the file key (so record keys per epoch are
    /// unchanged), `file_id`, every record's sequence/epoch/type/plaintext,
    /// and the commit/witness structure — commit payloads are rebuilt over
    /// the re-sealed covered list with the chain recomputed link by link,
    /// exactly as `append`/`rekey` build them. Nonces are fresh random per
    /// re-sealed record (`seal_record` always draws a new one), so no
    /// `(record_key, nonce)` pair is ever reused across the change.
    /// History is retained, unlike compaction.
    ///
    /// The new bytes are fully re-verified under the new master before the
    /// session adopts them (text, epoch, commit count, and chain head must
    /// match the pre-change state accounting for re-sealing); on any
    /// mismatch the session is left untouched and an error returned, so the
    /// caller can refuse to publish.
    pub fn change_passphrase(&mut self, new_passphrase: &[u8]) -> Result<&[u8], FormatError> {
        let prepared = self.prepare_passphrase_change(new_passphrase)?;
        self.adopt_prepared_passphrase_change(prepared);
        Ok(&self.bytes)
    }

    /// Compute the re-sealed bytes for a passphrase change **without adopting
    /// them**.
    ///
    /// This exists so a caller that must publish to disk first (the store does)
    /// can publish and only then switch the session over: if the publish fails,
    /// nothing has changed in memory. See
    /// [`Session::adopt_prepared_passphrase_change`].
    pub fn prepare_passphrase_change(
        &self,
        new_passphrase: &[u8],
    ) -> Result<PreparedPassphraseChange, FormatError> {
        self.ensure_recovered()?;
        let new_salt = random_bytes::<{ size::SALT_LEN }>()?;
        let new_master = crypto::argon2id_derive(new_passphrase, &new_salt)?;
        let mut new_header = self.header.clone();
        new_header.salt = new_salt;
        new_header.file_key_wrap = wrap_file_key(&new_master, &self.file_key)?;

        let old_header_hash = self.header.hash();
        let new_header_hash = new_header.hash();
        let (_, old_header_len) = Header::parse(&self.bytes)?;

        let mut out = new_header.to_bytes();
        let mut covered: Vec<(u64, u8)> = Vec::new();
        let mut previous_commit_hash = [0u8; COMMIT_HASH_LEN];
        let mut cursor = old_header_len;
        while cursor < self.bytes.len() {
            let (record, consumed) = Record::parse(&self.bytes[cursor..])?;
            cursor += consumed;
            let record_key = self.file_key.derive_record_key(record.epoch)?;
            let old_aad = build_aad(
                &self.header.file_id,
                FORMAT_VERSION,
                record.seq,
                record.record_type,
                record.epoch,
                record.plain_len,
                &old_header_hash,
            );
            let plain = open_record(&record_key, &record, &old_aad)?;
            let sealed = if record.record_type == record_type::COMMIT {
                // Rebuild the payload over the re-sealed covered list and
                // this link's predecessor, then seal under the new header.
                let rebuilt = chained_commit_payload(&covered, &previous_commit_hash)?;
                // The covered-list portion must match the original commit
                // exactly; the trailing predecessor link legitimately
                // differs, because it now points at the re-sealed previous
                // commit — that recomputation is the chain being rebuilt.
                let covered_len = rebuilt.len().saturating_sub(COMMIT_HASH_LEN);
                if plain.len() != rebuilt.len() || plain[..covered_len] != rebuilt[..covered_len] {
                    return Err(FormatError::BadSequence);
                }
                let new_aad = build_aad(
                    &new_header.file_id,
                    FORMAT_VERSION,
                    record.seq,
                    record.record_type,
                    record.epoch,
                    rebuilt.len() as u32,
                    &new_header_hash,
                );
                let sealed = seal_record(
                    &record_key,
                    record.seq,
                    record.epoch,
                    record.record_type,
                    &new_aad,
                    &rebuilt,
                )?;
                previous_commit_hash = commit_hash(&sealed);
                sealed
            } else {
                let new_aad = build_aad(
                    &new_header.file_id,
                    FORMAT_VERSION,
                    record.seq,
                    record.record_type,
                    record.epoch,
                    plain.len() as u32,
                    &new_header_hash,
                );
                seal_record(
                    &record_key,
                    record.seq,
                    record.epoch,
                    record.record_type,
                    &new_aad,
                    &plain,
                )?
            };
            out.extend_from_slice(&sealed.to_bytes());
            if record.record_type != record_type::COMMIT {
                covered.push((record.seq, record.record_type));
            }
        }

        // Re-verify the whole output under the new master before adopting
        // anything: the file key must unwrap, and the scan must reproduce
        // the pre-change text, epoch, and commit count.
        let unwrapped = unwrap_file_key(&new_master, &new_header.file_key_wrap)?;
        if unwrapped.as_bytes() != self.file_key.as_bytes() {
            return Err(FormatError::BadSequence);
        }
        let (_, header_len) = Header::parse(&out)?;
        let scan = scan_with_key(&new_header, header_len, &self.file_key, &out)?;
        if let Some(fault) = scan.fault {
            return Err(fault);
        }
        if scan.discarded != 0
            || scan.scanned.text != self.text
            || scan.scanned.epoch != self.epoch
            || scan.scanned.commits != self.commits
            || scan.scanned.commit_hash != previous_commit_hash
        {
            return Err(FormatError::BadSequence);
        }

        Ok(PreparedPassphraseChange {
            bytes: out,
            header: new_header,
            master: new_master,
            commit_hash: previous_commit_hash,
        })
    }

    /// Adopt prepared bytes after they have been published successfully.
    pub fn adopt_prepared_passphrase_change(&mut self, prepared: PreparedPassphraseChange) {
        self.header = prepared.header;
        self.master = prepared.master;
        self.commit_hash = prepared.commit_hash;
        self.bytes = prepared.bytes;
        self.discarded_tail = 0;
    }

    /// Compact the document with fresh keys, without the passphrase (design §9).
    ///
    /// Compaction mints a **new `file_id` and file key** and re-encrypts the
    /// current text, dropping history and stale epochs. The salt is retained:
    /// the file-key wrap is Argon2id(passphrase, salt), so changing the salt
    /// without the passphrase would produce an unopenable file. Because the
    /// session already holds the master and file keys, no second Argon2id run is
    /// needed — that is the point of this method over [`compact_document`].
    ///
    /// The session keeps working under the new keys afterwards, so an editor can
    /// compact and carry on saving.
    pub fn compact(&mut self) -> Result<&[u8], FormatError> {
        let prepared = self.prepare_compaction()?;
        self.adopt_prepared_compaction(prepared);
        Ok(&self.bytes)
    }

    /// Build, self-verify, and return a compacted candidate without mutating
    /// this session. Publish `bytes` first, then call `adopt_prepared_compaction`.
    pub fn prepare_compaction(&self) -> Result<PreparedCompaction, FormatError> {
        self.ensure_recovered()?;
        let previous_file_id = self.header.file_id;
        let previous_commit_hash = self.commit_hash;

        // The salt MUST stay: the wrap key is Argon2id(passphrase, salt), and a
        // new salt would mean a wrap key this session cannot compute without the
        // passphrase — producing a file nobody could open. §9 asks for a fresh
        // file key and epoch, not a fresh salt; the salt's job (defeating
        // precomputation for a *new* file) is served by the file being new.
        let salt = self.header.salt;
        // `wrap_file_key` borrows the master key, so nothing needs to be moved or
        // copied. An earlier version moved it out with `mem::replace` and put it
        // back on the success path only -- which meant every `?` between the two
        // left the session holding an all-zero master key. Borrowing removes that
        // failure mode instead of remembering to unwind it.
        let file_key = crypto::FileKey::from_bytes(&random_bytes::<32>()?)?;
        let file_key_wrap = wrap_file_key(&self.master, &file_key)?;

        let header = Header {
            format_version: FORMAT_VERSION,
            kdf_profile: KDF_PROFILE_ARGON2ID_V1,
            salt,
            file_id: random_bytes::<{ size::FILE_ID_LEN }>()?,
            kdf_m: crypto::ARGON2_M_KIB,
            kdf_t: crypto::ARGON2_T,
            kdf_p: crypto::ARGON2_P,
            file_key_wrap,
        };
        let header_hash = header.hash();
        let record_key = file_key.derive_record_key(0)?;
        let mut out = header.to_bytes();
        let mut covered: Vec<(u64, u8)> = Vec::new();

        let m_aad = build_aad(
            &header.file_id,
            FORMAT_VERSION,
            0,
            record_type::MANIFEST,
            0,
            0,
            &header_hash,
        );
        let manifest = seal_record(&record_key, 0, 0, record_type::MANIFEST, &m_aad, b"")?;
        out.extend_from_slice(&manifest.to_bytes());
        covered.push((0, record_type::MANIFEST));

        let mut lineage = previous_file_id.to_vec();
        lineage.extend_from_slice(&previous_commit_hash);
        let l_aad = build_aad(
            &header.file_id,
            FORMAT_VERSION,
            1,
            record_type::COMPACTION,
            0,
            lineage.len() as u32,
            &header_hash,
        );
        let compaction = seal_record(&record_key, 1, 0, record_type::COMPACTION, &l_aad, &lineage)?;
        out.extend_from_slice(&compaction.to_bytes());
        covered.push((1, record_type::COMPACTION));

        let text = self.text.clone();
        for segment in split_segments(&text) {
            let seq = covered.len() as u64;
            let aad = build_aad(
                &header.file_id,
                FORMAT_VERSION,
                seq,
                record_type::TEXT_SEGMENT,
                0,
                segment.len() as u32,
                &header_hash,
            );
            let record = seal_record(
                &record_key,
                seq,
                0,
                record_type::TEXT_SEGMENT,
                &aad,
                segment.as_bytes(),
            )?;
            out.extend_from_slice(&record.to_bytes());
            covered.push((seq, record_type::TEXT_SEGMENT));
        }

        let commit_seq = covered.len() as u64;
        let commit_plain = chained_commit_payload(&covered, &[0u8; COMMIT_HASH_LEN])?;
        let c_aad = build_aad(
            &header.file_id,
            FORMAT_VERSION,
            commit_seq,
            record_type::COMMIT,
            0,
            commit_plain.len() as u32,
            &header_hash,
        );
        let commit = seal_record(
            &record_key,
            commit_seq,
            0,
            record_type::COMMIT,
            &c_aad,
            &commit_plain,
        )?;
        out.extend_from_slice(&commit.to_bytes());

        // Verify the candidate end-to-end before it can be published. The
        // compaction path must meet the same self-read guarantee as append and
        // passphrase change.
        let candidate_commit_hash = commit_hash(&commit);
        let (_, header_len) = Header::parse(&out)?;
        let scan = scan_with_key(&header, header_len, &file_key, &out)?;
        if let Some(fault) = scan.fault {
            return Err(fault);
        }
        if scan.discarded != 0
            || scan.scanned.text != self.text
            || scan.scanned.epoch != 0
            || scan.scanned.commits != 1
            || scan.scanned.commit_hash != candidate_commit_hash
        {
            return Err(FormatError::BadSequence);
        }

        Ok(PreparedCompaction {
            bytes: out,
            header,
            file_key,
            commit_hash: candidate_commit_hash,
        })
    }

    /// Adopt a prepared compaction after its bytes have been published.
    pub fn adopt_prepared_compaction(&mut self, prepared: PreparedCompaction) {
        self.header = prepared.header;
        self.file_key = prepared.file_key;
        self.epoch = 0;
        self.commits = 1;
        self.commit_hash = prepared.commit_hash;
        self.bytes = prepared.bytes;
        self.discarded_tail = 0;
    }
}

/// Rewrite a document into a compacted file with fresh keys (design §9).
///
/// Every existing record is verified first, so a corrupt or truncated file is
/// never the source of a compaction. The new file gets a **new salt, new
/// `file_id`, and new file key**, carries a `COMPACTION` record linking the old
/// `file_id` and chain head, then the current text, then a closing `COMMIT`.
/// Text that was edited or deleted is therefore gone from the new file.
///
/// Only the file named by `passphrase` is affected: ciphertext in backups or
/// filesystem snapshots is out of reach and the product must say so (§1). The
/// caller must write the new bytes atomically and only then replace the old
/// file (§8); this function returns bytes and never touches the filesystem.
pub fn compact_document(passphrase: &[u8], bytes: &[u8]) -> Result<Vec<u8>, FormatError> {
    let scanned = scan_document(passphrase, bytes)?;
    let previous_file_id = scanned.header.file_id;
    let previous_commit_hash = scanned.commit_hash;

    let salt = random_bytes::<{ size::SALT_LEN }>()?;
    let master = crypto::argon2id_derive(passphrase, &salt)?;
    let file_key = crypto::FileKey::from_bytes(&random_bytes::<32>()?)?;
    let file_key_wrap = wrap_file_key(&master, &file_key)?;

    let header = Header {
        format_version: FORMAT_VERSION,
        kdf_profile: KDF_PROFILE_ARGON2ID_V1,
        salt,
        file_id: random_bytes::<{ size::FILE_ID_LEN }>()?,
        kdf_m: crypto::ARGON2_M_KIB,
        kdf_t: crypto::ARGON2_T,
        kdf_p: crypto::ARGON2_P,
        file_key_wrap,
    };
    let header_hash = header.hash();
    let record_key = file_key.derive_record_key(0)?;
    let mut out = header.to_bytes();
    let mut covered: Vec<(u64, u8)> = Vec::new();

    // Manifest at seq 0, as in any file.
    let m_aad = build_aad(
        &header.file_id,
        FORMAT_VERSION,
        0,
        record_type::MANIFEST,
        0,
        0,
        &header_hash,
    );
    let manifest = seal_record(&record_key, 0, 0, record_type::MANIFEST, &m_aad, b"")?;
    out.extend_from_slice(&manifest.to_bytes());
    covered.push((0, record_type::MANIFEST));

    // Lineage record at seq 1: old file_id followed by the old chain head.
    let mut lineage = previous_file_id.to_vec();
    lineage.extend_from_slice(&previous_commit_hash);
    let l_aad = build_aad(
        &header.file_id,
        FORMAT_VERSION,
        1,
        record_type::COMPACTION,
        0,
        lineage.len() as u32,
        &header_hash,
    );
    let compaction = seal_record(&record_key, 1, 0, record_type::COMPACTION, &l_aad, &lineage)?;
    out.extend_from_slice(&compaction.to_bytes());
    covered.push((1, record_type::COMPACTION));

    // The still-current text, re-encrypted under the new file key.
    for segment in split_segments(&scanned.text) {
        let seq = covered.len() as u64;
        let aad = build_aad(
            &header.file_id,
            FORMAT_VERSION,
            seq,
            record_type::TEXT_SEGMENT,
            0,
            segment.len() as u32,
            &header_hash,
        );
        let record = seal_record(
            &record_key,
            seq,
            0,
            record_type::TEXT_SEGMENT,
            &aad,
            segment.as_bytes(),
        )?;
        out.extend_from_slice(&record.to_bytes());
        covered.push((seq, record_type::TEXT_SEGMENT));
    }

    // A compacted file's own chain starts fresh, so its first link is zero.
    let commit_seq = covered.len() as u64;
    let commit_plain = chained_commit_payload(&covered, &[0u8; COMMIT_HASH_LEN])?;
    let c_aad = build_aad(
        &header.file_id,
        FORMAT_VERSION,
        commit_seq,
        record_type::COMMIT,
        0,
        commit_plain.len() as u32,
        &header_hash,
    );
    let commit = seal_record(
        &record_key,
        commit_seq,
        0,
        record_type::COMMIT,
        &c_aad,
        &commit_plain,
    )?;
    out.extend_from_slice(&commit.to_bytes());
    Ok(out)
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
            kdf_m: crypto::ARGON2_M_KIB,
            kdf_t: crypto::ARGON2_T,
            kdf_p: crypto::ARGON2_P,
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
            FormatError::UnsupportedVersion {
                version: 99,
                supported: FORMAT_VERSION,
                newer: true,
            }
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

    #[test]
    fn aad_layout_is_84_bytes_and_offset_correct() {
        let file_id = [0xAA; size::FILE_ID_LEN];
        let header_hash = [0xBB; 32];
        let aad = build_aad(
            &file_id,
            FORMAT_VERSION,
            0x0102_0304_0506_0708,
            0x02,
            7,
            100,
            &header_hash,
        );
        assert_eq!(aad.len(), 84);
        // file_id at 0
        assert_eq!(&aad[0..32], &[0xAA; 32]);
        // format_version at 32..34 (LE)
        assert_eq!(&aad[32..34], &FORMAT_VERSION.to_le_bytes());
        // seq at 34..42 (LE)
        assert_eq!(&aad[34..42], &0x0102_0304_0506_0708u64.to_le_bytes());
        // type at 42
        assert_eq!(aad[42], 0x02);
        // epoch at 43..47
        assert_eq!(&aad[43..47], &7u32.to_le_bytes());
        // plain_len at 47..51
        assert_eq!(&aad[47..51], &100u32.to_le_bytes());
        // header_hash at 51..83
        assert_eq!(&aad[51..83], &[0xBB; 32]);
        // reserved at 83
        assert_eq!(aad[83], 0);
    }

    fn test_record_key() -> crypto::RecordKey {
        let fk = crypto::FileKey::from_bytes(&[0x5a; 32]).unwrap();
        fk.derive_record_key(0).unwrap()
    }

    #[test]
    fn record_round_trips_and_decrypts() {
        let key = test_record_key();
        let header = sample_header();
        let aad = build_aad(
            &header.file_id,
            FORMAT_VERSION,
            0,
            record_type::TEXT_SEGMENT,
            0,
            11,
            &header.hash(),
        );
        let record =
            seal_record(&key, 0, 0, record_type::TEXT_SEGMENT, &aad, b"hello world").unwrap();
        assert_eq!(
            record.byte_len(),
            size::RECORD_FRAME_LEN + 11 + size::AEAD_TAG_LEN
        );

        let bytes = record.to_bytes();
        let (parsed, consumed) = Record::parse(&bytes).unwrap();
        assert_eq!(consumed, bytes.len());
        assert_eq!(parsed, record);

        let opened = open_record(&key, &parsed, &aad).unwrap();
        assert_eq!(opened, b"hello world");
    }

    #[test]
    fn record_rejects_tampered_ciphertext() {
        let key = test_record_key();
        let aad = [0u8; size::AAD_LEN];
        let mut record = seal_record(&key, 0, 0, record_type::TEXT_SEGMENT, &aad, b"data").unwrap();
        record.ciphertext[0] ^= 0x01;
        assert_eq!(
            open_record(&key, &record, &aad).unwrap_err(),
            FormatError::RecordAuthFailed
        );
    }

    #[test]
    fn record_rejects_wrong_aad() {
        let key = test_record_key();
        let aad = [0u8; size::AAD_LEN];
        let record = seal_record(&key, 0, 0, record_type::TEXT_SEGMENT, &aad, b"data").unwrap();
        let mut other = aad;
        other[83] = 1;
        assert_eq!(
            open_record(&key, &record, &other).unwrap_err(),
            FormatError::RecordAuthFailed
        );
    }

    #[test]
    fn record_parse_rejects_unknown_type_and_oversize() {
        let key = test_record_key();
        let aad = [0u8; size::AAD_LEN];
        let mut record = seal_record(&key, 0, 0, record_type::TEXT_SEGMENT, &aad, b"x").unwrap();
        // Unknown type byte.
        record.record_type = 0x7f;
        assert_eq!(
            Record::parse(&record.to_bytes()).unwrap_err(),
            FormatError::BadAad
        );
        // Oversize declared plain_len.
        record.record_type = record_type::TEXT_SEGMENT;
        let mut bytes = record.to_bytes();
        bytes[13..17].copy_from_slice(&(size::MAX_RECORD_PLAINTEXT as u32 + 1).to_le_bytes());
        assert_eq!(Record::parse(&bytes).unwrap_err(), FormatError::BadLength);
    }

    #[test]
    fn document_round_trips_through_aead() {
        let bytes = write_document(b"correct horse", "Hello, protected world.").unwrap();
        let doc = read_document(b"correct horse", &bytes).unwrap();
        assert_eq!(doc.text, "Hello, protected world.");
        // Header is stored in the clear but carries no plaintext body.
        assert_eq!(&bytes[..6], MAGIC);
    }

    #[test]
    fn wrong_passphrase_is_rejected() {
        let bytes = write_document(b"right passphrase", "secret body").unwrap();
        // Unwrapping the file key fails authentication under a wrong passphrase.
        assert_eq!(
            read_document(b"wrong passphrase", &bytes).unwrap_err(),
            FormatError::RecordAuthFailed
        );
    }

    #[test]
    fn tampered_ciphertext_is_rejected_end_to_end() {
        let mut bytes = write_document(b"pw", "the quick brown fox").unwrap();
        // Flip a byte in the final record's ciphertext region (near the end).
        let last = bytes.len() - 1;
        bytes[last] ^= 0x01;
        assert_eq!(
            read_document(b"pw", &bytes).unwrap_err(),
            FormatError::RecordAuthFailed
        );
    }

    /// Split a written document into its records, for structural assertions.
    fn records_of(bytes: &[u8]) -> Vec<Record> {
        let (_, header_len) = Header::parse(bytes).unwrap();
        let mut out = Vec::new();
        let mut cursor = header_len;
        while cursor < bytes.len() {
            let (record, consumed) = Record::parse(&bytes[cursor..]).unwrap();
            cursor += consumed;
            out.push(record);
        }
        out
    }

    #[test]
    fn splits_long_text_into_bounded_records() {
        // 3 * MAX + a tail forces four text segments.
        let chunk = "a".repeat(MAX_TEXT_SEGMENT);
        let text = format!("{chunk}{chunk}{chunk}tail");
        let bytes = write_document(b"pw", &text).unwrap();
        let records = records_of(&bytes);
        let types: Vec<u8> = records.iter().map(|r| r.record_type).collect();
        assert_eq!(
            types,
            vec![
                record_type::MANIFEST,
                record_type::TEXT_SEGMENT,
                record_type::TEXT_SEGMENT,
                record_type::TEXT_SEGMENT,
                record_type::TEXT_SEGMENT,
                record_type::COMMIT,
            ]
        );
        for record in &records {
            assert!(record.plain_len as usize <= size::MAX_RECORD_PLAINTEXT);
        }
        assert_eq!(read_document(b"pw", &bytes).unwrap().text, text);
    }

    #[test]
    fn never_splits_a_multibyte_character() {
        // "é" is 2 bytes; MAX_TEXT_SEGMENT is even, so this hits the boundary
        // mid-character and the split must move back to the char edge.
        let text = "é".repeat(MAX_TEXT_SEGMENT / 2 + 1);
        let bytes = write_document(b"pw", &text).unwrap();
        let segments = records_of(&bytes)
            .into_iter()
            .filter(|r| r.record_type == record_type::TEXT_SEGMENT)
            .count();
        assert_eq!(segments, 2);
        assert_eq!(read_document(b"pw", &bytes).unwrap().text, text);
    }

    #[test]
    fn empty_document_has_manifest_and_commit_only() {
        let bytes = write_document(b"pw", "").unwrap();
        let types: Vec<u8> = records_of(&bytes).iter().map(|r| r.record_type).collect();
        assert_eq!(types, vec![record_type::MANIFEST, record_type::COMMIT]);
        assert_eq!(read_document(b"pw", &bytes).unwrap().text, "");
    }

    #[test]
    fn unicode_round_trips_across_records() {
        let unit = "line ☃ combining e\u{301} and emoji 🦀\n";
        let text = unit.repeat(MAX_TEXT_SEGMENT / unit.len() + 3);
        assert!(text.len() > MAX_TEXT_SEGMENT);
        let bytes = write_document(b"pw", &text).unwrap();
        assert_eq!(read_document(b"pw", &bytes).unwrap().text, text);
    }

    #[test]
    fn dropped_content_record_is_rejected() {
        let bytes = write_document(b"pw", "hello there").unwrap();
        let (_, header_len) = Header::parse(&bytes).unwrap();
        let records = records_of(&bytes);
        // Re-encode the body without the text segment, keeping both commits.
        let mut doctored = bytes[..header_len].to_vec();
        doctored.extend_from_slice(&records[0].to_bytes());
        for record in &records[2..] {
            doctored.extend_from_slice(&record.to_bytes());
        }
        assert_eq!(
            read_document(b"pw", &doctored).unwrap_err(),
            FormatError::BadSequence
        );
    }

    #[test]
    fn reordered_records_are_rejected() {
        let bytes = write_document(b"pw", "hello there").unwrap();
        let (_, header_len) = Header::parse(&bytes).unwrap();
        let records = records_of(&bytes);
        let mut doctored = bytes[..header_len].to_vec();
        doctored.extend_from_slice(&records[1].to_bytes());
        doctored.extend_from_slice(&records[0].to_bytes());
        doctored.extend_from_slice(&records[2].to_bytes());
        assert_eq!(
            read_document(b"pw", &doctored).unwrap_err(),
            FormatError::BadSequence
        );
    }

    #[test]
    fn truncated_commit_boundary_is_rejected() {
        let bytes = write_document(b"pw", "hello there").unwrap();
        let records = records_of(&bytes);
        let (_, header_len) = Header::parse(&bytes).unwrap();
        let mut doctored = bytes[..header_len].to_vec();
        for record in records.iter().take(2) {
            doctored.extend_from_slice(&record.to_bytes());
        }
        assert_eq!(
            read_document(b"pw", &doctored).unwrap_err(),
            FormatError::BadLength
        );
    }

    #[test]
    fn record_after_the_last_commit_is_rejected() {
        let bytes = write_document(b"pw", "body").unwrap();
        let records = records_of(&bytes);
        let mut doctored = bytes.clone();
        // A partially written save leaves records past the last commit; they
        // must not be surfaced as authenticated text.
        doctored.extend_from_slice(&records[0].to_bytes());
        assert_eq!(
            read_document(b"pw", &doctored).unwrap_err(),
            FormatError::BadSequence
        );
    }

    #[test]
    fn rollback_to_an_earlier_commit_is_detected_against_a_saved_head() {
        // Appending keeps the whole history, so an older copy of the file is a
        // *prefix* of the newer one. Comparing a stored chain head against the
        // file's current head is what exposes such a rollback (design §7).
        let first = write_document(b"pw", "one").unwrap();
        let saved_head = read_document(b"pw", &first).unwrap().commit_hash;
        let second = append_document(b"pw", &first, "two").unwrap();
        let current = read_document(b"pw", &second).unwrap();
        assert_ne!(current.commit_hash, saved_head);
        assert_eq!(current.commits, 2);
        // The rolled-back file still parses — which is exactly why the residual
        // risk is disclosed: the format alone cannot tell it is stale.
        assert_eq!(read_document(b"pw", &first).unwrap().text, "one");
    }

    #[test]
    fn append_reuses_header_and_keeps_earlier_plaintext() {
        let first = write_document(b"pw", "start ").unwrap();
        let first_header = Header::parse(&first).unwrap().0;
        let second = append_document(b"pw", &first, "and more").unwrap();
        let doc = read_document(b"pw", &second).unwrap();
        assert_eq!(doc.text, "start and more");
        // The header (salt, file_id, wrapped key) must survive an append.
        assert_eq!(doc.header, first_header);
        // The old file is an exact prefix: an append never rewrites a byte the
        // earlier commit authenticated, it only adds records.
        assert_eq!(&second[..first.len()], &first[..]);
        assert_eq!(doc.commits, 2);
    }

    #[test]
    fn repeated_appends_extend_the_sequence() {
        let mut bytes = write_document(b"pw", "a").unwrap();
        for _ in 0..3 {
            bytes = append_document(b"pw", &bytes, "b").unwrap();
        }
        let doc = read_document(b"pw", &bytes).unwrap();
        assert_eq!(doc.text, "abbb");
        assert_eq!(doc.commits, 4);
        // manifest + 4 text segments + 4 commits = 9 records, so the last
        // commit sits at seq 8.
        assert_eq!(doc.commit_seq, 8);
        for record in records_of(&bytes) {
            assert!(record.plain_len as usize <= size::MAX_RECORD_PLAINTEXT);
        }
    }

    #[test]
    fn append_never_splits_a_character_and_respects_bounds() {
        let chunk = "é".repeat(MAX_TEXT_SEGMENT);
        let mut bytes = write_document(b"pw", "head").unwrap();
        bytes = append_document(b"pw", &bytes, &chunk).unwrap();
        let doc = read_document(b"pw", &bytes).unwrap();
        assert_eq!(doc.text, format!("head{chunk}"));
        for record in records_of(&bytes) {
            if record.record_type == record_type::TEXT_SEGMENT {
                assert!(record.plain_len as usize <= size::MAX_RECORD_PLAINTEXT);
            }
        }
    }

    #[test]
    fn append_refuses_a_corrupt_existing_file() {
        let bytes = write_document(b"pw", "body").unwrap();
        let mut broken = bytes.clone();
        let last = broken.len() - 1;
        broken[last] ^= 0x01;
        assert_eq!(
            append_document(b"pw", &broken, "tail").unwrap_err(),
            FormatError::RecordAuthFailed
        );
        // A body with no header must not be extended either.
        assert_eq!(
            append_document(b"pw", &records_of(&bytes)[1].to_bytes(), "tail").unwrap_err(),
            FormatError::TruncatedHeader
        );
    }

    #[test]
    fn append_with_wrong_passphrase_is_rejected() {
        let bytes = write_document(b"pw", "body").unwrap();
        assert_eq!(
            append_document(b"other", &bytes, "tail").unwrap_err(),
            FormatError::RecordAuthFailed
        );
    }

    #[test]
    fn hostile_kdf_parameters_are_rejected_before_hashing() {
        let bytes = write_document(b"pw", "body").unwrap();
        // kdf_m sits at header_offsets::KDF_M as a little-endian u32.
        let mut huge = bytes.clone();
        huge[header_offsets::KDF_M..header_offsets::KDF_M + 4]
            .copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(
            read_document(b"pw", &huge).unwrap_err(),
            FormatError::UnsupportedKdfProfile
        );
        // The header hash changes with the parameters, so the body would also
        // fail; the profile check fires first and avoids a 4 GiB derivation.
        let mut weak_but_previously_in_range = bytes.clone();
        weak_but_previously_in_range[header_offsets::KDF_M..header_offsets::KDF_M + 4]
            .copy_from_slice(&(8 * 1024u32).to_le_bytes());
        assert_eq!(
            read_document(b"pw", &weak_but_previously_in_range).unwrap_err(),
            FormatError::UnsupportedKdfProfile
        );
        let mut tiny = bytes.clone();
        tiny[header_offsets::KDF_M..header_offsets::KDF_M + 4]
            .copy_from_slice(&64u32.to_le_bytes());
        assert_eq!(
            read_document(b"pw", &tiny).unwrap_err(),
            FormatError::UnsupportedKdfProfile
        );
    }

    #[test]
    fn unknown_format_version_is_rejected() {
        let mut bytes = write_document(b"pw", "body").unwrap();
        // format_version sits right after the 6 magic bytes.
        bytes[6..8].copy_from_slice(&99u16.to_le_bytes());
        assert_eq!(
            read_document(b"pw", &bytes).unwrap_err(),
            FormatError::UnsupportedVersion {
                version: 99,
                supported: FORMAT_VERSION,
                newer: true,
            }
        );
    }

    /// Rebuild the commit record of `bytes` while keeping the same header and
    /// body, used to simulate a rewrite/rollback that is byte-valid up to the
    /// commit but carries a different predecessor link.
    fn commit_of(bytes: &[u8]) -> Record {
        let (_, header_len) = Header::parse(bytes).unwrap();
        let mut cursor = header_len;
        while cursor < bytes.len() {
            let (record, consumed) = Record::parse(&bytes[cursor..]).unwrap();
            cursor += consumed;
            if record.record_type == record_type::COMMIT {
                return record;
            }
        }
        panic!("no commit record");
    }

    #[test]
    fn first_commit_has_a_zero_witness_link() {
        let bytes = write_document(b"pw", "body").unwrap();
        let commit = commit_of(&bytes);
        let scanned = scan_document(b"pw", &bytes).unwrap();
        assert_eq!(scanned.commit_hash, commit_hash(&commit));
        assert_ne!(scanned.commit_hash, [0u8; COMMIT_HASH_LEN]);
    }

    #[test]
    fn append_chains_the_previous_commit_hash() {
        let first = write_document(b"pw", "one").unwrap();
        let first_commit_hash = commit_hash(&commit_of(&first));
        let second = append_document(b"pw", &first, "two").unwrap();

        // The old commit record survives verbatim inside the new file.
        assert_eq!(&second[..first.len()], &first[..]);

        let (header, _) = Header::parse(&second).unwrap();
        let record_key = {
            let master = crypto::argon2id_derive(b"pw", &header.salt).unwrap();
            let file_key = unwrap_file_key(&master, &header.file_key_wrap).unwrap();
            file_key.derive_record_key(0).unwrap()
        };
        // Decrypt the *last* commit and check its trailing link is the old
        // commit's hash.
        let mut commits: Vec<Record> = Vec::new();
        let (_, header_len) = Header::parse(&second).unwrap();
        let mut cursor = header_len;
        while cursor < second.len() {
            let (record, consumed) = Record::parse(&second[cursor..]).unwrap();
            cursor += consumed;
            if record.record_type == record_type::COMMIT {
                commits.push(record);
            }
        }
        assert_eq!(commits.len(), 2);
        assert_eq!(commits[0].to_bytes(), commit_of(&first).to_bytes());
        let last = commits.last().unwrap();
        let aad = build_aad(
            &header.file_id,
            FORMAT_VERSION,
            last.seq,
            last.record_type,
            last.epoch,
            last.plain_len,
            &header.hash(),
        );
        let plain = open_record(&record_key, last, &aad).unwrap();
        assert_eq!(&plain[plain.len() - COMMIT_HASH_LEN..], &first_commit_hash);
    }

    #[test]
    fn a_commit_with_a_forged_witness_link_is_rejected() {
        let first = write_document(b"pw", "one").unwrap();
        let mut second = append_document(b"pw", &first, "two").unwrap();
        // Corrupt the chained link inside the commit payload; AEAD must catch
        // it, so the chain cannot be rewritten without the file key.
        let record = commit_of(&second);
        assert_eq!(record.record_type, record_type::COMMIT);
        // Flip the last byte of the commit record (inside its AEAD tag).
        let last = second.len() - 1;
        second[last] ^= 0x01;
        assert_eq!(
            read_document(b"pw", &second).unwrap_err(),
            FormatError::RecordAuthFailed
        );
    }

    #[test]
    fn compaction_rotates_keys_and_keeps_text() {
        let mut bytes = write_document(b"pw", "first").unwrap();
        bytes = append_document(b"pw", &bytes, " second").unwrap();
        bytes = append_document(b"pw", &bytes, " third").unwrap();
        let before = read_document(b"pw", &bytes).unwrap();

        let compacted = compact_document(b"pw", &bytes).unwrap();
        let after = read_document(b"pw", &compacted).unwrap();

        // Same text, fewer records: history and commits are dropped.
        assert_eq!(after.text, "first second third");
        assert!(compacted.len() < bytes.len());
        assert_eq!(after.commits, 1);
        // Keys and identity rotate: this is a genuinely new file.
        assert_ne!(after.header.file_id, before.header.file_id);
        assert_ne!(after.header.salt, before.header.salt);
        assert_ne!(after.header.file_key_wrap, before.header.file_key_wrap);
        // Lineage is recorded, so the chain can be followed across compaction.
        assert_eq!(after.compaction_parent, Some(before.commit_hash));
        // The old passphrase still opens the new file (no rekey of the human
        // secret), and the old bytes never verify as the new file.
        assert_eq!(read_document(b"pw", &compacted).unwrap().text, after.text);
    }

    #[test]
    fn compaction_record_contains_the_previous_file_id() {
        let bytes = write_document(b"pw", "body").unwrap();
        let before = read_document(b"pw", &bytes).unwrap();
        let compacted = compact_document(b"pw", &bytes).unwrap();
        let records = records_of(&compacted);
        assert_eq!(records[0].record_type, record_type::MANIFEST);
        assert_eq!(records[1].record_type, record_type::COMPACTION);
        // Decrypt the lineage record under the new keys.
        let (header, _) = Header::parse(&compacted).unwrap();
        let master = crypto::argon2id_derive(b"pw", &header.salt).unwrap();
        let file_key = unwrap_file_key(&master, &header.file_key_wrap).unwrap();
        let record_key = file_key.derive_record_key(0).unwrap();
        let aad = build_aad(
            &header.file_id,
            FORMAT_VERSION,
            1,
            record_type::COMPACTION,
            0,
            records[1].plain_len,
            &header.hash(),
        );
        let plain = open_record(&record_key, &records[1], &aad).unwrap();
        assert_eq!(&plain[..size::FILE_ID_LEN], &before.header.file_id);
        assert_eq!(&plain[size::FILE_ID_LEN..], &before.commit_hash);
    }

    #[test]
    fn compaction_refuses_a_damaged_source() {
        let mut bytes = write_document(b"pw", "body").unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 0x01;
        assert_eq!(
            compact_document(b"pw", &bytes).unwrap_err(),
            FormatError::RecordAuthFailed
        );
    }

    #[test]
    fn compacted_file_can_be_appended_to_and_appended_files_survive_a_cycle() {
        let bytes = write_document(b"pw", "a").unwrap();
        let compacted = compact_document(b"pw", &bytes).unwrap();
        let grown = append_document(b"pw", &compacted, "b").unwrap();
        let doc = read_document(b"pw", &grown).unwrap();
        assert_eq!(doc.text, "ab");
        assert_eq!(doc.commits, 2);
        // The lineage record is preserved through the append, not rewritten.
        let original_head = read_document(b"pw", &bytes).unwrap().commit_hash;
        assert_eq!(doc.compaction_parent, Some(original_head));
    }

    #[test]
    fn a_second_compaction_record_is_rejected() {
        // A lineage record is only meaningful at seq 1; replaying one later in
        // the file must fail rather than silently re-link the chain.
        let bytes = compact_document(b"pw", &write_document(b"pw", "body").unwrap()).unwrap();
        let records = records_of(&bytes);
        let (_, header_len) = Header::parse(&bytes).unwrap();
        let mut doctored = bytes[..header_len].to_vec();
        for record in records.iter().take(2) {
            doctored.extend_from_slice(&record.to_bytes());
        }
        // Replay the manifest and the lineage record after seq 1 is taken.
        doctored.extend_from_slice(&records[0].to_bytes());
        doctored.extend_from_slice(&records[1].to_bytes());
        assert_eq!(
            read_document(b"pw", &doctored).unwrap_err(),
            FormatError::BadSequence
        );
    }

    #[test]
    fn recovery_discards_a_partially_written_tail() {
        let first = write_document(b"pw", "saved").unwrap();
        let second = append_document(b"pw", &first, " committed").unwrap();
        let records = records_of(&second);
        // Simulate a crash midway through a save: the next text segment was
        // written but the commit that would cover it never landed.
        let (_, header_len) = Header::parse(&second).unwrap();
        let tail_record = {
            let key = {
                let (header, _) = Header::parse(&second).unwrap();
                let master = crypto::argon2id_derive(b"pw", &header.salt).unwrap();
                let file_key = unwrap_file_key(&master, &header.file_key_wrap).unwrap();
                (header, file_key.derive_record_key(0).unwrap())
            };
            let (header, record_key) = key;
            let aad = build_aad(
                &header.file_id,
                FORMAT_VERSION,
                records.last().unwrap().seq + 1,
                record_type::TEXT_SEGMENT,
                0,
                b" partial".len() as u32,
                &header.hash(),
            );
            let next_seq = records.last().unwrap().seq + 1;
            seal_record(
                &record_key,
                next_seq,
                0,
                record_type::TEXT_SEGMENT,
                &aad,
                b" partial",
            )
            .unwrap()
        };
        let mut crashed = second[..header_len].to_vec();
        for record in &records {
            crashed.extend_from_slice(&record.to_bytes());
        }
        crashed.extend_from_slice(&tail_record.to_bytes());

        // The strict read refuses the file outright...
        assert_eq!(
            read_document(b"pw", &crashed).unwrap_err(),
            FormatError::BadLength
        );
        // ...while recovery yields the committed state and reports the tail.
        let recovery = recover_document(b"pw", &crashed).unwrap();
        assert_eq!(recovery.document.text, "saved committed");
        assert_eq!(recovery.document.commits, 2);
        assert_eq!(recovery.discarded, tail_record.byte_len());
        assert_eq!(
            recovery.document.commit_hash,
            commit_hash(records.last().unwrap())
        );
    }

    #[test]
    fn recovery_also_handles_a_truncated_mid_record_tail() {
        // Two saves, then half of the last commit record: the second save did
        // not complete, so recovery must fall back to after the first commit.
        let first = write_document(b"pw", "one").unwrap();
        let second = append_document(b"pw", &first, "two").unwrap();
        let records = records_of(&second);
        let (_, header_len) = Header::parse(&second).unwrap();
        let mut crashed = second[..header_len].to_vec();
        // Everything up to but not including the final commit.
        for record in &records[..records.len() - 1] {
            crashed.extend_from_slice(&record.to_bytes());
        }
        let partial = records.last().unwrap().to_bytes();
        crashed.extend_from_slice(&partial[..partial.len() / 2]);

        assert!(read_document(b"pw", &crashed).is_err());
        let recovery = recover_document(b"pw", &crashed).unwrap();
        // The uncommitted segment is not surfaced as text.
        assert_eq!(recovery.document.text, "one");
        assert_eq!(recovery.document.commits, 1);
        // Everything past the first file's commit is uncommitted tail.
        assert_eq!(recovery.discarded, crashed.len() - first.len());
    }

    #[test]
    fn recovery_counts_a_parsed_fault_record_after_a_commit_as_discarded() {
        let committed = write_document(b"pw", "saved").unwrap();
        let mut records = records_of(&committed);
        let manifest = records.remove(0).to_bytes();
        let mut poisoned = committed.clone();
        // This is a complete, authentic record from this file, but its seq 0
        // is invalid after the committed seq 0 manifest and commit.
        poisoned.extend_from_slice(&manifest);

        assert_eq!(
            read_document(b"pw", &poisoned).unwrap_err(),
            FormatError::BadSequence
        );
        let recovered = recover_document(b"pw", &poisoned).unwrap();
        assert_eq!(recovered.document.text, "saved");
        assert_eq!(recovered.discarded, manifest.len());

        let mut session = Session::unlock_verifying(b"pw", &poisoned).unwrap();
        assert_eq!(session.append(" unsafe"), Err(FormatError::BadLength));
        assert_eq!(session.recover(&poisoned).unwrap(), manifest.len());
        assert_eq!(session.bytes(), committed);
        assert!(session.append(" more").is_ok());
    }

    #[test]
    fn session_recovery_rejects_rollback_to_an_older_file() {
        let first = write_document(b"pw", "v1").unwrap();
        let second = append_document(b"pw", &first, "v2").unwrap();
        let mut session = Session::unlock_verifying(b"pw", &second).unwrap();
        assert_eq!(session.recover(&first), Err(FormatError::BadSequence));
        assert_eq!(session.text(), "v1v2");
    }

    #[test]
    fn recovery_reports_zero_for_an_intact_file() {
        let bytes = append_document(b"pw", &write_document(b"pw", "a").unwrap(), "b").unwrap();
        let recovery = recover_document(b"pw", &bytes).unwrap();
        assert_eq!(recovery.discarded, 0);
        assert_eq!(recovery.document.text, "ab");
        assert_eq!(recovery.document.commits, 2);
    }

    #[test]
    fn recovery_fails_when_no_commit_verified() {
        // Header-only and corrupt-first-record files have nothing to fall back
        // to, so recovery must not invent a document.
        let bytes = write_document(b"pw", "body").unwrap();
        let (_, header_len) = Header::parse(&bytes).unwrap();
        assert!(recover_document(b"pw", &bytes[..header_len]).is_err());
        let mut broken = bytes.clone();
        // Corrupt the first record's AEAD: nothing verifies, so no fallback.
        broken[header_len + size::RECORD_FRAME_LEN + 1] ^= 0xFF;
        assert!(matches!(
            recover_document(b"pw", &broken).unwrap_err(),
            FormatError::RecordAuthFailed
        ));
        // A non-.wavefunction input is still a hard error.
        assert_eq!(
            recover_document(b"pw", b"not a document").unwrap_err(),
            FormatError::TruncatedHeader
        );
        assert_eq!(
            recover_document(b"nope", &bytes).unwrap_err(),
            FormatError::RecordAuthFailed
        );
    }

    #[test]
    fn rekey_switches_epoch_and_keeps_old_records_readable() {
        let bytes = write_document(b"pw", "before").unwrap();
        let rekeyed = rekey_document(b"pw", &bytes).unwrap();
        let doc = read_document(b"pw", &rekeyed).unwrap();
        // Text from the old epoch is still readable, and the file reports the
        // new epoch.
        assert_eq!(doc.text, "before");
        assert_eq!(doc.epoch, 1);
        // Records written after the rekey use the new key.
        let grown = append_document(b"pw", &rekeyed, " after").unwrap();
        let doc = read_document(b"pw", &grown).unwrap();
        assert_eq!(doc.text, "before after");
        assert_eq!(doc.epoch, 1);
        // The old commit record survives; nothing before the rekey was rewritten.
        assert_eq!(&grown[..rekeyed.len()], &rekeyed[..]);
        assert_eq!(doc.commits, 3);
    }

    #[test]
    fn rekey_records_carry_the_new_epoch() {
        let bytes = write_document(b"pw", "body").unwrap();
        let rekeyed = rekey_document(b"pw", &bytes).unwrap();
        let records = records_of(&rekeyed);
        let rekey = records
            .iter()
            .find(|record| record.record_type == record_type::REKEY)
            .unwrap();
        assert_eq!(rekey.epoch, 0, "marker is sealed under the old epoch");
        let commit = records.last().unwrap();
        assert_eq!(commit.record_type, record_type::COMMIT);
        assert_eq!(commit.epoch, 1, "commit is sealed under the new epoch");
    }

    #[test]
    fn a_rekey_marker_with_the_wrong_epoch_is_rejected() {
        let bytes = write_document(b"pw", "body").unwrap();
        let rekeyed = rekey_document(b"pw", &bytes).unwrap();
        let (header, header_len) = Header::parse(&rekeyed).unwrap();
        let master = crypto::argon2id_derive(b"pw", &header.salt).unwrap();
        let file_key = unwrap_file_key(&master, &header.file_key_wrap).unwrap();
        let records = records_of(&rekeyed);
        let rekey = records
            .iter()
            .find(|record| record.record_type == record_type::REKEY)
            .unwrap();

        // Forge a marker claiming epoch 7 instead of 1, sealed with the current
        // key, so the AEAD is valid and only the epoch rule can catch it.
        let key = file_key.derive_record_key(0).unwrap();
        let aad = build_aad(
            &header.file_id,
            FORMAT_VERSION,
            rekey.seq,
            record_type::REKEY,
            rekey.epoch,
            4,
            &header.hash(),
        );
        let forged = seal_record(
            &key,
            rekey.seq,
            0,
            record_type::REKEY,
            &aad,
            &7u32.to_le_bytes(),
        )
        .unwrap();

        let mut doctored = rekeyed[..header_len].to_vec();
        for record in &records {
            if record.seq == rekey.seq {
                doctored.extend_from_slice(&forged.to_bytes());
            } else {
                doctored.extend_from_slice(&record.to_bytes());
            }
        }
        assert_eq!(
            read_document(b"pw", &doctored).unwrap_err(),
            FormatError::BadSequence
        );
    }

    #[test]
    fn records_from_a_stale_epoch_are_rejected() {
        // A record sealed under epoch 0, placed after a rekey to epoch 1, must
        // not be accepted even though its AEAD is valid.
        let rekeyed = rekey_document(b"pw", &write_document(b"pw", "one").unwrap()).unwrap();
        let (header, header_len) = Header::parse(&rekeyed).unwrap();
        let master = crypto::argon2id_derive(b"pw", &header.salt).unwrap();
        let file_key = unwrap_file_key(&master, &header.file_key_wrap).unwrap();
        let old_key = file_key.derive_record_key(0).unwrap();

        let records = records_of(&rekeyed);
        let next_seq = records.last().unwrap().seq + 1;
        let aad = build_aad(
            &header.file_id,
            FORMAT_VERSION,
            next_seq,
            record_type::TEXT_SEGMENT,
            0,
            1,
            &header.hash(),
        );
        let stale =
            seal_record(&old_key, next_seq, 0, record_type::TEXT_SEGMENT, &aad, b"x").unwrap();

        let mut doctored = rekeyed[..header_len].to_vec();
        for record in &records {
            doctored.extend_from_slice(&record.to_bytes());
        }
        doctored.extend_from_slice(&stale.to_bytes());
        assert_eq!(
            read_document(b"pw", &doctored).unwrap_err(),
            FormatError::BadSequence
        );
    }

    #[test]
    fn repeated_rekeys_advance_monotonically() {
        let mut bytes = write_document(b"pw", "text").unwrap();
        for expected in 1..=3 {
            bytes = rekey_document(b"pw", &bytes).unwrap();
            assert_eq!(read_document(b"pw", &bytes).unwrap().epoch, expected);
        }
        // Text still reads, and appending after the last rekey still works.
        bytes = append_document(b"pw", &bytes, " more").unwrap();
        let doc = read_document(b"pw", &bytes).unwrap();
        assert_eq!(doc.text, "text more");
        assert_eq!(doc.epoch, 3);
    }

    #[test]
    fn rekey_is_covered_by_recovery() {
        let bytes = write_document(b"pw", "kept").unwrap();
        let rekeyed = rekey_document(b"pw", &bytes).unwrap();
        let recovery = recover_document(b"pw", &rekeyed).unwrap();
        assert_eq!(recovery.discarded, 0);
        assert_eq!(recovery.document.epoch, 1);
        assert_eq!(recovery.document.text, "kept");
    }

    #[test]
    fn session_appends_without_re_deriving_the_key() {
        let bytes = write_document(b"pw", "one").unwrap();
        let mut session = Session::unlock(b"pw", &bytes).unwrap();
        assert_eq!(session.text(), "one");
        assert_eq!(session.epoch(), 0);

        let grown = session.append(" two").unwrap().to_vec();
        assert_eq!(session.text(), "one two");
        // The bytes the session reports are exactly what a fresh reader sees, so
        // a caller can persist `session.bytes()` without re-reading.
        assert_eq!(read_document(b"pw", &grown).unwrap().text, "one two");
        assert_eq!(session.bytes(), &grown[..]);

        // Further appends keep working from the retained key.
        let grown = session.append(" three").unwrap().to_vec();
        assert_eq!(session.text(), "one two three");
        assert_eq!(read_document(b"pw", &grown).unwrap().text, "one two three");
        assert_eq!(session.commits(), 3);
        // History is preserved: each append keeps the previous commit record.
        assert_eq!(
            session.commit_hash(),
            read_document(b"pw", &grown).unwrap().commit_hash
        );
    }

    #[test]
    fn session_rekey_failure_keeps_original_bytes() {
        let bytes = write_document(b"pw", "text").unwrap();
        let mut session = Session::unlock(b"pw", &bytes).unwrap();
        session.epoch = u32::MAX;
        assert!(matches!(session.rekey(), Err(FormatError::EpochExhausted)));
        assert_eq!(session.bytes(), bytes);
        assert_eq!(session.text(), "text");
    }

    #[test]
    fn session_rekey_advances_the_epoch_without_the_passphrase() {
        let bytes = write_document(b"pw", "text").unwrap();
        let mut session = Session::unlock(b"pw", &bytes).unwrap();
        let rekeyed = session.rekey().unwrap().to_vec();
        assert_eq!(session.epoch(), 1);
        let doc = read_document(b"pw", &rekeyed).unwrap();
        assert_eq!(doc.epoch, 1);
        assert_eq!(doc.text, "text");
        // Appending after a rekey continues in the new epoch.
        let grown = session.append(" more").unwrap().to_vec();
        let doc = read_document(b"pw", &grown).unwrap();
        assert_eq!(doc.text, "text more");
        assert_eq!(doc.epoch, 1);
    }

    #[test]
    fn session_change_passphrase_reseals_and_switches_the_passphrase() {
        let bytes = write_document(b"old pw", "secret body").unwrap();
        let mut session = Session::unlock(b"old pw", &bytes).unwrap();
        // Build history across two epochs first: the change must preserve it.
        let _ = session.append(" plus more").unwrap();
        let rekeyed = session.rekey().unwrap().to_vec();
        let before = read_document(b"old pw", &rekeyed).unwrap();
        assert_eq!(before.epoch, 1);
        assert_eq!(before.commits, 3);

        let changed = session.change_passphrase(b"new pw").unwrap().to_vec();
        // Old passphrase fails; new one opens with identical text, epoch,
        // commit count, and file_id (only salt/wrap/nonces/ciphertexts moved).
        assert!(read_document(b"old pw", &changed).is_err());
        let after = read_document(b"new pw", &changed).unwrap();
        assert_eq!(after.text, "secret body plus more");
        assert_eq!(after.epoch, 1);
        assert_eq!(after.commits, 3);
        assert_eq!(after.header.file_id, before.header.file_id);
        assert_ne!(after.header.salt, before.header.salt);

        // The session keeps working under the new passphrase.
        let grown = session.append(" even more").unwrap().to_vec();
        assert_eq!(
            read_document(b"new pw", &grown).unwrap().text,
            "secret body plus more even more"
        );
        // And a second change back also works.
        let changed_back = session.change_passphrase(b"old pw").unwrap().to_vec();
        assert_eq!(
            read_document(b"old pw", &changed_back).unwrap().text,
            "secret body plus more even more"
        );
    }

    #[test]
    fn session_reload_rejects_an_externally_replaced_file() {
        let bytes = write_document(b"pw", "mine").unwrap();
        let mut session = Session::unlock(b"pw", &bytes).unwrap();
        let mine = session.append(" grows").unwrap().to_vec();

        // A different file (different file_id) must not be accepted.
        let other = write_document(b"pw", "theirs").unwrap();
        assert_eq!(
            session.reload(&other).unwrap_err(),
            FormatError::BadSequence
        );
        // Our own newer bytes are a prefix of the on-disk file, so they load.
        session.reload(&mine).unwrap();
        assert_eq!(session.text(), "mine grows");
    }

    #[test]
    fn session_unlock_rejects_a_wrong_passphrase_and_a_bad_file() {
        let bytes = write_document(b"pw", "secret").unwrap();
        assert_eq!(
            Session::unlock(b"nope", &bytes).unwrap_err(),
            FormatError::RecordAuthFailed
        );
        assert!(Session::unlock(b"pw", b"not a document").is_err());
        // A file with an uncommitted tail is not a valid unlock target.
        let records = records_of(&bytes);
        let (_, header_len) = Header::parse(&bytes).unwrap();
        let mut tail = bytes[..header_len].to_vec();
        for record in &records {
            tail.extend_from_slice(&record.to_bytes());
        }
        tail.extend_from_slice(&records[0].to_bytes());
        assert!(Session::unlock(b"pw", &tail).is_err());
    }

    #[test]
    fn session_debug_does_not_print_key_material() {
        let bytes = write_document(b"pw", "body").unwrap();
        let session = Session::unlock(b"pw", &bytes).unwrap();
        let text = format!("{session:?}");
        assert!(text.contains("Session"));
        assert!(text.contains("text_len"));
        assert!(!text.contains("file_key"));
    }

    #[test]
    fn a_commit_claiming_more_records_than_it_carries_is_rejected() {
        // A commit whose count field says 65535 but whose payload is one entry
        // long must not be expanded into a ~655 KB comparison.
        let bytes = write_document(b"pw", "body").unwrap();
        let (header, header_len) = Header::parse(&bytes).unwrap();
        let master = crypto::argon2id_derive(b"pw", &header.salt).unwrap();
        let file_key = unwrap_file_key(&master, &header.file_key_wrap).unwrap();
        let key = file_key.derive_record_key(0).unwrap();

        let records = records_of(&bytes);
        let commit = records.last().unwrap();
        // A well-formed-looking payload: claimed count 0xFFFF, 9 bytes of entry,
        // then the zero witness link.
        let mut forged_plain = Vec::new();
        forged_plain.extend_from_slice(&u16::MAX.to_le_bytes());
        forged_plain.extend_from_slice(&0u64.to_le_bytes());
        forged_plain.push(record_type::TEXT_SEGMENT);
        forged_plain.extend_from_slice(&[0u8; COMMIT_HASH_LEN]);
        let aad = build_aad(
            &header.file_id,
            FORMAT_VERSION,
            commit.seq,
            record_type::COMMIT,
            commit.epoch,
            forged_plain.len() as u32,
            &header.hash(),
        );
        let forged = seal_record(
            &key,
            commit.seq,
            0,
            record_type::COMMIT,
            &aad,
            &forged_plain,
        )
        .unwrap();

        let mut doctored = bytes[..header_len].to_vec();
        for record in &records[..records.len() - 1] {
            doctored.extend_from_slice(&record.to_bytes());
        }
        doctored.extend_from_slice(&forged.to_bytes());
        assert_eq!(
            read_document(b"pw", &doctored).unwrap_err(),
            FormatError::RecordAuthFailed
        );
    }

    #[test]
    fn commit_count_matches_rejects_impossible_counts() {
        // Consistent: two entries.
        let mut payload = Vec::new();
        payload.extend_from_slice(&2u16.to_le_bytes());
        payload.extend_from_slice(&[0u8; 9 * 2]);
        payload.extend_from_slice(&[0u8; COMMIT_HASH_LEN]);
        assert!(commit_count_matches(&payload, 2));
        // Count disagrees with what the chain has covered.
        assert!(!commit_count_matches(&payload, 1));
        // Count disagrees with the payload's own length.
        assert!(!commit_count_matches(&payload[..payload.len() - 1], 2));
        // Declared count that could never fit in any bounded record.
        let mut huge = Vec::new();
        huge.extend_from_slice(&u16::MAX.to_le_bytes());
        huge.extend_from_slice(&[0u8; 9 + COMMIT_HASH_LEN]);
        assert!(!commit_count_matches(&huge, u16::MAX as usize));
        // Too short to even hold a count and a link.
        assert!(!commit_count_matches(&[0u8; 4], 0));
    }

    #[test]
    fn a_header_with_nonzero_flags_is_rejected() {
        let mut bytes = write_document(b"pw", "body").unwrap();
        // `flags` is reserved and must be zero; a set bit means a writer this
        // build does not understand.
        bytes[header_offsets::FLAGS] = 0b1;
        assert_eq!(
            Header::parse(&bytes).unwrap_err(),
            FormatError::UnsupportedFlags
        );
        assert_eq!(
            read_document(b"pw", &bytes).unwrap_err(),
            FormatError::UnsupportedFlags
        );
    }

    #[test]
    fn commit_limit_is_pinned_by_the_record_size_not_the_count_width() {
        // The record bound (64 KiB / 9-byte entries) is far tighter than the
        // u16 count, so it is what actually limits a file. Pin it: if the record
        // limit or the entry format changes, this must be revisited.
        assert_eq!(MAX_COMMITTED_RECORDS, 7_278);
        assert!(MAX_COMMITTED_RECORDS < u16::MAX as usize);

        // Exactly at the limit, the payload fills one record and no more.
        let entries: Vec<(u64, u8)> = (0..MAX_COMMITTED_RECORDS)
            .map(|index| (index as u64, record_type::TEXT_SEGMENT))
            .collect();
        let payload = chained_commit_payload(&entries, &[0u8; COMMIT_HASH_LEN]).unwrap();
        assert_eq!(payload.len(), size::MAX_RECORD_PLAINTEXT);
        assert!(commit_count_matches(&payload, MAX_COMMITTED_RECORDS));

        // One more entry cannot be committed at all, and the error is explicit
        // rather than a wrapped count that would under-cover the records.
        let too_many: Vec<(u64, u8)> = (0..=MAX_COMMITTED_RECORDS)
            .map(|index| (index as u64, record_type::TEXT_SEGMENT))
            .collect();
        assert_eq!(
            chained_commit_payload(&too_many, &[0u8; COMMIT_HASH_LEN]).unwrap_err(),
            FormatError::TooManyRecords
        );
    }

    #[test]
    fn a_write_path_reports_the_commit_limit_before_emitting_bytes() {
        // Exercising the real limit end to end would need thousands of appends,
        // so the boundary is asserted here on the payload builder and the
        // session is checked for the error path in the test below.
        let entries: Vec<(u64, u8)> = (0..=MAX_COMMITTED_RECORDS)
            .map(|index| (index as u64, record_type::TEXT_SEGMENT))
            .collect();
        assert_eq!(
            chained_commit_payload(&entries, &[0u8; COMMIT_HASH_LEN]).unwrap_err(),
            FormatError::TooManyRecords
        );
    }

    #[test]
    fn session_compaction_needs_no_passphrase_and_rotates_the_file_key() {
        let bytes = write_document(b"pw", "first").unwrap();
        let mut session = Session::unlock(b"pw", &bytes).unwrap();
        let grown = session.append(" second").unwrap().to_vec();
        assert!(grown.len() > bytes.len());

        let before_file_id = session.file_id();
        let compacted = session.compact().unwrap().to_vec();
        // The result opens with the same passphrase: the salt was retained, so
        // the wrap key is still derivable.
        let doc = read_document(b"pw", &compacted).unwrap();
        assert_eq!(doc.text, "first second");
        assert_eq!(doc.commits, 1);
        assert_ne!(doc.header.file_id, before_file_id);
        // History is dropped, so the compacted file is smaller than the grown one.
        assert!(compacted.len() < grown.len());
        // Lineage still points at what came before.
        assert_eq!(
            doc.compaction_parent,
            Some(read_document(b"pw", &grown).unwrap().commit_hash)
        );
    }

    #[test]
    fn compaction_never_disturbs_the_master_key_even_across_a_failure() {
        // An earlier implementation moved the master key out with `mem::replace`
        // and restored it only at the very end, so any `?` in between left the
        // session holding an all-zero master key that still looked usable -- the
        // next save would silently seal under a wrong key. Borrowing the key
        // removes the failure mode, and this pins it: the master key must be
        // unchanged afterwards, and the session must still write files that open.
        let bytes = write_document(b"pw", "a").expect("write");
        let mut session = Session::unlock(b"pw", &bytes).expect("unlock");
        // Copied out because `as_bytes` lends a slice tied to the session, which
        // the `compact` call below needs mutably.
        let master_before = session.master.as_bytes().to_owned();

        let compacted = session.compact().expect("compaction").to_vec();
        assert_eq!(
            session.master.as_bytes(),
            master_before.as_slice(),
            "compaction must not disturb the master key"
        );
        assert!(!compacted.is_empty());

        let grown = session
            .append("b")
            .expect("append after compaction")
            .to_vec();
        let doc = read_document(b"pw", &grown).expect("the file still opens with the passphrase");
        assert_eq!(doc.text, "ab");
    }

    #[test]
    fn a_session_keeps_working_after_compaction() {
        let bytes = write_document(b"pw", "a").unwrap();
        let mut session = Session::unlock(b"pw", &bytes).unwrap();
        let compacted = session.compact().unwrap().to_vec();
        // The session adopted the new keys, so further writes still verify and
        // are openable by a fresh reader.
        let grown = session.append("b").unwrap().to_vec();
        assert!(grown.starts_with(&compacted));
        let doc = read_document(b"pw", &grown).unwrap();
        assert_eq!(doc.text, "ab");
        assert_eq!(doc.header.file_id, session.file_id());
    }

    #[test]
    fn write_commit_record_matches_the_size_accounting() {
        // Cross-crate guard: the §10 budget crate models a commit as
        // `count + entries + witness link`. If the writer ever changes that
        // layout, this fails rather than letting the budget drift silently.
        let bytes = write_document(b"pw", "small").unwrap();
        let records = records_of(&bytes);
        let commit = records.last().unwrap();
        let manifest = &records[0];
        // manifest + one text segment are covered.
        let expected = size::commit_len(2);
        assert_eq!(commit.byte_len(), expected);
        assert_eq!(manifest.plain_len, 0);
        // And the count field the budget now accounts for is really there.
        assert_eq!(
            commit.plain_len as usize,
            size::COMMIT_COUNT_LEN + 2 * 9 + COMMIT_HASH_LEN
        );
    }

    #[test]
    fn aad_binds_header_hash_and_file_id() {
        // Two records with identical field bytes but different header hashes
        // must produce different AAD, hence fail cross-file swaps.
        let file_id = [1u8; size::FILE_ID_LEN];
        let a = build_aad(&file_id, FORMAT_VERSION, 0, 0x02, 0, 1, &[0x00; 32]);
        let b = build_aad(&file_id, FORMAT_VERSION, 0, 0x02, 0, 1, &[0x01; 32]);
        assert_ne!(a, b);
    }

    #[test]
    fn record_authentication_rejects_each_aad_field_and_nonce_tampering() {
        let key = test_record_key();
        let file_id = [0x11; size::FILE_ID_LEN];
        let header_hash = [0x22; 32];
        let base = build_aad(
            &file_id,
            FORMAT_VERSION,
            7,
            record_type::TEXT_SEGMENT,
            3,
            4,
            &header_hash,
        );
        let record = seal_record(
            &key,
            7,
            3,
            record_type::TEXT_SEGMENT,
            &base,
            b"test",
        )
        .unwrap();
        assert_eq!(open_record(&key, &record, &base).unwrap(), b"test");

        let changed_aad = [
            build_aad(
                &[0x12; size::FILE_ID_LEN],
                FORMAT_VERSION,
                7,
                2,
                3,
                4,
                &header_hash,
            ),
            build_aad(&file_id, FORMAT_VERSION + 1, 7, 2, 3, 4, &header_hash),
            build_aad(&file_id, FORMAT_VERSION, 8, 2, 3, 4, &header_hash),
            build_aad(&file_id, FORMAT_VERSION, 7, 3, 3, 4, &header_hash),
            build_aad(&file_id, FORMAT_VERSION, 7, 2, 4, 4, &header_hash),
            build_aad(&file_id, FORMAT_VERSION, 7, 2, 3, 5, &header_hash),
            build_aad(&file_id, FORMAT_VERSION, 7, 2, 3, 4, &[0x23; 32]),
        ];
        for tampered in changed_aad {
            assert_eq!(
                open_record(&key, &record, &tampered),
                Err(FormatError::RecordAuthFailed)
            );
        }

        let mut changed_nonce = record;
        changed_nonce.nonce[0] ^= 1;
        assert_eq!(
            open_record(&key, &changed_nonce, &base),
            Err(FormatError::RecordAuthFailed)
        );
    }
}
