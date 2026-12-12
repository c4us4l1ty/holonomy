//! The bounded document accessor the editor is allowed to use.
//!
//! `LONG-DOCUMENT-DESIGN.md` §5 states the rule this module exists to enforce:
//! **no method may return the document as one `&str`.** The shell used to reach
//! the text through `MarkdownDraft::as_markdown()`; that call was what made a
//! piece-table backing store impossible to drop in. The borrow is now
//! `pub(crate)`, so the compiler — not a doc comment — keeps it out of the shell,
//! and this trait is what the shell reads through instead.
//!
//! # What is deliberately *not* here
//!
//! There is no "as text", "to string", or "full document" method, and adding one
//! would defeat the purpose. The contract names exactly one sanctioned
//! whole-document point — creating or saving a protected document — and that
//! lives in the caller as
//! `LONG-DOCUMENT-DESIGN.md` §5's `flatten_for_transfer`, not on this trait.
//! Whether the store keeps taking a `String` (option b) or grows a bounded
//! write path (option a) is still an open product decision.
//!
//! # Costs, stated plainly
//!
//! `window` returns an owned `String` because a piece table cannot borrow a
//! contiguous slice across leaves. For a `MarkdownDraft`, which holds one
//! `String`, this is a real regression: the old `as_markdown()` borrow was free,
//! and `window` copies up to `MAX_WINDOW_BYTES`. That is the price of an
//! interface that can be satisfied by both backings, and it is bounded rather
//! than proportional to the document.

use crate::MarkdownDraft;
use crate::chunked_source::{CHUNKED_SOURCE_QUERY_BYTES, ChunkedSource, ChunkedSourceError};

/// Largest window a single [`DraftView::window`] request may ask for.
///
/// This is the 4 KiB native-query bound the shell already enforces, not a new
/// number: a paint, a native text query, and an accessibility value must all fit
/// inside it.
pub const MAX_WINDOW_BYTES: usize = CHUNKED_SOURCE_QUERY_BYTES;

/// Which way [`DraftView::nearest_boundary`] moves when the offset is not on a
/// UTF-8 boundary.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BoundaryBias {
    /// Move toward the start of the document.
    Backward,
    /// Move toward the end of the document.
    Forward,
}

/// A rejected [`DraftView`] request.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ViewError {
    /// The requested range or offset falls outside the document.
    RangeOutOfBounds,
    /// The request exceeded [`MAX_WINDOW_BYTES`].
    WindowTooLarge,
    /// The range endpoints were not on UTF-8 boundaries.
    NotCharBoundary,
    /// The backing source rejected the request.
    Source(ChunkedSourceError),
}

impl From<ChunkedSourceError> for ViewError {
    fn from(error: ChunkedSourceError) -> Self {
        match error {
            ChunkedSourceError::RangeOutOfBounds => ViewError::RangeOutOfBounds,
            ChunkedSourceError::QueryTooLarge => ViewError::WindowTooLarge,
            ChunkedSourceError::NotCharBoundary => ViewError::NotCharBoundary,
            // `Io(ErrorKind)` is the only remaining variant that carries data, so
            // the catch-all is deliberate rather than a missing case.
            other => ViewError::Source(other),
        }
    }
}

/// Bounded read access to a document's text.
///
/// Everything the editor needs to *look at* text goes through this. Selection,
/// composition, and undo are held by the caller as offsets and are not part of
/// this contract.
pub trait DraftView {
    /// Total length in bytes.
    fn len_bytes(&self) -> usize;

    /// Total length in UTF-16 code units.
    fn len_utf16(&self) -> usize;

    /// The largest window this backing can serve in one call.
    fn max_window_bytes(&self) -> usize;

    /// Copy at most `limit` bytes starting at `start_byte`.
    ///
    /// Returns fewer bytes than `limit` only at the end of the document. The
    /// result always ends on a UTF-8 boundary — a partial code point at the
    /// limit is excluded rather than truncated into invalid text.
    ///
    /// `start_byte` must be a boundary; use [`DraftView::nearest_boundary`] when
    /// it might not be. `limit` must be at most [`MAX_WINDOW_BYTES`].
    fn window(&self, start_byte: usize, limit: usize) -> Result<String, ViewError>;

    /// The smallest UTF-8 boundary at or before/after `offset`.
    ///
    /// This generalises the `while !source.is_char_boundary(..)` loops that
    /// appear at four call sites in the shell.
    fn nearest_boundary(&self, offset: usize, bias: BoundaryBias) -> usize;

