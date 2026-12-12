//! `.wavefunction` on-disk size and framing accounting.
//!
//! This crate contains **no cryptography**. It implements only the *byte
//! accounting* for the format described in `PROTECTED-DOCUMENT-DESIGN.md`, so
//! the design's §10 storage budgets can be checked deterministically in CI
//! (the design's §13 envelope-size measurement) without depending on the
//! implementations of X-Wing, XChaCha20-Poly1305, or Argon2id.
//!
//! The sizes are the *normative* sizes of the chosen primitives:
//!
//! - XChaCha20-Poly1305: 24-byte nonce, 16-byte Poly1305 tag.
//! - X-Wing (X25519 + ML-KEM-768): 1120-byte ciphertext, 32-byte shared secret.
//! - SHA-256: 32-byte digest (used for content/header/witness hashes).
//! - Argon2id: 32-byte tag; parameters `m,t,p` are independent of output size.
//!
//! A real implementation must match these numbers exactly; if it does not, the
//! measured envelope size will differ from what this crate predicts, which is
//! itself the check that this accounting is honest.

use std::fmt;

/// Bytes in the cleartext file header before any recipient slot is added.
///
/// Layout (little-endian), matching `PROTECTED-DOCUMENT-DESIGN.md` §5:
/// magic(6) + format_version(2) + kdf_profile(2) + salt(16) + header_len(4)
/// + flags(4) + file_id(32) + kdf_m(4) + kdf_t(4) + kdf_p(4) = 78.
pub const FILE_MAGIC: &[u8; 6] = b"WAVEFN";
pub const MAGIC_LEN: usize = 6;
pub const FORMAT_VERSION_LEN: usize = 2;
pub const KDF_PROFILE_LEN: usize = 2;
pub const SALT_LEN: usize = 16;
pub const HEADER_LEN_FIELD_LEN: usize = 4;
pub const FLAGS_LEN: usize = 4;
pub const FILE_ID_LEN: usize = 32;
pub const KDF_PARAM_LEN: usize = 4; // each of m, t, p

/// Fixed cleartext header size, independent of recipient slots.
pub const HEADER_FIXED_LEN: usize = MAGIC_LEN
    + FORMAT_VERSION_LEN
    + KDF_PROFILE_LEN
    + SALT_LEN
    + HEADER_LEN_FIELD_LEN
    + FLAGS_LEN
    + FILE_ID_LEN
    + 3 * KDF_PARAM_LEN;

/// One recipient slot: X-Wing ciphertext + an XChaCha20-Poly1305 wrap of the
/// 32-byte file key under the KEM-derived key (nonce + tag + 32).
pub const XWING_CIPHERTEXT_LEN: usize = 1120;
pub const XWING_SHARED_SECRET_LEN: usize = 32;
pub const AEAD_NONCE_LEN: usize = 24;
pub const AEAD_TAG_LEN: usize = 16;
pub const FILE_KEY_LEN: usize = 32;
pub const SHA256_LEN: usize = 32;

/// Bytes in one X-Wing recipient slot (ciphertext plus the wrapped file key).
pub const RECIPIENT_SLOT_LEN: usize =
    XWING_CIPHERTEXT_LEN + AEAD_NONCE_LEN + FILE_KEY_LEN + AEAD_TAG_LEN;

/// Bytes in the passphrase slot: a random file key wrapped under HKDF(Argon2id
/// master key). Nonce + wrapped 32-byte key + tag.
pub const PASSPHRASE_SLOT_LEN: usize = AEAD_NONCE_LEN + FILE_KEY_LEN + AEAD_TAG_LEN;

/// Per-record cleartext framing: seq(8) + epoch(4) + type(1) + plain_len(4)
/// + nonce(24), before the ciphertext and its 16-byte tag.
pub const RECORD_FRAME_LEN: usize = 8 + 4 + 1 + 4 + AEAD_NONCE_LEN;

