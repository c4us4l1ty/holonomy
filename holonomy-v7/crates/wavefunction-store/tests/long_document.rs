//! Long-document round trips through the protected store.
//!
//! The editor shell refuses drafts over 64 KiB, but that is a shell limit, not
//! a format limit: the format stores text as `TEXT_SEGMENT` records of at most
//! `MAX_TEXT_SEGMENT` (64 KiB) each, and a commit may cover up to
//! `MAX_COMMITTED_RECORDS` of them. Nothing in this repository previously read
//! or wrote a multi-record document, so these tests exist to establish what the
//! storage layer will actually do before any editor work depends on it.
//!
//! Measured here: round-trip fidelity, reopening, appending past a record
//! boundary, and the commit-coverage ceiling. Not measured here: editor
//! behaviour, timing, RSS, or anything about power-loss durability.

use std::fs;

use holonomy_v7_wavefunction_format::{MAX_COMMITTED_RECORDS, MAX_TEXT_SEGMENT};
use holonomy_v7_wavefunction_store::{MAX_OPEN_BYTES, Store, StoreError};

/// A private directory that removes itself, so a failing assertion cannot leave
/// a half-written document behind for the next test to trip over.
struct Scratch {
    root: std::path::PathBuf,
}

impl Scratch {
    fn new(label: &str) -> Self {
        let root = std::env::temp_dir().join(format!(
            "holonomy-longdoc-{label}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("scratch directory");
        Self { root }
    }

    fn path(&self, name: &str) -> std::path::PathBuf {
        self.root.join(name)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// Text with a multi-byte character straddling every segment boundary, so a
/// splitter that worked on bytes would cut a code point in half and the round
/// trip would either fail to open or come back corrupted.
fn text_crossing_segment_boundaries(segments: usize) -> String {
    let mut text = String::with_capacity(segments * MAX_TEXT_SEGMENT + 8);
    for index in 0..segments {
        // Land a 4-byte character one byte before the segment boundary.
        let pad = MAX_TEXT_SEGMENT - 1 - (index * 37 % 251);
        text.push_str(&"a".repeat(pad));
        text.push('🙂');
        text.push_str(&format!("|segment {index}|\n"));
    }
    text
}

#[test]
fn a_multi_record_document_round_trips_through_create_and_open() {
    let scratch = Scratch::new("roundtrip");
    let path = scratch.path("long.wavefunction");
    // Three segments' worth of text is comfortably past one record, which is the
    // property under test.
    let body = text_crossing_segment_boundaries(3);
    assert!(
        body.len() > 2 * MAX_TEXT_SEGMENT,
        "fixture must exceed two records, got {} bytes",
        body.len()
    );

    let created = Store::create(&path, b"pw", &body).expect("create a multi-record document");
    assert_eq!(created.text(), body);
    assert_eq!(created.saved_text(), body);
    drop(created);

    let reopened = Store::open(&path, b"pw").expect("reopen the multi-record document");
    assert_eq!(reopened.text(), body, "text survived the round trip");
    assert_eq!(
        reopened.text().len(),
        body.len(),
        "byte length survived the round trip"
    );
}

#[test]
fn a_multi_record_document_survives_appending_past_the_boundary() {
    let scratch = Scratch::new("append");
    let path = scratch.path("append.wavefunction");
    let mut store = Store::create(&path, b"pw", &text_crossing_segment_boundaries(2))
        .expect("create a two-segment document");

    // Append enough to force new records, then read it back from disk.
    let extra = "z".repeat(MAX_TEXT_SEGMENT + 17);
    store
        .save_appended(&extra)
        .expect("append past the boundary");
    let expected = format!("{}{}", text_crossing_segment_boundaries(2), extra);
    assert_eq!(store.text(), expected);

    let reopened = Store::open(&path, b"pw").expect("reopen after append");
    assert_eq!(reopened.text(), expected);
}

#[test]
fn a_document_at_exactly_one_segment_round_trips() {
    // The boundary case that a naive splitter gets wrong in both directions:
    // off-by-one here either drops a byte or emits an empty trailing record.
    let scratch = Scratch::new("exact");
    let path = scratch.path("exact.wavefunction");
    let body = "b".repeat(MAX_TEXT_SEGMENT);

    let store = Store::create(&path, b"pw", &body).expect("create at exactly one segment");
    assert_eq!(store.text(), body);
    drop(store);

    let reopened = Store::open(&path, b"pw").expect("reopen at exactly one segment");
    assert_eq!(reopened.text(), body);
}

#[test]
fn the_commit_coverage_ceiling_is_where_the_format_says_it_is() {
    // Pins the arithmetic that decides when a single commit can no longer cover
    // the whole document (exceeding it is a hard `TooManyRecords` error). Note
    // this is *not* the first limit a reader meets: the store's 64 MiB
    // MAX_OPEN_BYTES binds long before it — see the tests below.
    assert_eq!(MAX_COMMITTED_RECORDS, 7_278);
    let ceiling_bytes = MAX_COMMITTED_RECORDS * MAX_TEXT_SEGMENT;
    // ~455 MiB of text per commit. Record the number so a future change to either
    // constant is visible as a deliberate decision rather than a silent shift.
    assert!(
        ceiling_bytes > 450 * 1024 * 1024,
        "commit coverage ceiling unexpectedly small: {ceiling_bytes} bytes"
    );
}

#[test]
fn a_document_larger_than_the_open_bound_is_refused_before_it_is_written() {
    // The store's publish bound is 64 MiB of file, and it is *smaller* than the
    // format's own ceiling of MAX_COMMITTED_RECORDS × MAX_TEXT_SEGMENT (~455 MiB
    // of text). So the first limit a real document meets is the store's — and it
    // must refuse rather than write a file this build can never reopen.
    //
    // Before this test existed, `MAX_OPEN_BYTES` was enforced only in the read
    // path: `create` would publish an oversized document happily and report
    // success. The assertion below therefore checks two things — the typed error,
    // and that no file was left behind.
    let scratch = Scratch::new("open-bound");
    let path = scratch.path("oversized.wavefunction");
    // Only just over the bound: the check is a length comparison, so there is no
    // reason to allocate hundreds of MiB to prove it.
    let text = "x".repeat(MAX_OPEN_BYTES as usize + 1);
    assert!(text.len() as u64 > MAX_OPEN_BYTES);

    match Store::create(&path, b"pw", &text) {
        Err(StoreError::TooLarge { size, limit }) => {
            assert!(size > limit);
            assert_eq!(limit, MAX_OPEN_BYTES);
        }
        Err(other) => panic!("expected TooLarge, got {other}"),
        Ok(store) => panic!(
            "store wrote an unreadable document of {} bytes",
            store.text().len()
        ),
    }
    assert!(
        !path.exists(),
        "a refused create must not leave a partial document on disk"
    );
}

#[test]
fn create_locked_also_refuses_an_oversized_document_and_cleans_up() {
    let scratch = Scratch::new("open-bound-locked");
    let path = scratch.path("oversized.wavefunction");
    let text = "x".repeat(MAX_OPEN_BYTES as usize + 1);

    match Store::create_locked(&path, b"pw", &text) {
        Err(StoreError::TooLarge { limit, .. }) => assert_eq!(limit, MAX_OPEN_BYTES),
        Err(other) => panic!("expected TooLarge, got {other}"),
        Ok(_) => panic!("create_locked wrote an unreadable document"),
    }
    assert!(
        !path.exists(),
        "the placeholder must be removed when the create is refused"
    );
}

#[test]
fn the_open_bound_is_the_one_that_binds_first() {
    // Records the relationship between the two limits so a future change to
    // either is a visible decision. If the format ceiling ever drops below the
    // store bound, the ordering above must be revisited.
    let format_ceiling_bytes = MAX_COMMITTED_RECORDS * MAX_TEXT_SEGMENT;
    assert!(
        format_ceiling_bytes > MAX_OPEN_BYTES as usize,
        "format ceiling {format_ceiling_bytes} no longer exceeds the store bound {MAX_OPEN_BYTES}"
    );
}