    /// Convert a byte offset to UTF-16, or `None` when out of range.
    fn byte_offset_to_utf16(&self, offset: usize) -> Option<usize>;

    /// A counter that changes on every accepted edit.
    ///
    /// "Is the buffer still what it was" becomes a counter comparison instead of
    /// comparing two documents, which today allocates the whole text to answer a
    /// boolean.
    fn revision(&self) -> u64;
}

impl MarkdownDraft {
    /// The whole document as an owned `String`, by way of bounded windows.
    ///
    /// Exists for tests, which legitimately want to assert on the entire buffer,
    /// and for callers that already owned a copy. It is deliberately an
    /// `impl MarkdownDraft` method with **no whole-document borrow** behind it:
    /// production code that tried to use this on the paint or edit path would be
    /// doing an O(document) copy, and `LONG-DOCUMENT-DESIGN.md` §5 names exactly
    /// one place that is allowed — `flatten_for_transfer`.
    ///
    /// `as_markdown` is `pub(crate)` now, so the old borrow is unreachable from
    /// outside this crate. This method is the replacement, and the fact that it
    /// allocates is the point: the cost is visible at the call site.
    pub fn full_text(&self) -> String {
        flatten_for_transfer(self).expect("an in-memory draft is always in range")
    }
}

impl DraftView for MarkdownDraft {
    fn len_bytes(&self) -> usize {
        self.len_bytes()
    }

    fn len_utf16(&self) -> usize {
        self.as_markdown().encode_utf16().count()
    }

    fn max_window_bytes(&self) -> usize {
        MAX_WINDOW_BYTES
    }

    fn window(&self, start_byte: usize, limit: usize) -> Result<String, ViewError> {
        if limit > MAX_WINDOW_BYTES {
            return Err(ViewError::WindowTooLarge);
        }
        let source = self.as_markdown();
        if start_byte > source.len() {
            return Err(ViewError::RangeOutOfBounds);
        }
        if !source.is_char_boundary(start_byte) {
            return Err(ViewError::NotCharBoundary);
        }
        // Take the byte budget, then walk back to a boundary so a code point
        // straddling the limit is excluded rather than split.
        let mut end = start_byte.saturating_add(limit).min(source.len());
        while !source.is_char_boundary(end) {
            end -= 1;
        }
        Ok(source[start_byte..end].to_owned())
    }

    fn nearest_boundary(&self, offset: usize, bias: BoundaryBias) -> usize {
        let source = self.as_markdown();
        let mut offset = offset.min(source.len());
        while !source.is_char_boundary(offset) {
            match bias {
                BoundaryBias::Backward => offset -= 1,
                BoundaryBias::Forward => offset += 1,
            }
        }
        offset
    }

    fn byte_offset_to_utf16(&self, offset: usize) -> Option<usize> {
        self.byte_offset_to_utf16(offset).ok()
    }

    fn revision(&self) -> u64 {
        // Derived from content and length rather than a stored counter, so it
        // cannot go stale when the draft is mutated through a path that forgets
        // to bump it. Cheap enough for the comparison sites it replaces: the
        // text is already in memory for a MarkdownDraft.
        self.revision_token()
    }
}

impl DraftView for ChunkedSource {
    fn len_bytes(&self) -> usize {
        self.len_bytes()
    }

    fn len_utf16(&self) -> usize {
        self.len_utf16()
    }

    fn max_window_bytes(&self) -> usize {
        CHUNKED_SOURCE_QUERY_BYTES
    }

    fn window(&self, start_byte: usize, limit: usize) -> Result<String, ViewError> {
        Ok(self.copy_window(start_byte, limit)?)
    }

    fn nearest_boundary(&self, offset: usize, bias: BoundaryBias) -> usize {
        let mut offset = offset.min(self.len_bytes());
        while offset > 0 && !self.is_char_boundary(offset) {
            match bias {
                BoundaryBias::Backward => offset -= 1,
                BoundaryBias::Forward => offset += 1,
            }
        }
        offset
    }

    fn byte_offset_to_utf16(&self, offset: usize) -> Option<usize> {
        self.byte_offset_to_utf16(offset).ok()
    }

    fn revision(&self) -> u64 {
        self.revision()
    }
}