/// Hard bound on a single record's plaintext (design §5).
pub const MAX_RECORD_PLAINTEXT: usize = 64 * 1024;
/// Target plaintext size per record (design §5).
pub const TARGET_RECORD_PLAINTEXT: usize = 16 * 1024;

/// Design §10 budget: a 1 KiB note must fit in at most this many bytes.
pub const SMALL_NOTE_BUDGET_BYTES: usize = 64 * 1024;
/// Design §10 budget: overhead beyond payload is at most `ceil(payload * 5%)`
/// plus this many bytes.
pub const LARGE_FILE_OVERHEAD_SLACK_BYTES: usize = 64 * 1024;
/// Design §10 budget: a normal save appends at most this much commit/index
/// metadata, and never rewrites the whole document.
pub const MAX_SAVE_COMMIT_METADATA_BYTES: usize = 64 * 1024;

/// Fixed-length AEAD associated-data layout for a record (design §5).
///
/// file_id(32) + format_version(2) + seq(8) + type(1) + epoch(4)
/// + plain_len(4) + header_hash(32) = 83, plus one explicit reserved byte
/// (`aad_reserved(1)`, MUST be 0) = 84. The reserved byte keeps the layout a
/// power-friendly, round 84 bytes and leaves room without a breaking change.
pub const AAD_FILE_ID_OFFSET: usize = 0;
pub const AAD_FORMAT_VERSION_OFFSET: usize = AAD_FILE_ID_OFFSET + FILE_ID_LEN;
pub const AAD_SEQ_OFFSET: usize = AAD_FORMAT_VERSION_OFFSET + FORMAT_VERSION_LEN;
pub const AAD_TYPE_OFFSET: usize = AAD_SEQ_OFFSET + 8;
pub const AAD_EPOCH_OFFSET: usize = AAD_TYPE_OFFSET + 1;
pub const AAD_PLAIN_LEN_OFFSET: usize = AAD_EPOCH_OFFSET + 4;
pub const AAD_HEADER_HASH_OFFSET: usize = AAD_PLAIN_LEN_OFFSET + 4;
pub const AAD_RESERVED_OFFSET: usize = AAD_HEADER_HASH_OFFSET + SHA256_LEN;
/// Total AAD length. The offset-after-last-field equals the total.
pub const AAD_LEN: usize = AAD_RESERVED_OFFSET + 1;

/// Bytes one covered record occupies in a commit payload.
///
/// `seq(u64) type(u8)` — 9 bytes. The content hash is *not* repeated per entry:
/// the records' own AEAD tags authenticate them, and the commit's witness link
/// covers the commit itself. The earlier model added a per-entry SHA-256, which
/// over-counted every commit by 32 bytes per covered record.
pub const MANIFEST_ENTRY_LEN: usize = 8 + 1; // seq, type

/// A record type in the minimal registry (design §6).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RecordKind {
    /// `0x01` manifest / body-start descriptor.
    Manifest,
    /// `0x02` bounded Markdown text segment.
    TextSegment,
    /// `0x10` commit record.
    Commit,
    /// `0x11` compaction marker.
    CompactionMarker,
}

impl RecordKind {
    /// The on-disk type byte.
    pub fn type_byte(self) -> u8 {
        match self {
            RecordKind::Manifest => 0x01,
            RecordKind::TextSegment => 0x02,
            RecordKind::Commit => 0x10,
            RecordKind::CompactionMarker => 0x11,
        }
    }
}

/// Size of the fixed cleartext header plus `recipient_slots` X-Wing slots plus
/// the single passphrase slot.
pub fn header_len(recipient_slots: usize) -> usize {
    HEADER_FIXED_LEN + PASSPHRASE_SLOT_LEN + recipient_slots * RECIPIENT_SLOT_LEN
}

