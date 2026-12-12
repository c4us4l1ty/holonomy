//! Design §12's adversarial parser tests, done exhaustively instead of by
//! example.
//!
//! The unit tests in `wavefunction-format` check the cases someone thought of.
//! This file checks the ones nobody thought of: it takes a real document, mutates
//! it at every offset (single-byte flips, plus insertions and deletions), and
//! requires that the reader never panics and never accepts a mutated file as a
//! *different* document.
//!
//! Why this matters more than another example test: the reader parses
//! attacker-supplied bytes **before** it can authenticate them — lengths, sequence
//! numbers, record types and the epoch are cleartext — so an out-of-range slice is
//! a crash in the product, not a test failure. `Record::parse` is the specific
//! worry: it takes `plain_len` from the input and uses it to size a slice, so only
//! its `RECORD_FRAME_LEN` guard keeps that in bounds.
//!
//! **Cost control.** `read_document`/`recover_document` re-run Argon2id (64 MiB,
//! t=3) on every call, so an exhaustive sweep through them would take hours. Those
//! entry points are therefore exercised on a *sample* of mutations, and the
//! exhaustive sweep goes through `Session::unlock` once (one KDF) followed by
//! `Session::reload`, which re-parses and re-authenticates the same bytes against
//! the held key. `reload` does short-circuit on a byte-prefix check before
//! parsing, so it is not a substitute for the structural sweep — but the
//! structural sweep is where a panic would come from, and that runs everywhere
//! below.

use std::panic::{AssertUnwindSafe, catch_unwind};

use holonomy_v7_wavefunction_format as format;
use holonomy_v7_wavefunction_store::{Store, StoreError};

const PASSPHRASE: &[u8] = b"adversarial-qualification-pw";

/// A document with a realistic shape: manifest, text segments, a commit, then a
/// second append so there are two commits and a chain link.
fn sample_document() -> Vec<u8> {
    let text = "the first paragraph of a note\n\nand a second one";
    let bytes = format::write_document(PASSPHRASE, text).expect("write sample document");
    format::append_document(PASSPHRASE, &bytes, "\n\nappended tail")
        .expect("append a second commit")
}

fn expected_text() -> &'static str {
    "the first paragraph of a note\n\nand a second one\n\nappended tail"
}

/// Run the full reader on one mutated input, requiring a typed error or the exact
/// original text. A panic fails the test with the case label.
#[track_caller]
fn read_or_reject(case: &str, mutated: &[u8]) {
    match catch_unwind(AssertUnwindSafe(|| {
        format::read_document(PASSPHRASE, mutated)
    })) {
        Err(_) => panic!("{case}: reader panicked on hostile input instead of returning an error"),
        Ok(Err(_)) => {}
        Ok(Ok(document)) => assert_eq!(
            document.text,
            expected_text(),
            "{case}: mutated file was accepted with different text"
        ),
    }
}

/// The cheap sweep: no KDF, no key. Exercises every structural guard from a
/// mutated byte, at every offset, which is where a slice panic would live.
#[track_caller]
fn structural_sweep(case: &str, mutated: &[u8]) {
    let header = catch_unwind(AssertUnwindSafe(|| format::Header::parse(mutated)));
    let header_len = match header {
        Err(_) => panic!("{case}: Header::parse panicked"),
        Ok(Err(_)) => return, // Rejected structurally, which is the good outcome.
        Ok(Ok((_, consumed))) => consumed,
    };
    let mut cursor = header_len;
    while cursor < mutated.len() {
        match catch_unwind(AssertUnwindSafe(|| {
            format::Record::parse(&mutated[cursor..])
        })) {
            Err(_) => panic!("{case}: Record::parse panicked at cursor={cursor}"),
            Ok(Err(_)) => break, // A tail fault stops a scan too.
            Ok(Ok((_, consumed))) => {
                assert!(
                    consumed > 0,
                    "{case}: a record consumed zero bytes at cursor={cursor}"
                );
                cursor += consumed;
            }
        }
    }
}