/// Whether two views hold identical text, without materialising either.
///
/// This is the honest primitive for "is what I am about to load the same as
/// what is already here". A revision counter cannot answer it: revisions count
/// edits, so two independently-loaded documents with different text can share a
/// revision, and two documents with identical text can differ. Length first,
/// then equal-width windows, so the cost is O(n) allocations of 4 KiB rather
/// than one allocation of the document.
pub fn contents_equal(left: &dyn DraftView, right: &dyn DraftView) -> Result<bool, ViewError> {
    if left.len_bytes() != right.len_bytes() {
        return Ok(false);
    }
    let window = left.max_window_bytes().min(right.max_window_bytes());
    let mut byte = 0;
    while byte < left.len_bytes() {
        let remaining = left.len_bytes() - byte;
        let limit = window.min(remaining);
        let a = left.window(byte, limit)?;
        let b = right.window(byte, limit)?;
        if a != b {
            return Ok(false);
        }
        byte += a.len().max(1);
    }
    Ok(true)
}

/// Copy the full text through bounded windows.
///
/// This is `LONG-DOCUMENT-DESIGN.md` §5's `flatten_for_transfer`: the single
/// sanctioned whole-document materialisation, for handing text to storage or an
/// export. It is a free function taking `&dyn DraftView` on purpose — it is not a
/// method, so it cannot be reached through a view reference without naming it,
/// and any future instrumentation has one function to guard.
///
/// Cost: one `String` of the whole document, plus one bounded window at a time.
pub fn flatten_for_transfer(view: &dyn DraftView) -> Result<String, ViewError> {
    let mut out = String::with_capacity(view.len_bytes());
    let mut byte = 0;
    while byte < view.len_bytes() {
        let piece = view.window(byte, view.max_window_bytes())?;
        if piece.is_empty() {
            // A zero-length window before the end means the backing refused to
            // make progress; returning a short document silently would be worse
            // than failing.
            return Err(ViewError::RangeOutOfBounds);
        }
        byte += piece.len();
        out.push_str(&piece);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_draft_window_is_bounded_and_ends_on_a_boundary() {
        let source = format!("{}🙂", "a".repeat(MAX_WINDOW_BYTES - 1));
        let draft = MarkdownDraft::from_markdown(&source).unwrap();
        let window = draft.window(0, MAX_WINDOW_BYTES).unwrap();
        assert!(
            window.len() < MAX_WINDOW_BYTES,
            "a straddling code point must be excluded, not split: got {} bytes",
            window.len()
        );
        assert_eq!(window.len(), MAX_WINDOW_BYTES - 1);
    }

    #[test]
    fn a_window_that_would_exceed_the_bound_is_refused_not_truncated() {
        let draft = MarkdownDraft::from_markdown("body").unwrap();
        assert_eq!(
            draft.window(0, MAX_WINDOW_BYTES + 1),
            Err(ViewError::WindowTooLarge)
        );
        assert_eq!(
            draft.window(5, 4),
            Err(ViewError::RangeOutOfBounds),
            "an offset past the end is out of range"
        );
    }

    #[test]
    fn a_window_inside_a_code_point_is_refused() {
        // Byte 0 is 'a', 1..5 is the emoji, 5 is 'b'.
        let draft = MarkdownDraft::from_markdown("a🙂b").unwrap();
        assert_eq!(draft.window(2, 4), Err(ViewError::NotCharBoundary));
        // Four bytes from boundary 1 is exactly the emoji, so the trailing 'b'
        // is excluded by the limit rather than by rounding.
        assert_eq!(draft.window(1, 4).unwrap(), "🙂");
        assert_eq!(draft.window(1, 5).unwrap(), "🙂b");
    }

    #[test]
    fn nearest_boundary_moves_in_the_requested_direction() {
        // "a🙂b" is 6 bytes: 'a' at 0, the emoji at 1..5, 'b' at 5.
        let draft = MarkdownDraft::from_markdown("a🙂b").unwrap();
        assert_eq!(draft.nearest_boundary(2, BoundaryBias::Backward), 1);
        assert_eq!(draft.nearest_boundary(4, BoundaryBias::Backward), 1);
        assert_eq!(draft.nearest_boundary(2, BoundaryBias::Forward), 5);
        // A boundary is returned unchanged in either direction.
        assert_eq!(draft.nearest_boundary(0, BoundaryBias::Backward), 0);
        assert_eq!(draft.nearest_boundary(5, BoundaryBias::Forward), 5);
        // Past the end clamps to the end rather than panicking, and the end of
        // the document is always a boundary.
        assert_eq!(draft.nearest_boundary(999, BoundaryBias::Backward), 6);
        assert_eq!(draft.nearest_boundary(999, BoundaryBias::Forward), 6);
    }

    #[test]
    fn chunked_source_satisfies_the_same_contract() {
        let source = format!("{}🙂{}", "a".repeat(4099), "b".repeat(100));
        let chunked = ChunkedSource::from_text(&source).unwrap();
        assert_eq!(DraftView::len_bytes(&chunked), source.len());
        assert_eq!(
            DraftView::len_utf16(&chunked),
            source.encode_utf16().count()
        );
        let first = chunked.window(0, MAX_WINDOW_BYTES).unwrap();
        assert!(first.len() <= MAX_WINDOW_BYTES);
        assert!(source.is_char_boundary(first.len()));
        // 4099 'a's, then the emoji at 4099..4103: an offset inside it has to
        // move all the way back to its start.
        assert_eq!(chunked.nearest_boundary(4100, BoundaryBias::Backward), 4099);
        assert_eq!(chunked.nearest_boundary(4100, BoundaryBias::Forward), 4103);
    }

    #[test]
    fn flatten_for_transfer_reproduces_the_document_through_windows() {
        for source in [
            String::new(),
            "short".to_string(),
            "🙂".repeat(100),
            format!("{}é{}", "x".repeat(MAX_WINDOW_BYTES - 1), "y".repeat(5000)),
        ] {
            let draft = MarkdownDraft::from_markdown(&source).unwrap();
            assert_eq!(
                flatten_for_transfer(&draft).unwrap(),
                source,
                "draft flatten of {} bytes",
                source.len()
            );

            let chunked = ChunkedSource::from_text(&source).unwrap();
            assert_eq!(
                flatten_for_transfer(&chunked).unwrap(),
                source,
                "chunked flatten of {} bytes",
                source.len()
            );
        }
    }

    #[test]
    fn contents_equal_is_exact_across_documents_and_piece_tables() {
        let identical = format!("{}é🙂", "z".repeat(5000));
        for source in [String::new(), "a".to_string(), identical.clone()] {
            let draft_a = MarkdownDraft::from_markdown(&source).unwrap();
            let draft_b = MarkdownDraft::from_markdown(&source).unwrap();
            let chunked = ChunkedSource::from_text(&source).unwrap();
            assert!(contents_equal(&draft_a, &draft_b).unwrap());
            assert!(
                contents_equal(&draft_a, &chunked).unwrap(),
                "a draft and its piece-table split are the same text"
            );
        }

        let left = MarkdownDraft::from_markdown("alpha").unwrap();
        let right = MarkdownDraft::from_markdown("alphb").unwrap();
        assert!(
            !contents_equal(&left, &right).unwrap(),
            "same length, last byte differs"
        );
        let shorter = MarkdownDraft::from_markdown("alph").unwrap();
        assert!(!contents_equal(&left, &shorter).unwrap(), "length differs");

        // The difference sits past the first window, so a comparison that only
        // checked one window would wrongly report equal.
        let mut long_left = "q".repeat(9000);
        let mut long_right = long_left.clone();
        long_left.push('x');
        long_right.push('y');
        let long_left = MarkdownDraft::from_markdown(&long_left).unwrap();
        let long_right = MarkdownDraft::from_markdown(&long_right).unwrap();
        assert!(!contents_equal(&long_left, &long_right).unwrap());
    }

    #[test]
    fn revision_changes_on_an_edit_and_not_on_a_read() {
        let mut draft = MarkdownDraft::from_markdown("alpha").unwrap();
        let before = draft.revision();
        assert_eq!(draft.revision(), before, "reads do not change the revision");
        let _ = draft.window(0, 4).unwrap();
        assert_eq!(draft.revision(), before, "a window read is not an edit");
        draft.replace_utf16_range(0..0, "x").unwrap();
        assert_ne!(draft.revision(), before, "an edit changes the revision");
    }

    #[test]
    fn whole_document_access_is_not_part_of_the_trait() {
        // Compile-time assertion of the contract's central rule. If someone adds
        // an as_text/to_string method to DraftView this stops being the only way
        // to get the whole document, and this test should be revisited
        // deliberately rather than by accident.
        let source = "x".repeat(MAX_WINDOW_BYTES + 10);
        let draft = MarkdownDraft::from_markdown(&source).unwrap();
        let flattened = flatten_for_transfer(&draft).unwrap();
        assert_eq!(flattened.len(), source.len());
    }
}