/// Size of one on-disk record carrying `plaintext_len` bytes: frame, ciphertext,
/// and AEAD tag. The AAD is authenticated but not stored (it is recomputed from
/// cleartext fields), so it adds no on-disk bytes.
pub fn record_len(plaintext_len: usize) -> usize {
    RECORD_FRAME_LEN + plaintext_len + AEAD_TAG_LEN
}

/// Number of records needed to hold `payload` bytes at the target plaintext size.
pub fn record_count_for_payload(payload: usize) -> usize {
    if payload == 0 {
        return 0;
    }
    payload.div_ceil(TARGET_RECORD_PLAINTEXT)
}

/// Bytes of the commit plaintext's leading entry count (`u16`).
pub const COMMIT_COUNT_LEN: usize = 2;

/// Size of a commit record whose manifest covers `record_count` records.
///
/// The commit plaintext is a `u16` entry **count**, then one entry per covered
/// record, then the `previous_commit_hash` witness link (design §7). The count
/// field was missing from this accounting until it was noticed that every §10
/// budget was therefore understated by two bytes. It is encrypted like any other
/// record, so the frame and tag are included.
pub fn commit_len(record_count: usize) -> usize {
    let payload = COMMIT_COUNT_LEN + record_count * MANIFEST_ENTRY_LEN + SHA256_LEN;
    record_len(payload)
}

/// Total compacted-file size estimate for a document of `payload` bytes with
/// `recipient_slots` X-Wing slots: header, all segment records, and one commit.
pub fn compacted_file_len(payload: usize, recipient_slots: usize) -> usize {
    let records = record_count_for_payload(payload);
    header_len(recipient_slots)
        + payload
        + records * (RECORD_FRAME_LEN + AEAD_TAG_LEN)
        + commit_len(records)
}

/// Overhead of a compacted file beyond the raw payload bytes.
pub fn compacted_overhead(payload: usize, recipient_slots: usize) -> usize {
    compacted_file_len(payload, recipient_slots) - payload
}

/// Whether a compacted file meets the §10 large-file overhead budget:
/// overhead <= ceil(payload * 5%) + 64 KiB.
pub fn within_large_file_budget(payload: usize, recipient_slots: usize) -> bool {
    let budget = payload.div_ceil(20) + LARGE_FILE_OVERHEAD_SLACK_BYTES;
    compacted_overhead(payload, recipient_slots) <= budget
}

/// A single budget assertion result for reporting.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BudgetCheck {
    pub name: &'static str,
    pub measured: usize,
    pub budget: usize,
}

impl BudgetCheck {
    pub fn passes(&self) -> bool {
        self.measured <= self.budget
    }
}

impl fmt::Display for BudgetCheck {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}: measured {} bytes, budget {} bytes -> {}",
            self.name,
            self.measured,
            self.budget,
            if self.passes() { "PASS" } else { "FAIL" }
        )
    }
}