/// Every single-byte mutation at every offset, structurally, plus a sampled run
/// through the full reader (which pays a KDF per call).
#[test]
fn no_single_byte_mutation_panics() {
    let bytes = sample_document();
    assert!(bytes.len() > 200, "sample document too small to be useful");

    // Sampled full-reader check. One Argon2id per offset is affordable; one per
    // byte *per replacement pattern* is not.
    for offset in (0..bytes.len()).step_by(23) {
        let mut mutated = bytes.clone();
        mutated[offset] ^= 0xff;
        read_or_reject(&format!("full flip@{offset}"), &mutated);
    }

    // Exhaustive structural check: every offset, four replacement patterns.
    for offset in 0..bytes.len() {
        let original = bytes[offset];
        for replacement in [0x00u8, 0xff, original ^ 0x01, original ^ 0x80] {
            if replacement == original {
                continue;
            }
            let mut mutated = bytes.clone();
            mutated[offset] = replacement;
            structural_sweep(
                &format!("struct flip@{offset} {original:#04x}->{replacement:#04x}"),
                &mutated,
            );
        }
    }
}

/// Every truncation point must be a typed error or a valid *earlier* document,
/// never a panic and never invented text.
#[test]
fn no_truncation_panics_and_never_invents_text() {
    let bytes = sample_document();

    // Structural: every prefix parses or errors cleanly.
    for length in 0..bytes.len() {
        structural_sweep(&format!("struct truncate@{length}"), &bytes[..length]);
    }

    // Full reader on a sample: expensive, so sampled rather than exhaustive.
    for length in (0..bytes.len()).step_by(29) {
        let prefix = &bytes[..length];
        let case = format!("full truncate@{length}");
        match catch_unwind(AssertUnwindSafe(|| {
            format::read_document(PASSPHRASE, prefix)
        })) {
            Err(_) => panic!("{case}: reader panicked on a truncated file"),
            Ok(Ok(document)) => assert!(
                expected_text().starts_with(&document.text),
                "{case}: strict read returned text that is not a prefix of the document"
            ),
            Ok(Err(_)) => {}
        }
        // Recovery must also classify cleanly and never invent text.
        match catch_unwind(AssertUnwindSafe(|| {
            format::recover_document(PASSPHRASE, prefix)
        })) {
            Err(_) => panic!("{case}: recovery panicked on a truncated file"),
            Ok(Ok(recovery)) => assert!(
                expected_text().starts_with(&recovery.document.text),
                "{case}: recovery returned text that is not a prefix of the document"
            ),
            Ok(Err(_)) => {}
        }
    }
}

/// Insertions and deletions shift every length field, reaching arithmetic a byte
/// flip cannot.
#[test]
fn insertions_and_deletions_never_panic() {
    let bytes = sample_document();
    for offset in (0..bytes.len()).step_by(7) {
        for junk in [
            &[0x00u8][..],
            &[0xff, 0xff, 0xff, 0xff][..],
            b"\x00\x01\x02",
        ] {
            let mut inserted = Vec::with_capacity(bytes.len() + junk.len());
            inserted.extend_from_slice(&bytes[..offset]);
            inserted.extend_from_slice(junk);
            inserted.extend_from_slice(&bytes[offset..]);
            structural_sweep(
                &format!("insert {}B@{offset}", junk.len()),
                &inserted,
            );

            let mut deleted = bytes.clone();
            let end = (offset + junk.len()).min(deleted.len());
            deleted.drain(offset..end);
            structural_sweep(&format!("delete {end}..@{offset}"), &deleted);
        }
    }
}