/// Compute every §10 size check for a representative matrix.
///
/// Returns `(checks, save_growth_checks)`; the second vector asserts that a
/// normal save appends only the delta plus bounded commit metadata, never a
/// whole-document rewrite.
pub fn evaluate_budgets() -> Vec<BudgetCheck> {
    let mut checks = Vec::new();

    // 1 KiB note -> <= 64 KiB, with and without an X-Wing recipient slot.
    for slots in [0usize, 1, 4] {
        let file = compacted_file_len(1024, slots);
        checks.push(BudgetCheck {
            name: match slots {
                0 => "1KiB note, passphrase only, <=64KiB",
                1 => "1KiB note, 1 X-Wing slot, <=64KiB",
                _ => "1KiB note, 4 X-Wing slots, <=64KiB",
            },
            measured: file,
            budget: SMALL_NOTE_BUDGET_BYTES,
        });
    }

    // Larger files -> <= 5% + 64 KiB overhead beyond payload.
    for payload in [64 * 1024, 1024 * 1024, 10 * 1024 * 1024] {
        for slots in [0usize, 1] {
            let overhead = compacted_overhead(payload, slots);
            let budget = payload.div_ceil(20) + LARGE_FILE_OVERHEAD_SLACK_BYTES;
            checks.push(BudgetCheck {
                name: match (payload, slots) {
                    (65536, 0) => "64KiB overhead, passphrase only",
                    (65536, _) => "64KiB overhead, 1 X-Wing slot",
                    (1_048_576, 0) => "1MiB overhead, passphrase only",
                    (1_048_576, _) => "1MiB overhead, 1 X-Wing slot",
                    (_, 0) => "10MiB overhead, passphrase only",
                    _ => "10MiB overhead, 1 X-Wing slot",
                },
                measured: overhead,
                budget,
            });
        }
    }

    // A normal save of a one-line edit must append only the delta plus bounded
    // commit metadata, not a whole-file rewrite.
    for payload in [1024usize, 1024 * 1024, 10 * 1024 * 1024] {
        let appended = record_len(64) + commit_len(record_count_for_payload(payload));
        checks.push(BudgetCheck {
            name: match payload {
                1024 => "1KiB save append, <=64KiB commit metadata",
                1_048_576 => "1MiB save append, <=64KiB commit metadata",
                _ => "10MiB save append, <=64KiB commit metadata",
            },
            measured: appended,
            budget: MAX_SAVE_COMMIT_METADATA_BYTES,
        });
    }

    checks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_layout_sizes_match_the_design() {
        // Header fixed part: 78 bytes (see module docs).
        assert_eq!(HEADER_FIXED_LEN, 78);
        // AAD is exactly 84 bytes with the reserved byte.
        assert_eq!(AAD_LEN, 84);
        assert_eq!(AAD_RESERVED_OFFSET, 83);
        // X-Wing slot: 1120 ct + 24 nonce + 32 key + 16 tag = 1192.
        assert_eq!(RECIPIENT_SLOT_LEN, 1192);
        // Passphrase slot: 24 + 32 + 16 = 72.
        assert_eq!(PASSPHRASE_SLOT_LEN, 72);
        // Record frame: 8 + 4 + 1 + 4 + 24 = 41.
        assert_eq!(RECORD_FRAME_LEN, 41);
    }

    #[test]
    fn aad_offsets_are_contiguous_and_in_range() {
        let offsets = [
            AAD_FILE_ID_OFFSET,
            AAD_FORMAT_VERSION_OFFSET,
            AAD_SEQ_OFFSET,
            AAD_TYPE_OFFSET,
            AAD_EPOCH_OFFSET,
            AAD_PLAIN_LEN_OFFSET,
            AAD_HEADER_HASH_OFFSET,
            AAD_RESERVED_OFFSET,
        ];
        assert_eq!(offsets[0], 0);
        for window in offsets.windows(2) {
            assert!(window[0] < window[1]);
        }
        assert!(AAD_RESERVED_OFFSET < AAD_LEN);
    }

    #[test]
    fn header_grows_only_by_recipient_slots() {
        let base = header_len(0);
        assert_eq!(base, HEADER_FIXED_LEN + PASSPHRASE_SLOT_LEN);
        assert_eq!(header_len(3), base + 3 * RECIPIENT_SLOT_LEN);
    }

    #[test]
    fn record_len_includes_frame_and_tag() {
        assert_eq!(record_len(0), RECORD_FRAME_LEN + AEAD_TAG_LEN);
        assert_eq!(record_len(1024), 1024 + RECORD_FRAME_LEN + AEAD_TAG_LEN);
    }

    #[test]
    fn small_note_fits_budget_even_with_recipients() {
        // 1 KiB note with up to 4 X-Wing recipient slots stays under 64 KiB.
        for slots in 0..=4 {
            let file = compacted_file_len(1024, slots);
            assert!(
                file <= SMALL_NOTE_BUDGET_BYTES,
                "1KiB note with {slots} slots was {file} bytes"
            );
        }
        // Show the exact numbers used by the report for the passphrase-only case.
        // header 78+72=150, one 1024-byte record (1024+41+16=1081), one commit.
        let file = compacted_file_len(1024, 0);
        assert_eq!(
            file,
            header_len(0) + 1024 + (RECORD_FRAME_LEN + AEAD_TAG_LEN) + commit_len(1)
        );
    }

    #[test]
    fn large_files_stay_within_overhead_budget() {
        for payload in [64 * 1024, 1024 * 1024, 10 * 1024 * 1024] {
            for slots in [0usize, 1] {
                assert!(
                    within_large_file_budget(payload, slots),
                    "payload {payload}, slots {slots} exceeded overhead budget"
                );
            }
        }
    }

    #[test]
    fn record_count_is_bounded_by_target_plaintext() {
        assert_eq!(record_count_for_payload(0), 0);
        assert_eq!(record_count_for_payload(1), 1);
        assert_eq!(record_count_for_payload(TARGET_RECORD_PLAINTEXT), 1);
        assert_eq!(record_count_for_payload(TARGET_RECORD_PLAINTEXT + 1), 2);
        // 10 MiB is an exact multiple of the 16 KiB target: 640 records.
        assert_eq!(
            record_count_for_payload(10 * 1024 * 1024),
            (10 * 1024 * 1024) / TARGET_RECORD_PLAINTEXT
        );
        assert_eq!(record_count_for_payload(10 * 1024 * 1024), 640);
    }

    #[test]
    fn commit_length_includes_the_count_field() {
        // Regression: the accounting omitted the payload's leading `u16` count,
        // understating every §10 budget by two bytes.
        let entry = MANIFEST_ENTRY_LEN;
        assert_eq!(
            commit_len(1),
            RECORD_FRAME_LEN + (COMMIT_COUNT_LEN + entry + SHA256_LEN) + AEAD_TAG_LEN
        );
        assert_eq!(
            commit_len(0),
            RECORD_FRAME_LEN + COMMIT_COUNT_LEN + SHA256_LEN + AEAD_TAG_LEN
        );
        // Growth per additional covered record is exactly one entry.
        assert_eq!(commit_len(9) - commit_len(8), entry);
    }

    #[test]
    fn a_save_append_budget_matches_the_implemented_commit_layout() {
        // The commit record the implementation writes must fit the same bound the
        // budget assumes, including the count field and the witness link.
        for payload in [1024usize, 1024 * 1024, 10 * 1024 * 1024] {
            let records = record_count_for_payload(payload);
            let appended = record_len(64) + commit_len(records);
            assert!(
                appended <= MAX_SAVE_COMMIT_METADATA_BYTES,
                "payload {payload} would append {appended} bytes"
            );
        }
    }

    #[test]
    fn all_budgets_pass_in_the_reported_matrix() {
        for check in evaluate_budgets() {
            assert!(check.passes(), "{check}");
        }
    }

    #[test]
    fn record_type_bytes_are_distinct_and_in_registry_ranges() {
        let types = [
            RecordKind::Manifest,
            RecordKind::TextSegment,
            RecordKind::Commit,
            RecordKind::CompactionMarker,
        ];
        let bytes: Vec<u8> = types.iter().map(|k| k.type_byte()).collect();
        assert_eq!(bytes, vec![0x01u8, 0x02, 0x10, 0x11]);
        // Registry ranges from design §6: structural 0x01-0x0F, commit/witness
        // 0x10-0x1F. Content types (0x20-0x7F) and reserved (0x80-0xFF) are not
        // exercised here.
        for byte in bytes {
            let in_registry = (0x01..=0x0F).contains(&byte) || (0x10..=0x1F).contains(&byte);
            assert!(in_registry, "record type {byte:#04x} outside known ranges");
        }
    }
}