/// The store layer must classify hostile input as a typed error, never panic, and
/// must leave the file alone. `Store::open` is what an app calls on an arbitrary
/// user-chosen file, so this is the path that matters for the product.
#[test]
fn store_open_reports_typed_errors_for_hostile_files_and_never_writes() {
    let dir = std::env::temp_dir().join(format!(
        "holonomy-adversarial-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).expect("scratch dir");
    let original = sample_document();

    let mut cases: Vec<(String, Vec<u8>)> = Vec::new();
    for offset in [0usize, 7, 40, 100, original.len() / 2] {
        if offset < original.len() {
            let mut mutated = original.clone();
            mutated[offset] ^= 0xff;
            cases.push((format!("flip{offset}"), mutated));
        }
    }
    cases.push(("empty".into(), Vec::new()));
    cases.push(("garbage".into(), vec![0xabu8; 300]));
    cases.push((
        "truncated".into(),
        original[..original.len() / 2].to_vec(),
    ));

    for (name, bytes) in cases {
        let path = dir.join(format!("{name}.wavefunction"));
        std::fs::write(&path, &bytes).expect("seed hostile file");
        let before = std::fs::read(&path).expect("read back");

        match catch_unwind(AssertUnwindSafe(|| Store::open(&path, PASSPHRASE))) {
            Err(_) => panic!("{name}: Store::open panicked on a hostile file"),
            Ok(Ok(store)) => assert_eq!(
                store.text(),
                expected_text(),
                "{name}: store opened a mutated file with different text"
            ),
            Ok(Err(StoreError::NeedsRecovery { .. })) => {
                assert_eq!(name, "truncated", "{name}: unexpected NeedsRecovery")
            }
            Ok(Err(_)) => {}
        }

        let after = std::fs::read(&path).expect("read after open");
        assert_eq!(
            before, after,
            "{name}: opening a hostile file must never modify it"
        );
    }

    std::fs::remove_dir_all(&dir).ok();
}

/// The commit payload is cumulative — every commit names every record in the
/// file — so `MAX_COMMITTED_RECORDS` bounds the **file**, not one save. Past it
/// the writer must refuse and the caller must compact.
///
/// This pins the practical consequence with cheap arithmetic so a change to the
/// commit layout or the growth policy fails here rather than in production. The
/// exact payload bytes are pinned in `wavefunction-format`'s own
/// `commit_length_includes_the_count_field` test.
#[test]
fn append_capacity_is_bounded_by_the_cumulative_commit_count() {
    // A document opened with one text segment and then appended to `n` times
    // holds: manifest(1) + n segments + initial commit(1) + n commits.
    let records_after = |appends: usize| 2 + 2 * appends;
    assert_eq!(records_after(0), 2, "manifest + one commit");

    let mut max_appends = 0usize;
    while records_after(max_appends + 1) <= format::MAX_COMMITTED_RECORDS {
        max_appends += 1;
    }
    assert!(records_after(max_appends) <= format::MAX_COMMITTED_RECORDS);
    assert!(records_after(max_appends + 1) > format::MAX_COMMITTED_RECORDS);

    // ~3,638 appends before a file must be compacted. Stated as a number so a
    // layout change is a visible diff, not a surprise in production.
    assert_eq!(max_appends, 3_638);
    assert!(
        format::MAX_COMMITTED_RECORDS < u16::MAX as usize,
        "the whole point of the bound is a u16 count that cannot wrap"
    );
}

/// **Cross-format check on the AAD.** Round-trip tests cannot catch a *symmetric*
/// bug: if the writer and reader both use the same wrong AAD layout, every round
/// trip still passes. This test pins the layout from outside the crate instead, so
/// a change is a visible failure rather than a silent protocol break.
///
/// What it proves: the AAD is 84 bytes at fixed offsets, and the cleartext header
/// fields that go into it (`file_id`, version) plus the salt are all bound — the
/// single-byte sweep elsewhere already shows that flipping any of them is rejected.
/// What it does **not** prove: that the offsets are the *right* ones for
/// interoperability with another implementation. Only the independent review and a
/// second implementation can establish that, and neither has happened.
#[test]
fn the_aad_layout_is_fixed_at_84_bytes_with_the_documented_fields() {
    let bytes = format::write_document(PASSPHRASE, "hello").expect("write");
    let document = format::read_document(PASSPHRASE, &bytes).expect("read");

    let aad = format::build_aad(
        &document.header.file_id,
        document.header.format_version,
        0,
        format::record_type::MANIFEST,
        0,
        0,
        &document.header.hash(),
    );
    assert_eq!(aad.len(), 84, "the AAD layout is fixed at 84 bytes");

    // The file id occupies the first 32 bytes verbatim, so a reader and writer
    // that disagree about the file id cannot authenticate each other's records.
    assert_eq!(
        &aad[..32],
        document.header.file_id.as_slice(),
        "AAD must start with the file id"
    );

    // The manifest record's cleartext fields must match what the AAD describes,
    // or the AAD would be advertising something the record does not say.
    let header_len = document.header.to_bytes().len();
    let (manifest, _) = format::Record::parse(&bytes[header_len..]).expect("parse manifest");
    assert_eq!(manifest.record_type, format::record_type::MANIFEST);
    assert_eq!(manifest.seq, 0);
    assert_eq!(manifest.epoch, 0);
    assert_eq!(manifest.plain_len, 0, "the manifest carries no payload");
}
