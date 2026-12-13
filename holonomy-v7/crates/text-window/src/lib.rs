//! Bounded, UTF-8-safe Markdown text primitives.
//!
//! The streaming helper below is only a low-level input primitive. It does not
//! parse Markdown, enforce a process-wide plaintext budget, or prevent a
//! callback from retaining/copying the borrowed text. The caller must keep
//! callbacks short and account for every copy it creates.

pub mod chunked_navigation;
pub mod chunked_source;
pub mod draft_view;
pub mod viewport_adapter;

use crate::chunked_navigation as navigation;
use crate::chunked_source::{CHUNKED_SOURCE_QUERY_BYTES, ChunkedSource};
use std::collections::VecDeque;
use std::io::{self, Error, ErrorKind, Read};
use std::ops::{ControlFlow, Range};

/// Maximum bytes in an ordinary active text window used by the v7 design.
/// This is a target for future integration, not a measured memory guarantee.
pub const TARGET_WINDOW_BYTES: usize = 64 * 1024;

/// Hard logical byte limit for the in-memory Markdown edit model.
///
/// This is a real, intended limit rather than a placeholder. The draft backs onto
/// a [`ChunkedSource`] piece table, so it does **not** reserve 10 MiB up front and
/// does not compute windows by slicing one contiguous `String`. Raising the cap
/// raises the largest document that can be held, not the resident cost of an
/// empty or small one.
///
/// It is deliberately **not** [`crate::MAX_CHUNKED_SOURCE_BYTES`]: 10 MiB is the
/// bound for the piece-table storage prototype, whose memory is proportional to
/// the document rather than to a reservation. Wiring that prototype into the
/// shell is what removes this ceiling; until then the honest statement is "this
/// editor holds documents up to 10 MiB", not "long documents are supported".
///
/// Total process memory is still outside this model's bound: the input widget,
/// renderer, caller-owned buffers, and allocator behaviour are not governed here.
pub const MAX_MARKDOWN_DRAFT_BYTES: usize = 10 * 1024 * 1024;

/// Maximum UTF-8 text payload retained across undo, redo, and active composition.
/// This is a logical text-byte limit, not a total allocator or process-memory bound.
pub const MAX_UNDO_HISTORY_BYTES: usize = TARGET_WINDOW_BYTES;

/// Maximum number of edit records retained across both history directions.
pub const MAX_UNDO_HISTORY_ENTRIES: usize = 128;

/// Longest delimiter pair [`MarkdownDraft::toggle_delimiters`] recognises as
/// already applied, per side.
///
/// A delimiter longer than this is not rejected; it simply always wraps, because
/// deciding whether it is "already there" would mean reading an unbounded amount
/// of source before every format keystroke.
pub const MAX_DELIMITER_BYTES: usize = 32;

/// How far [`MarkdownDraft::toggle_delimiters`] looks past the selection for an
/// adjacent delimiter pair. Bounded on purpose: the check runs on the keystroke
/// path and must not scale with the document.
const DELIMITER_PROBE_BYTES: usize = 32;

/// A small UTF-8 Markdown draft with a fixed-capacity text buffer.
///
/// It preserves Markdown as source text and performs byte-range edits only at
/// UTF-8 character boundaries. It has no parser or file I/O, and it does not
/// claim that copies made elsewhere in the application are erased. Its undo
/// history stores bounded plaintext edit records, not full-document snapshots;
/// allocator overhead and copies outside this model remain outside the logical
/// history-byte budget. The backing allocation is reserved once to the draft
/// limit, so accepted edits do not need to grow the buffer.
#[derive(Debug, Eq, PartialEq)]
pub struct MarkdownDraft {
    /// The piece table backing the document.
    ///
    /// `pub(crate)` so `draft_view` can answer bounded reads without adding a
    /// forwarding method for each of `len_utf16`, `is_char_boundary`, and
    /// `copy_window`. It is never re-exported.
    pub(crate) source: ChunkedSource,
    selection: Range<usize>,
    selection_reversed: bool,
    marked_range: Option<Range<usize>>,
    history: EditHistory,
    pending_composition: Option<PendingComposition>,
}

impl Default for MarkdownDraft {
    fn default() -> Self {
        Self::new()
    }
}

/// An edit rejected by [`MarkdownDraft`]. Rejections leave the draft unchanged.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DraftError {
    /// The requested range extends beyond the current document or is reversed.
    RangeOutOfBounds,
    /// A range endpoint falls inside a UTF-8 code point.
    NotCharBoundary,
    /// The replacement would exceed [`MAX_MARKDOWN_DRAFT_BYTES`].
    ExceedsLimit,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct SelectionState {
    range: Range<usize>,
    reversed: bool,
}

#[derive(Debug, Eq, PartialEq)]
struct EditRecord {
    start: usize,
    removed: String,
    inserted: String,
    selection_before: SelectionState,
    selection_after: SelectionState,
}

impl EditRecord {
    fn payload_bytes(&self) -> usize {
        self.removed.len().saturating_add(self.inserted.len())
    }
}

#[derive(Debug, Default, Eq, PartialEq)]
struct EditHistory {
    undo: VecDeque<EditRecord>,
    redo: Vec<EditRecord>,
}

/// The single recorded edit that strips an existing delimiter pair.
#[derive(Debug, Eq, PartialEq)]
struct UnwrapPlan {
    /// Pre-edit byte range replaced by `replacement`.
    span: Range<usize>,
    /// Source that replaces `span` (the delimiters' contents).
    replacement: String,
    /// Selection to place inside `replacement`, in replacement-local bytes.
    selection_after_in_replacement: Range<usize>,
}

#[derive(Debug, Eq, PartialEq)]
struct PendingComposition {
    start: usize,
    current_range: Range<usize>,
    removed: String,
    selection_before: SelectionState,
    reserved_bytes: usize,
    undoable: bool,
}

impl MarkdownDraft {
    /// Create an empty draft with storage reserved up to its hard byte limit.
    pub fn new() -> Self {
        Self {
            source: ChunkedSource::from_text("")
                .expect("the empty source is always within the chunked bound"),
            selection: 0..0,
            selection_reversed: false,
            marked_range: None,
            history: EditHistory::default(),
            pending_composition: None,
        }
    }

    /// Create a draft from Markdown source if it fits the byte limit.
    pub fn from_markdown(source: &str) -> Result<Self, DraftError> {
        if source.len() > MAX_MARKDOWN_DRAFT_BYTES {
            return Err(DraftError::ExceedsLimit);
        }
        let chunked = ChunkedSource::from_text(source).map_err(|_| DraftError::ExceedsLimit)?;
        let mut draft = Self::new();
        draft.source = chunked;
        let end = source.len();
        draft.selection = end..end;
        draft.selection_reversed = false;
        Ok(draft)
    }

    /// A counter that changes on every accepted edit.
    ///
    /// Two calls with no edit in between return the same value; any edit that
    /// changes the text returns a different one. Use this instead of comparing
    /// document strings to decide whether something needs prompting or syncing.
    ///
    /// The counter lives on the piece table, so there is exactly one place that
    /// can bump it and no way for the two to disagree.
    pub fn revision_token(&self) -> u64 {
        self.source.revision()
    }

    /// Current source size in bytes.
    pub fn len_bytes(&self) -> usize {
        self.source.len_bytes()
    }

    /// Whether the draft contains no source text.
    pub fn is_empty(&self) -> bool {
        self.source.is_empty()
    }

    /// Current selection as a UTF-8 byte range.
    pub fn selection_bytes(&self) -> Range<usize> {
        self.selection.clone()
    }

    /// Current selection as a UTF-16 code-unit range for native text APIs.
    pub fn selection_utf16(&self) -> Range<usize> {
        self.byte_range_to_utf16(self.selection.clone())
            .expect("draft selection is always UTF-8 aligned")
    }

    /// Whether the selection head is at the start rather than the end of its range.
    pub fn selection_reversed(&self) -> bool {
        self.selection_reversed
    }

    /// The active selection head as a UTF-16 offset.
    pub fn selection_head_utf16(&self) -> usize {
        let range = self.selection_utf16();
        if self.selection_reversed {
            range.start
        } else {
            range.end
        }
    }

    /// Current IME marked/composing range as UTF-16 code units.
    pub fn marked_range_utf16(&self) -> Option<Range<usize>> {
        self.marked_range.clone().map(|range| {
            self.byte_range_to_utf16(range)
                .expect("marked range is UTF-8 aligned")
        })
    }

    /// Whether an accepted edit or active marked-text composition can be undone.
    pub fn can_undo(&self) -> bool {
        let pending_composition = self
            .pending_composition
            .as_ref()
            .is_some_and(|composition| {
                let inserted = self.window_or_empty(&composition.current_range);
                composition.undoable || inserted == composition.removed
            });
        pending_composition || !self.history.undo.is_empty()
    }

    /// Whether a committed edit can be redone.
    pub fn can_redo(&self) -> bool {
        self.pending_composition.is_none() && !self.history.redo.is_empty()
    }

    /// Undo the most recent bounded text edit and restore its prior selection.
    pub fn undo(&mut self) -> bool {
        let cancels_unchanged_composition =
            self.pending_composition
                .as_ref()
                .is_some_and(|composition| {
                    self.window_or_empty(&composition.current_range) == composition.removed
                });
        if cancels_unchanged_composition {
            let composition = self
                .pending_composition
                .take()
                .expect("unchanged composition is present");
            self.marked_range = None;
            self.restore_selection(composition.selection_before);
            return true;
        }

        self.finish_pending_composition();
        let Some(edit) = self.history.undo.pop_back() else {
            return false;
        };
        let range = edit.start..edit.start + edit.inserted.len();
        if self.window_or_empty(&range) != edit.inserted {
            self.history.undo.push_back(edit);
            return false;
        }
        if self.replace_range_untracked(range, &edit.removed).is_err() {
            self.history.undo.push_back(edit);
            return false;
        }
        self.restore_selection(edit.selection_before.clone());
        self.history.redo.push(edit);
        true
    }

    /// Redo the most recently undone bounded text edit.
    pub fn redo(&mut self) -> bool {
        self.finish_pending_composition();
        let Some(edit) = self.history.redo.pop() else {
            return false;
        };
        let range = edit.start..edit.start + edit.removed.len();
        if self.window_or_empty(&range) != edit.removed {
            self.history.redo.push(edit);
            return false;
        }
        if self.replace_range_untracked(range, &edit.inserted).is_err() {
            self.history.redo.push(edit);
            return false;
        }
        self.restore_selection(edit.selection_after.clone());
        self.history.undo.push_back(edit);
        true
    }

    /// Set the selection using native UTF-16 offsets.
    ///
    /// If an endpoint lands inside a surrogate pair, it is expanded to the
    /// surrounding UTF-8 character boundary rather than splitting that character.
    pub fn set_selection_utf16(&mut self, range: Range<usize>) -> Result<(), DraftError> {
        self.set_selection_utf16_oriented(range, false)
    }

    /// Set the selection and preserve whether its active head is at the start.
    pub fn set_selection_utf16_oriented(
        &mut self,
        range: Range<usize>,
        reversed: bool,
    ) -> Result<(), DraftError> {
        let byte_range = self.utf16_range_to_bytes(range)?;
        self.finish_pending_composition();
        self.selection_reversed = reversed && byte_range.start != byte_range.end;
        self.selection = byte_range;
        self.marked_range = None;
        Ok(())
    }

    /// Move the active head by one extended grapheme cluster.
    ///
    /// Without extension, an existing selection collapses to the requested edge.
    /// With extension, the original anchor is retained and the head may cross it.
    pub fn move_selection_by_grapheme(&mut self, forward: bool, extend: bool) {
        let head = self.selection_head_byte();
        if !extend {
            let target = if self.selection.is_empty() {
                navigation::adjacent_grapheme_boundary(&self.source, head, forward).unwrap_or(head)
            } else if forward {
                self.selection.end
            } else {
                self.selection.start
            };
            self.set_selection_bytes(target..target, false);
            return;
        }

        let anchor = self.selection_anchor_byte();
        let target =
            navigation::adjacent_grapheme_boundary(&self.source, head, forward).unwrap_or(head);
        self.set_selection_bytes(anchor.min(target)..anchor.max(target), target < anchor);
    }

    /// Move the active head to the start or end of its source line.
    pub fn move_selection_to_line_boundary(&mut self, to_end: bool, extend: bool) {
        let head = self.selection_head_byte();
        let (line_start, line_end) = navigation::line_bounds(&self.source, head)
            .map(|(start, end, _)| (start, end))
            .unwrap_or((head, head));
        let target = if to_end { line_end } else { line_start };
        if !extend {
            self.set_selection_bytes(target..target, false);
            return;
        }

        let anchor = self.selection_anchor_byte();
        self.set_selection_bytes(anchor.min(target)..anchor.max(target), target < anchor);
    }

    /// Select the next exact occurrence of the current non-empty selection.
    ///
    /// Search covers the bounded in-memory draft, then wraps once to the start.
    /// It scans Markdown source rather than rendered text and does not fold case.
    /// A miss leaves the selection and composition unchanged.
    pub fn find_next_selected_text(&mut self) -> bool {
        self.find_selected_text_occurrence(false)
    }

    /// Select the previous exact occurrence of the current non-empty selection.
    ///
    /// Search covers the bounded in-memory draft, then wraps once to the end.
    /// It scans Markdown source rather than rendered text and does not fold case.
    /// A miss leaves the selection and composition unchanged.
    pub fn find_previous_selected_text(&mut self) -> bool {
        self.find_selected_text_occurrence(true)
    }

    /// Select the next occurrence of an arbitrary query.
    ///
    /// Unlike [`Self::find_next_selected_text`] the query does not have to be in
    /// the document — it usually is not, which is the point of a search field.
    /// The same three properties hold: the scan covers the bounded in-memory
    /// draft, it wraps once, and a miss leaves the selection and composition
    /// unchanged. Search is over Markdown **source**, and it does not fold case.
    ///
    /// `previous` walks backwards from the active end of the selection. An empty
    /// query never matches: the piece table rejects it, and treating it as
    /// "everything" would make an empty field jump the caret on every keystroke.
    ///
    /// A query longer than [`CHUNKED_SOURCE_QUERY_BYTES`] (4 KiB) returns `false`
    /// rather than searching for a prefix of itself.
    pub fn find_query(&mut self, query: &str, previous: bool) -> bool {
        if query.is_empty() {
            return false;
        }
        let selection = self.selection.clone();
        // Search away from the selection first, then wrap. `find_*_exact` takes
        // an exclusive bound on the side it searches toward, so repeated calls
        // walk without revisiting the hit they just produced. The wrap branch
        // has to filter the occurrence it started from, exactly as
        // `find_selected_text_occurrence` does.
        let found = if previous {
            self.source
                .find_previous_exact(query, selection.start)
                .ok()
                .flatten()
                .or_else(|| {
                    self.source
                        .find_previous_exact(query, self.source.len_bytes())
                        .ok()
                        .flatten()
                        .filter(|found| found.end > selection.end)
                })
        } else {
            self.source
                .find_next_exact(query, selection.end)
                .ok()
                .flatten()
                .or_else(|| {
                    self.source
                        .find_next_exact(query, 0)
                        .ok()
                        .flatten()
                        .filter(|found| found.start < selection.start)
                })
        };
        let Some(found) = found else {
            return false;
        };
        self.set_selection_bytes(found, false);
        true
    }

    /// Count occurrences of `query` in the document, stopping at `limit`.
    ///
    /// Returns `(hits, capped)`. `capped` means the scan stopped because it
    /// reached `limit` rather than the end of the document, so the count is a
    /// lower bound and the caller must present it as "at least N" instead of
    /// pretending to know the total.
    ///
    /// This is O(document) per call and must not run on a paint path. It exists
    /// for a match indicator that is computed when the query changes, not when a
    /// frame is drawn. A `limit` of 0 means "unlimited" and is the caller's way
    /// of asking for an exact count.
    pub fn count_matches(&self, query: &str, limit: usize) -> (usize, bool) {
        if query.is_empty() {
            return (0, false);
        }
        let unlimited = limit == 0;
        let mut hits = 0;
        let mut cursor = 0;
        // Each `find_next_exact` restarts its own KMP prefix table, so this is
        // O(hits × query) of setup on top of the O(document) scan. Bounded by
        // `limit` in the common case, which is what makes it usable.
        while let Ok(Some(found)) = self.source.find_next_exact(query, cursor) {
            hits += 1;
            if !unlimited && hits >= limit {
                return (hits, true);
            }
            // Advance one byte past this hit rather than to its end, so
            // overlapping matches count the same way the search that selects
            // them would find them. Snapping forward to a character boundary
            // keeps the next query on a valid start; at the document end the
            // scan simply returns no further match.
            cursor = found.start + 1;
            while cursor < self.source.len_bytes() && !self.source.is_char_boundary(cursor) {
                cursor += 1;
            }
        }
        (hits, false)
    }

    fn find_selected_text_occurrence(&mut self, previous: bool) -> bool {
        let selection = self.selection.clone();
        if selection.is_empty() {
            return false;
        }

        // The query is the selected text, and the piece table caps a query at
        // 4 KiB. A longer selection simply does not search rather than silently
        // searching for a prefix of itself.
        let query = match self.source.copy_window(selection.start, selection.len()) {
            Ok(query) if !query.is_empty() && query.len() <= CHUNKED_SOURCE_QUERY_BYTES => query,
            _ => return false,
        };

        // The bounded search is the same three-part shape the `&str` version had:
        // search away from the selection, and only if that finds nothing wrap to
        // the other end. `find_*_exact(query, bound)` means "within `[..bound]`" and
        // "within `[bound..]`", so the first branch needs no extra filtering — but
        // the wrap branch does, or it re-finds the occurrence being searched from.
        let found = if previous {
            self.source
                .find_previous_exact(&query, selection.start)
                .ok()
                .flatten()
                .or_else(|| {
                    self.source
                        .find_previous_exact(&query, self.source.len_bytes())
                        .ok()
                        .flatten()
                        .filter(|found| found.end > selection.end)
                })
        } else {
            self.source
                .find_next_exact(&query, selection.end)
                .ok()
                .flatten()
                .or_else(|| {
                    self.source
                        .find_next_exact(&query, 0)
                        .ok()
                        .flatten()
                        .filter(|found| found.start < selection.start)
                })
        };

        let Some(found) = found else {
            return false;
        };
        self.set_selection_bytes(found, false);
        true
    }

    /// Return the UTF-16 range removed by a Backspace (`backward = true`) or
    /// Delete (`backward = false`) operation.
    ///
    /// A non-empty selection is removed in either direction. A collapsed caret
    /// deletes one whole extended grapheme cluster; if a native selection lands
    /// inside a grapheme, that entire cluster is returned rather than splitting
    /// a combining sequence or CRLF newline.
    pub fn grapheme_deletion_range_utf16(&self, backward: bool) -> Range<usize> {
        let byte_range = if self.selection.is_empty() {
            let head = self.selection_head_byte();
            navigation::grapheme_deletion_range(&self.source, head, backward).unwrap_or(head..head)
        } else {
            let selection = self
                .utf16_range_to_bytes(self.selection_utf16())
                .expect("draft selection is a valid UTF-16 range");
            navigation::expand_to_grapheme_boundaries(&self.source, selection.clone())
                .unwrap_or(selection)
        };
        self.byte_range_to_utf16(byte_range)
            .expect("grapheme deletion range is UTF-8 aligned")
    }

    /// Delete the selection or the preceding grapheme cluster.
    pub fn delete_backward(&mut self) -> Result<(), DraftError> {
        self.delete_grapheme(true)
    }

    /// Delete the selection or the following grapheme cluster.
    pub fn delete_forward(&mut self) -> Result<(), DraftError> {
        self.delete_grapheme(false)
    }

    fn delete_grapheme(&mut self, backward: bool) -> Result<(), DraftError> {
        let range = self.grapheme_deletion_range_utf16(backward);
        if range.is_empty() {
            return Ok(());
        }
        self.replace_utf16_range(range, "")
    }

    /// Copy at most `max_bytes` from a requested native UTF-16 range.
    ///
    /// Returns the actual UTF-16 range alongside the returned text. The piece
    /// table cannot lend a contiguous slice across leaves, so the text is owned;
    /// the copy is bounded by `max_bytes`, and the requested range is never
    /// materialized in full.
    pub fn text_for_utf16_range(
        &self,
        range: Range<usize>,
        max_bytes: usize,
    ) -> Result<(Range<usize>, String), DraftError> {
        let requested = self.utf16_range_to_bytes(range)?;
        let cap = requested.start.saturating_add(max_bytes).min(requested.end);
        let mut end = cap;
        while !self.source.is_char_boundary(end) {
            end -= 1;
        }
        let actual_bytes = requested.start..end;
        let actual_utf16 = self.byte_range_to_utf16(actual_bytes.clone())?;
        // Owned, not borrowed: a piece table cannot lend a contiguous slice across
        // leaves. The copy is bounded by the caller's `max_bytes`.
        let text = self
            .source
            .copy_window(actual_bytes.start, actual_bytes.len())
            .map_err(|_| DraftError::RangeOutOfBounds)?;
        Ok((actual_utf16, text))
    }

    /// Replace a native UTF-16 range and move the caret after the inserted text.
    pub fn replace_utf16_range(
        &mut self,
        range: Range<usize>,
        replacement: &str,
    ) -> Result<(), DraftError> {
        let byte_range = self.utf16_range_to_bytes(range)?;
        self.replace_range(byte_range, replacement)
    }

    /// Replace a native range and mark inserted text for an active IME composition.
    /// Consecutive updates to the marked range become one undoable edit.
    pub fn replace_and_mark_utf16_range(
        &mut self,
        range: Range<usize>,
        replacement: &str,
        selected_range_in_replacement: Range<usize>,
    ) -> Result<(), DraftError> {
        let replacement_selection =
            utf16_range_to_byte_range(replacement, selected_range_in_replacement)?;
        let replace_bytes = self.utf16_range_to_bytes(range)?;
        self.validate_replacement(&replace_bytes, replacement)?;
        let continuing = self
            .pending_composition
            .as_ref()
            .is_some_and(|composition| composition.current_range == replace_bytes);
        if self.pending_composition.is_some() && !continuing {
            self.finish_pending_composition();
        }

        let mut composition = if continuing {
            self.pending_composition
                .take()
                .expect("continuing composition is present")
        } else {
            let selection_before = self.selection_state();
            self.history.redo.clear();
            let reserved_bytes = replace_bytes.len().saturating_add(replacement.len());
            let undoable = self.reserve_composition_payload(reserved_bytes);
            let removed = if undoable {
                self.window_or_empty(&replace_bytes)
            } else {
                self.history.undo.clear();
                String::new()
            };
            PendingComposition {
                start: replace_bytes.start,
                current_range: replace_bytes.clone(),
                removed,
                selection_before,
                reserved_bytes: if undoable { reserved_bytes } else { 0 },
                undoable,
            }
        };

        if composition.undoable {
            let reserved_bytes = composition.removed.len().saturating_add(replacement.len());
            if self.reserve_composition_payload(reserved_bytes) {
                composition.reserved_bytes = reserved_bytes;
            } else {
                self.history.undo.clear();
                self.history.redo.clear();
                composition.removed = String::new();
                composition.reserved_bytes = 0;
                composition.undoable = false;
            }
        }

        let inserted_range = self.replace_range_untracked(replace_bytes, replacement)?;
        self.selection = (inserted_range.start + replacement_selection.start)
            ..(inserted_range.start + replacement_selection.end);
        self.selection_reversed = false;
        self.marked_range = (!inserted_range.is_empty()).then_some(inserted_range.clone());
        composition.current_range = inserted_range;
        self.pending_composition = Some(composition);
        if self.marked_range.is_none() {
            self.finish_pending_composition();
        }
        Ok(())
    }

    /// Clear the IME composition mark and commit its updates as one edit.
    pub fn unmark_text(&mut self) {
        self.finish_pending_composition();
    }

    /// Convert a native UTF-16 range to a UTF-8 byte range in the draft.
    ///
    /// Surrogate-interior endpoints expand outward to the containing character's
    /// boundaries, preventing native offsets from splitting a Rust `char`.
    pub fn utf16_range_to_bytes(&self, range: Range<usize>) -> Result<Range<usize>, DraftError> {
        self.source
            .utf16_range_to_bytes(range)
            .map_err(|_| DraftError::RangeOutOfBounds)
    }

    /// Convert a UTF-8 byte offset to a native UTF-16 code-unit offset.
    pub fn byte_offset_to_utf16(&self, byte_offset: usize) -> Result<usize, DraftError> {
        Ok(self.byte_range_to_utf16(0..byte_offset)?.end)
    }

    fn selection_head_byte(&self) -> usize {
        if self.selection_reversed {
            self.selection.start
        } else {
            self.selection.end
        }
    }

    fn selection_anchor_byte(&self) -> usize {
        if self.selection_reversed {
            self.selection.end
        } else {
            self.selection.start
        }
    }

    fn set_selection_bytes(&mut self, range: Range<usize>, reversed: bool) {
        self.finish_pending_composition();
        self.selection = range;
        self.selection_reversed = reversed && self.selection.start != self.selection.end;
        self.marked_range = None;
    }

    fn byte_range_to_utf16(&self, range: Range<usize>) -> Result<Range<usize>, DraftError> {
        if range.start > range.end || range.end > self.source.len_bytes() {
            return Err(DraftError::RangeOutOfBounds);
        }
        if !self.source.is_char_boundary(range.start) || !self.source.is_char_boundary(range.end) {
            return Err(DraftError::NotCharBoundary);
        }
        let start = self
            .source
            .byte_offset_to_utf16(range.start)
            .map_err(|_| DraftError::RangeOutOfBounds)?;
        let end = self
            .source
            .byte_offset_to_utf16(range.end)
            .map_err(|_| DraftError::RangeOutOfBounds)?;
        Ok(start..end)
    }

    /// Replace a UTF-8-aligned byte range with borrowed Markdown source.
    ///
    /// The method checks the final byte length before mutation. It never parses
    /// or normalizes Markdown, so unrecognized constructs are preserved. The
    /// caller's input buffer is borrowed and is not retained by the draft.
    pub fn replace_range(
        &mut self,
        range: Range<usize>,
        replacement: &str,
    ) -> Result<(), DraftError> {
        self.validate_replacement(&range, replacement)?;
        let commits_composition = self
            .pending_composition
            .as_ref()
            .is_some_and(|composition| composition.current_range == range);
        if commits_composition {
            let inserted_range = self.replace_range_untracked(range, replacement)?;
            if let Some(composition) = self.pending_composition.as_mut() {
                composition.current_range = inserted_range;
            }
            self.finish_pending_composition();
            return Ok(());
        }

        self.finish_pending_composition();
        self.replace_range_recorded(
            range,
            replacement,
            replacement.len()..replacement.len(),
            false,
        )?;
        Ok(())
    }

    /// Surround the current selection, or place a delimiter pair at the caret.
    ///
    /// The selection direction is preserved around selected source. When the
    /// caret is collapsed, it is placed between the inserted delimiters. Both
    /// resulting selection states are captured for undo and redo.
    pub fn surround_selection(&mut self, prefix: &str, suffix: &str) -> Result<bool, DraftError> {
        if prefix.is_empty() && suffix.is_empty() {
            return Ok(false);
        }

        let range = self.selection.clone();
        self.validate_replacement(&range, "")?;
        let selected = self.window_or_empty(&range);
        let replacement_len = prefix
            .len()
            .checked_add(selected.len())
            .and_then(|length| length.checked_add(suffix.len()))
            .ok_or(DraftError::ExceedsLimit)?;
        let final_len = self
            .source
            .len_bytes()
            .checked_sub(range.len())
            .and_then(|length| length.checked_add(replacement_len))
            .ok_or(DraftError::ExceedsLimit)?;
        if final_len > MAX_MARKDOWN_DRAFT_BYTES {
            return Err(DraftError::ExceedsLimit);
        }

        let mut replacement = String::with_capacity(replacement_len);
        replacement.push_str(prefix);
        replacement.push_str(&selected);
        replacement.push_str(suffix);
        self.validate_replacement(&range, &replacement)?;

        let inner_start = prefix.len();
        let inner_end = inner_start + selected.len();
        let reversed = self.selection_reversed;
        self.finish_pending_composition();
        self.replace_range_recorded(range, &replacement, inner_start..inner_end, reversed)
    }

    /// Whether `prefix`/`suffix` already surround the current selection, so
    /// that [`Self::toggle_delimiters`] would remove them.
    ///
    /// This is the state a toolbar publishes as "pressed". It is a property of
    /// the source text, not of the active preview window: the shell additionally
    /// refuses a toggle whose selection is outside that window, so a pressed
    /// button can still decline to act. Bounded — it reads at most
    /// [`MAX_DELIMITER_BYTES`] plus a probe on each side, never the document.
    pub fn delimiters_active(&self, prefix: &str, suffix: &str) -> bool {
        if prefix.is_empty() && suffix.is_empty() {
            return false;
        }
        self.unwrap_plan(prefix, suffix).is_some()
    }

    /// Remove `prefix`/`suffix` if they are already around the selection, or
    /// otherwise wrap it as [`Self::surround_selection`] does.
    ///
    /// Three shapes count as "already applied", checked in this order:
    ///
    /// 1. the selection *is* the markers plus their content (`**bold**`
    ///    selected) — the markers are stripped from inside it;
    /// 2. the markers sit *outside* the selection (`bold` selected inside
    ///    `**bold**`) — they are removed and the selection is preserved;
    /// 3. the caret sits between a marker pair with nothing between them
    ///    (an empty pair just inserted) — the pair is removed and the caret
    ///    returns to where it was.
    ///
    /// Case 3 is textual, not structural: a caret between the closing marker of
    /// one span and the opening marker of the next reads the same way and will
    /// be joined. That is the same ambiguity the wrap it undoes produced, so the
    /// round trip still returns the original source.
    ///
    /// Every form is a single record in the bounded history, so one undo
    /// restores both the source and the selection. Delimiters longer than
    /// [`MAX_DELIMITER_BYTES`] are never treated as applied; they simply wrap.
    pub fn toggle_delimiters(&mut self, prefix: &str, suffix: &str) -> Result<bool, DraftError> {
        if prefix.is_empty() && suffix.is_empty() {
            return Ok(false);
        }
        let Some(plan) = self.unwrap_plan(prefix, suffix) else {
            return self.surround_selection(prefix, suffix);
        };
        let reversed = self.selection_reversed;
        self.finish_pending_composition();
        self.replace_range_recorded(
            plan.span,
            &plan.replacement,
            plan.selection_after_in_replacement,
            reversed,
        )
    }

    /// The edit that removes an existing delimiter pair, in pre-edit offsets.
    fn unwrap_plan(&self, prefix: &str, suffix: &str) -> Option<UnwrapPlan> {
        if prefix.is_empty()
            || suffix.is_empty()
            || prefix.len() > MAX_DELIMITER_BYTES
            || suffix.len() > MAX_DELIMITER_BYTES
        {
            return None;
        }
        let width = DELIMITER_PROBE_BYTES.max(prefix.len()).max(suffix.len());
        let selection = self.selection.clone();

        if selection.is_empty() {
            let before = self.probe_before(selection.start, width);
            let after = self.probe_after(selection.end, width);
            if before.ends_with(prefix) && after.starts_with(suffix) {
                let span_start = selection.start - prefix.len();
                return Some(UnwrapPlan {
                    span: span_start..selection.end + suffix.len(),
                    replacement: String::new(),
                    selection_after_in_replacement: 0..0,
                });
            }
            return None;
        }

        // The selection carries its own markers.
        if selection.len() >= prefix.len() + suffix.len()
            && self.probe_range_head(&selection, width).starts_with(prefix)
            && self.probe_range_tail(&selection, width).ends_with(suffix)
        {
            let inner = self
                .window_or_empty(&(selection.start + prefix.len()..selection.end - suffix.len()));
            if inner.len() != selection.len() - prefix.len() - suffix.len() {
                return None;
            }
            let inner_len = inner.len();
            return Some(UnwrapPlan {
                span: selection,
                replacement: inner,
                selection_after_in_replacement: 0..inner_len,
            });
        }

        // The markers sit outside the selection.
        let before = self.probe_before(selection.start, width);
        let after = self.probe_after(selection.end, width);
        if before.ends_with(prefix) && after.starts_with(suffix) {
            let selected = self.window_or_empty(&selection);
            if selected.len() != selection.len() {
                return None;
            }
            let selected_len = selected.len();
            return Some(UnwrapPlan {
                span: selection.start - prefix.len()..selection.end + suffix.len(),
                replacement: selected,
                selection_after_in_replacement: 0..selected_len,
            });
        }

        None
    }

    /// At most `width` bytes ending exactly at `offset`, snapped back to a
    /// character boundary.
    fn probe_before(&self, offset: usize, width: usize) -> String {
        let offset = offset.min(self.source.len_bytes());
        let mut start = offset.saturating_sub(width);
        while start < offset && !self.source.is_char_boundary(start) {
            start += 1;
        }
        if start >= offset {
            return String::new();
        }
        self.source
            .copy_window(start, offset - start)
            .unwrap_or_default()
    }

    /// At most `width` bytes starting at `offset`; a trailing partial code point
    /// is excluded by `copy_window`.
    fn probe_after(&self, offset: usize, width: usize) -> String {
        if offset >= self.source.len_bytes() || width == 0 {
            return String::new();
        }
        let available = (self.source.len_bytes() - offset).min(width);
        self.source
            .copy_window(offset, available)
            .unwrap_or_default()
    }

    /// At most `width` bytes from the start of `range`.
    fn probe_range_head(&self, range: &Range<usize>, width: usize) -> String {
        self.probe_after(range.start, width.min(range.len()))
    }

    /// At most `width` bytes from the end of `range`.
    fn probe_range_tail(&self, range: &Range<usize>, width: usize) -> String {
        let width = width.min(range.len());
        if width == 0 {
            return String::new();
        }
        let mut start = range.end - width;
        while start > range.start && !self.source.is_char_boundary(start) {
            start -= 1;
        }
        self.source
            .copy_window(start, range.end - start)
            .unwrap_or_default()
    }

    fn replace_range_recorded(
        &mut self,
        range: Range<usize>,
        replacement: &str,
        selection_after_in_replacement: Range<usize>,
        selection_after_reversed: bool,
    ) -> Result<bool, DraftError> {
        self.validate_replacement(&range, replacement)?;
        if selection_after_in_replacement.start > selection_after_in_replacement.end
            || selection_after_in_replacement.end > replacement.len()
        {
            return Err(DraftError::RangeOutOfBounds);
        }
        if !replacement.is_char_boundary(selection_after_in_replacement.start)
            || !replacement.is_char_boundary(selection_after_in_replacement.end)
        {
            return Err(DraftError::NotCharBoundary);
        }

        let selection_before = self.selection_state();
        let payload_bytes = range.len().saturating_add(replacement.len());
        let (text_changed, recordable, removed, inserted) = {
            let previous = self.window_or_empty(&range);
            let text_changed = previous != replacement;
            let recordable = payload_bytes <= MAX_UNDO_HISTORY_BYTES;
            let removed = if text_changed && recordable {
                previous
            } else {
                String::new()
            };
            let inserted = if text_changed && recordable {
                replacement.to_owned()
            } else {
                String::new()
            };
            (text_changed, recordable, removed, inserted)
        };
        let inserted_range = self.replace_range_untracked(range.clone(), replacement)?;
        self.selection = (inserted_range.start + selection_after_in_replacement.start)
            ..(inserted_range.start + selection_after_in_replacement.end);
        self.selection_reversed = selection_after_reversed && !self.selection.is_empty();
        let selection_after = self.selection_state();
        if text_changed && recordable {
            self.record_edit(EditRecord {
                start: range.start,
                removed,
                inserted,
                selection_before,
                selection_after,
            });
        } else if text_changed {
            self.history.undo.clear();
            self.history.redo.clear();
        }
        Ok(text_changed)
    }

    fn selection_state(&self) -> SelectionState {
        SelectionState {
            range: self.selection.clone(),
            reversed: self.selection_reversed,
        }
    }

    fn restore_selection(&mut self, selection: SelectionState) {
        self.selection = selection.range;
        self.selection_reversed = selection.reversed && !self.selection.is_empty();
        self.marked_range = None;
    }

    fn history_payload_bytes(&self) -> usize {
        let retained = self
            .history
            .undo
            .iter()
            .chain(self.history.redo.iter())
            .fold(0usize, |total, edit| {
                total.saturating_add(edit.payload_bytes())
            });
        retained.saturating_add(
            self.pending_composition
                .as_ref()
                .map_or(0, |composition| composition.reserved_bytes),
        )
    }

    fn reserve_composition_payload(&mut self, desired_bytes: usize) -> bool {
        if desired_bytes > MAX_UNDO_HISTORY_BYTES {
            return false;
        }
        while self.history.undo.len() + self.history.redo.len() >= MAX_UNDO_HISTORY_ENTRIES
            || self.history_payload_bytes().saturating_add(desired_bytes) > MAX_UNDO_HISTORY_BYTES
        {
            if self.history.undo.pop_front().is_none() {
                return false;
            }
        }
        true
    }

    fn record_edit(&mut self, edit: EditRecord) {
        self.history.redo.clear();
        let payload_bytes = edit.payload_bytes();
        if payload_bytes > MAX_UNDO_HISTORY_BYTES {
            self.history.undo.clear();
            return;
        }
        while self.history.undo.len() >= MAX_UNDO_HISTORY_ENTRIES
            || self.history_payload_bytes().saturating_add(payload_bytes) > MAX_UNDO_HISTORY_BYTES
        {
            if self.history.undo.pop_front().is_none() {
                self.history.undo.clear();
                return;
            }
        }
        self.history.undo.push_back(edit);
    }

    fn finish_pending_composition(&mut self) {
        let Some(composition) = self.pending_composition.take() else {
            return;
        };
        self.marked_range = None;
        if !composition.undoable {
            self.history.undo.clear();
            self.history.redo.clear();
            return;
        }
        let inserted = self.window_or_empty(&composition.current_range);
        if !self
            .source
            .is_char_boundary(composition.current_range.start)
            || !self.source.is_char_boundary(composition.current_range.end)
        {
            self.history.undo.clear();
            self.history.redo.clear();
            return;
        }
        if inserted == composition.removed {
            return;
        }
        self.record_edit(EditRecord {
            start: composition.start,
            removed: composition.removed,
            inserted,
            selection_before: composition.selection_before,
            selection_after: self.selection_state(),
        });
    }

    /// The text in `range` as an owned string, or `""` if the range is invalid.
    ///
    /// Reads through bounded windows and concatenates, because `copy_window` caps
    /// each request at 4 KiB and these ranges are as large as an undo payload.
    /// The first version of this called `copy_window` once and fell back to `""`,
    /// which silently dropped the `removed` text of every edit larger than 4 KiB —
    /// the undo records became no-ops and the history budget stopped being
    /// consumed. Caught by `undo_history_obeys_byte_and_entry_budgets…`.
    fn window_or_empty(&self, range: &Range<usize>) -> String {
        if range.start > range.end || range.end > self.source.len_bytes() {
            return String::new();
        }
        let mut text = String::with_capacity(range.len());
        let mut offset = range.start;
        while offset < range.end {
            match self
                .source
                .copy_window(offset, (range.end - offset).min(CHUNKED_SOURCE_QUERY_BYTES))
            {
                Ok(window) if !window.is_empty() => {
                    offset += window.len();
                    text.push_str(&window);
                }
                _ => return String::new(),
            }
        }
        text
    }

    fn validate_replacement(
        &self,
        range: &Range<usize>,
        replacement: &str,
    ) -> Result<(), DraftError> {
        if range.start > range.end || range.end > self.source.len_bytes() {
            return Err(DraftError::RangeOutOfBounds);
        }
        if !self.source.is_char_boundary(range.start) || !self.source.is_char_boundary(range.end) {
            return Err(DraftError::NotCharBoundary);
        }
        let final_bytes = self
            .source
            .len_bytes()
            .checked_sub(range.len())
            .and_then(|remaining| remaining.checked_add(replacement.len()))
            .ok_or(DraftError::ExceedsLimit)?;
        if final_bytes > MAX_MARKDOWN_DRAFT_BYTES {
            return Err(DraftError::ExceedsLimit);
        }
        Ok(())
    }

    fn replace_range_untracked(
        &mut self,
        range: Range<usize>,
        replacement: &str,
    ) -> Result<Range<usize>, DraftError> {
        self.validate_replacement(&range, replacement)?;
        let inserted_range = range.start..range.start + replacement.len();
        // `validate_replacement` has already rejected an out-of-range or
        // misaligned range and an over-cap result, so the only failure left is the
        // piece-descriptor ceiling: an edit fragmented past what the index can
        // track. Compaction runs before that is reached, so this is a genuine
        // last resort rather than a routine path.
        self.source
            .replace_range(range, replacement)
            .map_err(|_| DraftError::ExceedsLimit)?;
        self.selection = inserted_range.end..inserted_range.end;
        self.selection_reversed = false;
        self.marked_range = None;
        debug_assert!(self.source.len_bytes() <= MAX_MARKDOWN_DRAFT_BYTES);
        Ok(inserted_range)
    }
}

fn utf16_range_to_byte_range(text: &str, range: Range<usize>) -> Result<Range<usize>, DraftError> {
    if range.start > range.end {
        return Err(DraftError::RangeOutOfBounds);
    }
    let utf16_len = text.encode_utf16().count();
    if range.end > utf16_len {
        return Err(DraftError::RangeOutOfBounds);
    }
    let start = utf16_to_byte(text, range.start, false)?;
    let end = utf16_to_byte(text, range.end, true)?;
    Ok(start..end)
}

fn utf16_to_byte(text: &str, offset: usize, round_up: bool) -> Result<usize, DraftError> {
    let mut units = 0;
    for (byte, character) in text.char_indices() {
        if offset == units {
            return Ok(byte);
        }
        let next_units = units + character.len_utf16();
        if offset < next_units {
            return Ok(if round_up {
                byte + character.len_utf8()
            } else {
                byte
            });
        }
        units = next_units;
    }
    if offset == units {
        Ok(text.len())
    } else {
        Err(DraftError::RangeOutOfBounds)
    }
}

/// Aggregate byte/window counters for the part of a stream visited so far.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct WindowStats {
    /// Number of UTF-8 windows passed to the callback.
    pub windows: usize,
    /// Number of source bytes passed to the callback.
    pub bytes: usize,
}

/// Visit valid UTF-8 text in windows no larger than `max_window_bytes`.
///
/// The reader is consumed in bounded reads. A window is cut only between UTF-8
/// code points, including when a code point straddles the byte limit. The
/// internal byte buffer is bounded to `max_window_bytes + 4`; the callback gets
/// a temporary borrow into that reused buffer. This does not bound allocations
/// made by `reader` or `visit`, nor does it make the source a valid Markdown
/// document.
///
/// Returning `ControlFlow::Break` stops further reads and returns the callback's
/// value. The reader may already have consumed up to four bytes beyond the text
/// delivered to the callback; this early-stop API is terminal and is not a
/// resumable window iterator. Invalid UTF-8 and I/O errors stop processing with
/// an error.
pub fn visit_utf8_windows<R, F, B>(
    reader: &mut R,
    max_window_bytes: usize,
    mut visit: F,
) -> io::Result<ControlFlow<B, WindowStats>>
where
    R: Read,
    F: FnMut(&str) -> ControlFlow<B>,
{
    if !(4..=TARGET_WINDOW_BYTES).contains(&max_window_bytes) {
        return Err(Error::new(
            ErrorKind::InvalidInput,
            "window limit must be between four bytes and TARGET_WINDOW_BYTES",
        ));
    }
    let buffer_limit = max_window_bytes.checked_add(4).ok_or_else(|| {
        Error::new(
            ErrorKind::InvalidInput,
            "window limit overflows address space",
        )
    })?;

    let mut pending = Vec::with_capacity(buffer_limit.min(128 * 1024));
    let mut input = [0_u8; 8192];
    let mut eof = false;
    let mut stats = WindowStats::default();

    loop {
        // Keep at most four bytes beyond the nominal window so a UTF-8 sequence
        // cut at the boundary can be completed and placed wholly in the next one.
        while pending.len() <= max_window_bytes && !eof {
            let capacity_left = buffer_limit - pending.len();
            let read_limit = capacity_left.min(input.len());
            let count = reader.read(&mut input[..read_limit])?;
            if count == 0 {
                eof = true;
            } else {
                pending.extend_from_slice(&input[..count]);
            }
        }

        if pending.is_empty() {
            return Ok(ControlFlow::Continue(stats));
        }

        let split_at = if pending.len() <= max_window_bytes {
            std::str::from_utf8(&pending).map_err(|error| {
                Error::new(
                    ErrorKind::InvalidData,
                    format!(
                        "invalid UTF-8 at byte {}",
                        stats.bytes + error.valid_up_to()
                    ),
                )
            })?;
            pending.len()
        } else {
            match std::str::from_utf8(&pending[..max_window_bytes]) {
                Ok(_) => max_window_bytes,
                Err(error) if error.error_len().is_none() => error.valid_up_to(),
                Err(error) => {
                    return Err(Error::new(
                        ErrorKind::InvalidData,
                        format!(
                            "invalid UTF-8 at byte {}",
                            stats.bytes + error.valid_up_to()
                        ),
                    ));
                }
            }
        };

        // With a limit >= 4 and valid UTF-8, the first code point always fits.
        // Keep this guard explicit so future changes fail closed rather than spin.
        if split_at == 0 {
            return Err(Error::new(
                ErrorKind::InvalidData,
                "unable to make progress at a UTF-8 window boundary",
            ));
        }

        let decision = {
            let text = std::str::from_utf8(&pending[..split_at]).map_err(|error| {
                Error::new(
                    ErrorKind::InvalidData,
                    format!(
                        "invalid UTF-8 at byte {}",
                        stats.bytes + error.valid_up_to()
                    ),
                )
            })?;
            visit(text)
        };

        stats.windows = stats
            .windows
            .checked_add(1)
            .ok_or_else(|| Error::new(ErrorKind::InvalidData, "window count overflow"))?;
        stats.bytes = stats
            .bytes
            .checked_add(split_at)
            .ok_or_else(|| Error::new(ErrorKind::InvalidData, "byte count overflow"))?;

        if let ControlFlow::Break(value) = decision {
            return Ok(ControlFlow::Break(value));
        }

        pending.drain(..split_at);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn markdown_draft_preserves_source_and_applies_utf8_aligned_edits() {
        let mut draft = MarkdownDraft::from_markdown("# Café\n\nKeep **source**.").unwrap();
        draft.replace_range(2..7, "Notes").unwrap();
        assert_eq!(draft.full_text(), "# Notes\n\nKeep **source**.");
        draft.replace_range(2..7, "📝").unwrap();
        assert_eq!(draft.full_text(), "# 📝\n\nKeep **source**.");
    }

    #[test]
    fn markdown_draft_rejects_non_character_boundaries_without_mutation() {
        let mut draft = MarkdownDraft::from_markdown("a📝b").unwrap();
        assert_eq!(
            draft.replace_range(2..3, "x"),
            Err(DraftError::NotCharBoundary)
        );
        assert_eq!(draft.full_text(), "a📝b");
    }

    #[test]
    fn utf16_selection_and_ranges_round_trip_around_supplementary_characters() {
        let mut draft = MarkdownDraft::from_markdown("A🙂éZ").unwrap();
        assert_eq!(draft.selection_utf16(), 5..5);
        draft.set_selection_utf16(1..3).unwrap();
        assert_eq!(draft.selection_bytes(), 1..5);
        assert_eq!(draft.selection_utf16(), 1..3);
        let (actual, text) = draft.text_for_utf16_range(1..4, 6).unwrap();
        assert_eq!(actual, 1..4);
        assert_eq!(text, "🙂é");
    }

    #[test]
    fn selected_text_search_cycles_matches_and_wraps_with_utf16_offsets() {
        let mut draft = MarkdownDraft::from_markdown("A🙂Z A🙂Z").unwrap();
        draft.set_selection_utf16_oriented(1..3, true).unwrap();

        assert!(draft.find_next_selected_text());
        assert_eq!(draft.selection_utf16(), 6..8);
        assert!(!draft.selection_reversed());

        assert!(draft.find_previous_selected_text());
        assert_eq!(draft.selection_utf16(), 1..3);
        assert!(draft.find_previous_selected_text());
        assert_eq!(draft.selection_utf16(), 6..8, "previous wraps to the end");
        assert!(draft.find_next_selected_text());
        assert_eq!(draft.selection_utf16(), 1..3, "next wraps to the start");
    }

    #[test]
    fn selected_text_search_is_a_noop_without_another_match() {
        let mut draft = MarkdownDraft::from_markdown("only 🙂 here").unwrap();
        draft.set_selection_utf16_oriented(5..7, true).unwrap();
        assert_eq!(draft.selection_utf16(), 5..7);
        assert!(!draft.find_next_selected_text());
        assert!(!draft.find_previous_selected_text());
        assert_eq!(draft.selection_utf16(), 5..7);
        assert!(draft.selection_reversed());

        draft.set_selection_utf16(0..0).unwrap();
        assert!(!draft.find_next_selected_text());
        assert!(!draft.find_previous_selected_text());
        assert_eq!(draft.selection_utf16(), 0..0);
    }

    #[test]
    fn selected_text_search_crosses_large_preview_offsets_without_copying_the_query() {
        let source = format!("needle{}needle", "x".repeat(5000));
        let mut draft = MarkdownDraft::from_markdown(&source).unwrap();
        draft.set_selection_utf16(0..6).unwrap();

        assert!(draft.find_next_selected_text());
        assert_eq!(draft.selection_utf16(), 5006..5012);
        assert!(draft.find_previous_selected_text());
        assert_eq!(draft.selection_utf16(), 0..6);
    }

    #[test]
    fn grapheme_navigation_keeps_combining_and_emoji_sequences_intact() {
        let mut draft = MarkdownDraft::from_markdown("a🙂e\u{301}Z").unwrap();
        assert_eq!(draft.selection_utf16(), 6..6);

        draft.move_selection_by_grapheme(false, false);
        assert_eq!(draft.selection_utf16(), 5..5);
        draft.move_selection_by_grapheme(false, false);
        assert_eq!(draft.selection_utf16(), 3..3);
        draft.move_selection_by_grapheme(false, false);
        assert_eq!(draft.selection_utf16(), 1..1);
        draft.move_selection_by_grapheme(false, false);
        assert_eq!(draft.selection_utf16(), 0..0);
        draft.move_selection_by_grapheme(false, false);
        assert_eq!(draft.selection_utf16(), 0..0);
    }

    #[test]
    fn extended_selection_preserves_anchor_and_reversed_head() {
        let mut draft = MarkdownDraft::from_markdown("a🙂e\u{301}Z").unwrap();
        draft.move_selection_by_grapheme(false, true);
        draft.move_selection_by_grapheme(false, true);
        assert_eq!(draft.selection_utf16(), 3..6);
        assert_eq!(draft.selection_head_utf16(), 3);
        assert!(draft.selection_reversed());

        draft.move_selection_by_grapheme(true, true);
        assert_eq!(draft.selection_utf16(), 5..6);
        assert_eq!(draft.selection_head_utf16(), 5);
        assert!(draft.selection_reversed());

        draft.move_selection_by_grapheme(true, false);
        assert_eq!(draft.selection_utf16(), 6..6);
        assert!(!draft.selection_reversed());
    }

    #[test]
    fn backward_and_forward_deletion_remove_whole_graphemes_and_selections() {
        let mut draft = MarkdownDraft::from_markdown("A🙂e\u{301}Z").unwrap();
        draft.set_selection_utf16(5..5).unwrap();
        assert_eq!(draft.grapheme_deletion_range_utf16(true), 3..5);
        draft.delete_backward().unwrap();
        assert_eq!(draft.full_text(), "A🙂Z");
        assert_eq!(draft.selection_utf16(), 3..3);

        assert_eq!(draft.grapheme_deletion_range_utf16(false), 3..4);
        draft.delete_forward().unwrap();
        assert_eq!(draft.full_text(), "A🙂");
        assert_eq!(draft.selection_utf16(), 3..3);

        draft.set_selection_utf16_oriented(1..3, true).unwrap();
        assert_eq!(draft.grapheme_deletion_range_utf16(true), 1..3);
        assert_eq!(draft.grapheme_deletion_range_utf16(false), 1..3);
        draft.delete_forward().unwrap();
        assert_eq!(draft.full_text(), "A");
        assert_eq!(draft.selection_utf16(), 1..1);
        assert!(!draft.selection_reversed());

        draft.delete_backward().unwrap();
        assert_eq!(draft.full_text(), "");
        assert_eq!(draft.selection_utf16(), 0..0);
        draft.delete_backward().unwrap();
        draft.delete_forward().unwrap();
        assert_eq!(draft.full_text(), "");
        assert_eq!(draft.selection_utf16(), 0..0);
    }

    #[test]
    fn deletion_inside_a_grapheme_or_crlf_removes_the_complete_cluster() {
        let mut combining = MarkdownDraft::from_markdown("e\u{301}X").unwrap();
        combining.set_selection_utf16(1..1).unwrap();
        assert_eq!(combining.grapheme_deletion_range_utf16(true), 0..2);
        assert_eq!(combining.grapheme_deletion_range_utf16(false), 0..2);
        combining.delete_backward().unwrap();
        assert_eq!(combining.full_text(), "X");
        assert_eq!(combining.selection_utf16(), 0..0);

        let mut crlf = MarkdownDraft::from_markdown("a\r\nb").unwrap();
        crlf.set_selection_utf16(1..1).unwrap();
        assert_eq!(crlf.grapheme_deletion_range_utf16(false), 1..3);
        crlf.delete_forward().unwrap();
        assert_eq!(crlf.full_text(), "ab");
        assert_eq!(crlf.selection_utf16(), 1..1);

        let mut partial_grapheme_selection = MarkdownDraft::from_markdown("e\u{301}X").unwrap();
        partial_grapheme_selection
            .set_selection_utf16(1..2)
            .unwrap();
        assert_eq!(
            partial_grapheme_selection.grapheme_deletion_range_utf16(false),
            0..2
        );
        partial_grapheme_selection.delete_forward().unwrap();
        assert_eq!(partial_grapheme_selection.full_text(), "X");

        let mut partial_crlf_selection = MarkdownDraft::from_markdown("a\r\nb").unwrap();
        partial_crlf_selection.set_selection_utf16(1..2).unwrap();
        assert_eq!(
            partial_crlf_selection.grapheme_deletion_range_utf16(false),
            1..3
        );
        partial_crlf_selection.delete_backward().unwrap();
        assert_eq!(partial_crlf_selection.full_text(), "ab");
    }

    #[test]
    fn line_boundary_navigation_and_replacement_reset_selection_direction() {
        let mut draft = MarkdownDraft::from_markdown("first\nsecond").unwrap();
        draft.set_selection_utf16(8..8).unwrap();
        draft.move_selection_to_line_boundary(false, false);
        assert_eq!(draft.selection_utf16(), 6..6);

        draft.set_selection_utf16_oriented(8..11, true).unwrap();
        assert_eq!(draft.selection_head_utf16(), 8);
        draft.move_selection_to_line_boundary(true, false);
        assert_eq!(draft.selection_utf16(), 12..12);

        draft.set_selection_utf16_oriented(7..11, true).unwrap();
        draft.replace_utf16_range(7..11, "row").unwrap();
        assert_eq!(draft.full_text(), "first\nsrowd");
        assert_eq!(draft.selection_utf16(), 10..10);
        assert!(!draft.selection_reversed());
    }

    #[test]
    fn line_boundary_navigation_handles_lf_crlf_and_cr_source() {
        let mut crlf = MarkdownDraft::from_markdown("first\r\nsecond").unwrap();
        crlf.set_selection_utf16(2..2).unwrap();
        crlf.move_selection_to_line_boundary(true, false);
        assert_eq!(crlf.selection_utf16(), 5..5);
        crlf.move_selection_to_line_boundary(false, false);
        assert_eq!(crlf.selection_utf16(), 0..0);

        crlf.set_selection_utf16(8..8).unwrap();
        crlf.move_selection_to_line_boundary(false, false);
        assert_eq!(crlf.selection_utf16(), 7..7);
        crlf.move_selection_to_line_boundary(true, false);
        assert_eq!(crlf.selection_utf16(), 13..13);

        let mut cr_only = MarkdownDraft::from_markdown("first\rsecond").unwrap();
        cr_only.set_selection_utf16(8..8).unwrap();
        cr_only.move_selection_to_line_boundary(false, false);
        assert_eq!(cr_only.selection_utf16(), 6..6);
        cr_only.move_selection_to_line_boundary(true, false);
        assert_eq!(cr_only.selection_utf16(), 12..12);
    }

    #[test]
    fn public_utf16_byte_conversions_preserve_character_boundaries() {
        let draft = MarkdownDraft::from_markdown("A🙂éZ").unwrap();
        assert_eq!(draft.utf16_range_to_bytes(1..3), Ok(1..5));
        assert_eq!(draft.byte_offset_to_utf16(5), Ok(3));
        assert_eq!(
            draft.byte_offset_to_utf16(2),
            Err(DraftError::NotCharBoundary)
        );
    }

    #[test]
    fn utf16_text_query_is_byte_bounded_and_rejects_invalid_ranges() {
        let draft = MarkdownDraft::from_markdown("🙂abcdefgh").unwrap();
        let (actual, text) = draft.text_for_utf16_range(0..10, 4).unwrap();
        assert_eq!(actual, 0..2);
        assert_eq!(text, "🙂");
        assert_eq!(text.len(), 4);
        assert_eq!(
            draft.text_for_utf16_range(0..99, 100),
            Err(DraftError::RangeOutOfBounds)
        );
    }

    #[test]
    fn undo_redo_restore_text_caret_and_reversed_selection() {
        let mut draft = MarkdownDraft::from_markdown("A🙂Z").unwrap();
        draft.set_selection_utf16_oriented(1..3, true).unwrap();
        draft.replace_utf16_range(1..3, "Q").unwrap();
        assert_eq!(draft.full_text(), "AQZ");
        assert_eq!(draft.selection_utf16(), 2..2);
        assert!(draft.can_undo());
        assert!(!draft.can_redo());

        assert!(draft.undo());
        assert_eq!(draft.full_text(), "A🙂Z");
        assert_eq!(draft.selection_utf16(), 1..3);
        assert!(draft.selection_reversed());
        assert!(draft.can_redo());

        assert!(draft.redo());
        assert_eq!(draft.full_text(), "AQZ");
        assert_eq!(draft.selection_utf16(), 2..2);
        assert!(!draft.selection_reversed());
        assert!(!draft.redo());
    }

    #[test]
    fn markdown_delimiter_wrapping_preserves_selection_direction_through_history() {
        let mut draft = MarkdownDraft::from_markdown("A🙂Z").unwrap();
        draft.set_selection_utf16_oriented(1..3, true).unwrap();

        assert!(draft.surround_selection("**", "**").unwrap());
        assert_eq!(draft.full_text(), "A**🙂**Z");
        assert_eq!(draft.selection_utf16(), 3..5);
        assert!(draft.selection_reversed());

        assert!(draft.undo());
        assert_eq!(draft.full_text(), "A🙂Z");
        assert_eq!(draft.selection_utf16(), 1..3);
        assert!(draft.selection_reversed());

        assert!(draft.redo());
        assert_eq!(draft.full_text(), "A**🙂**Z");
        assert_eq!(draft.selection_utf16(), 3..5);
        assert!(draft.selection_reversed());
    }

    #[test]
    fn markdown_delimiter_pair_at_caret_is_undoable_and_redoable() {
        let mut draft = MarkdownDraft::from_markdown("ab").unwrap();
        draft.set_selection_utf16(1..1).unwrap();

        assert!(draft.surround_selection("*", "*").unwrap());
        assert_eq!(draft.full_text(), "a**b");
        assert_eq!(draft.selection_utf16(), 2..2);

        assert!(draft.undo());
        assert_eq!(draft.full_text(), "ab");
        assert_eq!(draft.selection_utf16(), 1..1);

        assert!(draft.redo());
        assert_eq!(draft.full_text(), "a**b");
        assert_eq!(draft.selection_utf16(), 2..2);
    }

    #[test]
    fn toggling_the_same_delimiters_restores_the_exact_original_source() {
        for (source, selection) in [
            ("A🙂Z", 1..3usize),
            ("Café", 0..4),
            ("", 0..0),
            ("a\r\nb", 1..3),
            ("é", 0..1),
        ] {
            let mut draft = MarkdownDraft::from_markdown(source).unwrap();
            draft.set_selection_utf16(selection.clone()).unwrap();
            assert!(!draft.delimiters_active("**", "**"));
            assert!(draft.toggle_delimiters("**", "**").unwrap());
            assert!(draft.delimiters_active("**", "**"));
            assert!(draft.toggle_delimiters("**", "**").unwrap());
            assert_eq!(draft.full_text(), source, "round trip of {source:?}");
            assert_eq!(draft.selection_utf16(), selection);
            assert!(!draft.delimiters_active("**", "**"));
            // Wrap and unwrap are one record each, so one undo restores the
            // wrapped source and a second restores the original.
            assert!(draft.undo());
            assert!(draft.delimiters_active("**", "**"));
            assert!(draft.undo());
            assert_eq!(draft.full_text(), source);
            assert_eq!(draft.selection_utf16(), selection);
        }
    }

    #[test]
    fn toggling_removes_markers_that_wrap_the_selection() {
        // In UTF-16 this source is A=0, *=1, *=2, 🙂=3..5, *=5, *=6, Z=7: the
        // emoji occupies two units, not one.
        let mut draft = MarkdownDraft::from_markdown("A**🙂**Z").unwrap();
        draft.set_selection_utf16(3..5).unwrap();
        assert!(draft.delimiters_active("**", "**"));
        assert!(draft.toggle_delimiters("**", "**").unwrap());
        assert_eq!(draft.full_text(), "A🙂Z");
        assert_eq!(draft.selection_utf16(), 1..3);
        assert!(!draft.delimiters_active("**", "**"));

        // One undo restores both the markers and the original selection.
        assert!(draft.undo());
        assert_eq!(draft.full_text(), "A**🙂**Z");
        assert_eq!(draft.selection_utf16(), 3..5);
        assert!(draft.redo());
        assert_eq!(draft.full_text(), "A🙂Z");
    }

    #[test]
    fn toggling_a_selection_that_is_the_markers_and_their_content_strips_them() {
        // 1..7 in UTF-16 is exactly `**🙂**`; 1..5 would be `**🙂`, whose tail is
        // not a closing marker.
        let mut draft = MarkdownDraft::from_markdown("A**🙂**Z").unwrap();
        draft.set_selection_utf16(1..7).unwrap();
        assert!(draft.delimiters_active("**", "**"));
        assert!(draft.toggle_delimiters("**", "**").unwrap());
        assert_eq!(draft.full_text(), "A🙂Z");
        assert_eq!(draft.selection_utf16(), 1..3, "the content stays selected");
        assert!(draft.undo());
        assert_eq!(draft.full_text(), "A**🙂**Z");
        assert_eq!(draft.selection_utf16(), 1..7);
    }

    #[test]
    fn toggling_an_empty_pair_at_the_caret_removes_it() {
        let mut draft = MarkdownDraft::from_markdown("ab").unwrap();
        draft.set_selection_utf16(1..1).unwrap();
        assert!(!draft.delimiters_active("*", "*"));
        assert!(draft.toggle_delimiters("*", "*").unwrap());
        assert_eq!(draft.full_text(), "a**b");
        assert_eq!(draft.selection_utf16(), 2..2);
        assert!(draft.delimiters_active("*", "*"));
        assert!(draft.toggle_delimiters("*", "*").unwrap());
        assert_eq!(draft.full_text(), "ab");
        assert_eq!(draft.selection_utf16(), 1..1);
    }

    #[test]
    fn a_selection_covering_an_empty_pair_strips_it() {
        // `****` with everything selected is the degenerate case where the head
        // and tail probes read the same bytes; the empty content is correct.
        let mut draft = MarkdownDraft::from_markdown("****").unwrap();
        draft.set_selection_utf16(0..4).unwrap();
        // The selection is exactly prefix+suffix, so case 1 applies and empties
        // it; this is the documented behaviour, not a wrap.
        assert!(draft.delimiters_active("**", "**"));
        assert!(draft.toggle_delimiters("**", "**").unwrap());
        assert_eq!(draft.full_text(), "");
        assert!(draft.undo());
        assert_eq!(draft.full_text(), "****");
        assert_eq!(draft.selection_utf16(), 0..4);
    }

    #[test]
    fn delimiter_state_ignores_pairs_across_a_line_or_code_point_boundary() {
        let mut draft = MarkdownDraft::from_markdown("A*\n*Z").unwrap();
        draft.set_selection_utf16(2..2).unwrap();
        assert!(draft.toggle_delimiters("*", "*").unwrap());
        // No pair is adjacent, so the caret gets a fresh pair at 2..2, not 3..3.
        assert_eq!(draft.full_text(), "A***\n*Z");
    }

    #[test]
    fn a_delimiter_longer_than_the_probe_bound_wraps_instead_of_unwrapping() {
        let long = "x".repeat(MAX_DELIMITER_BYTES + 1);
        let mut draft = MarkdownDraft::from_markdown("ab").unwrap();
        draft.set_selection_utf16(1..1).unwrap();
        assert!(!draft.delimiters_active(&long, &long));
        assert!(draft.toggle_delimiters(&long, &long).unwrap());
        assert_eq!(draft.full_text(), format!("a{long}{long}b"));
    }

    #[test]
    fn delimiters_near_the_document_edges_do_not_read_past_the_bounds() {
        let mut draft = MarkdownDraft::from_markdown("**x**").unwrap();
        draft.set_selection_utf16(0..5).unwrap();
        assert!(draft.delimiters_active("**", "**"));
        assert!(draft.toggle_delimiters("**", "**").unwrap());
        assert_eq!(draft.full_text(), "x");

        let mut draft = MarkdownDraft::from_markdown("**x**").unwrap();
        draft.set_selection_utf16(2..3).unwrap();
        assert!(draft.toggle_delimiters("**", "**").unwrap());
        assert_eq!(draft.full_text(), "x");
        assert_eq!(draft.selection_utf16(), 0..1);
    }

    #[test]
    fn query_search_wraps_once_and_reports_utf16_ranges() {
        let mut draft = MarkdownDraft::from_markdown("one cat two cat").unwrap();
        draft.set_selection_utf16(4..7).unwrap();
        assert!(draft.find_query("cat", false));
        assert_eq!(draft.selection_utf16(), 12..15, "forward search");
        // From the last hit the next one wraps to the start, which is the
        // behaviour a search field needs: pressing Enter never gets stuck.
        assert!(draft.find_query("cat", false));
        assert_eq!(draft.selection_utf16(), 4..7, "forward search wraps");
        assert!(!draft.selection_reversed());
        assert!(draft.find_query("cat", true));
        assert_eq!(draft.selection_utf16(), 12..15, "backward search wraps");
    }

    #[test]
    fn query_search_leaves_the_selection_alone_on_a_miss_or_empty_query() {
        let mut draft = MarkdownDraft::from_markdown("one cat two").unwrap();
        draft.set_selection_utf16(4..7).unwrap();
        assert!(!draft.find_query("", false), "an empty query never matches");
        assert!(!draft.find_query("", true));
        assert_eq!(draft.selection_utf16(), 4..7);
        assert!(!draft.find_query("dog", false));
        assert_eq!(draft.selection_utf16(), 4..7, "a miss does not move");
        assert_eq!(draft.full_text(), "one cat two");
    }

    #[test]
    fn query_search_never_returns_a_range_that_splits_a_code_point() {
        // In UTF-16 this source is 🙂=0..2, x=2..3, 🙂=3..5. Searching forward
        // from the start finds the first emoji; searching forward from inside
        // that hit starts after it, so the next call finds the second one. Every
        // returned range covers a whole code point.
        let mut draft = MarkdownDraft::from_markdown("🙂x🙂").unwrap();
        draft.set_selection_utf16(0..0).unwrap();
        assert!(draft.find_query("🙂", false));
        assert_eq!(draft.selection_utf16(), 0..2);
        assert_eq!(draft.window_or_empty(&draft.selection_bytes()), "🙂");
        assert!(draft.find_query("🙂", false));
        assert_eq!(draft.selection_utf16(), 3..5);
        assert_eq!(draft.window_or_empty(&draft.selection_bytes()), "🙂");
        // And a wrap back to the start rather than a third, imaginary match.
        assert!(draft.find_query("🙂", false));
        assert_eq!(draft.selection_utf16(), 0..2);
        assert_eq!(draft.window_or_empty(&(draft.selection_bytes())), "🙂");
    }

    #[test]
    fn a_query_longer_than_one_window_declines_instead_of_searching_a_prefix() {
        let mut draft = MarkdownDraft::from_markdown("ab").unwrap();
        let long = "x".repeat(CHUNKED_SOURCE_QUERY_BYTES + 1);
        draft.set_selection_utf16(1..1).unwrap();
        assert!(!draft.find_query(&long, false));
        assert_eq!(draft.selection_utf16(), 1..1);
    }

    #[test]
    fn match_counting_reports_a_capped_lower_bound_rather_than_a_wrong_total() {
        let draft = MarkdownDraft::from_markdown("one cat two cat").unwrap();
        assert_eq!(draft.count_matches("cat", 0), (2, false));
        assert_eq!(draft.count_matches("dog", 0), (0, false));
        assert_eq!(draft.count_matches("", 0), (0, false));
        // A limit stops the scan and says so, so the caller can print "at least".
        assert_eq!(draft.count_matches("cat", 1), (1, true));
        assert_eq!(draft.count_matches("cat", 2), (2, true));
        assert_eq!(draft.count_matches("cat", 3), (2, false));

        // Overlapping occurrences count, which is what makes the number agree
        // with what repeated search actually visits.
        let overlapping = MarkdownDraft::from_markdown("aaaa").unwrap();
        assert_eq!(overlapping.count_matches("aa", 0), (3, false));
    }

    #[test]
    fn match_counting_survives_supplementary_and_line_break_queries() {
        let draft = MarkdownDraft::from_markdown("🙂\r\n🙂\n🙂").unwrap();
        assert_eq!(draft.count_matches("🙂", 0), (3, false));
        assert_eq!(draft.count_matches("\n", 0), (2, false));
        assert_eq!(draft.count_matches("\r\n", 0), (1, false));
    }

    #[test]
    fn over_limit_markdown_wrapping_is_atomic() {
        let source = "x".repeat(MAX_MARKDOWN_DRAFT_BYTES);
        let mut draft = MarkdownDraft::from_markdown(&source).unwrap();
        draft.set_selection_utf16(0..0).unwrap();

        assert_eq!(
            draft.surround_selection("**", "**"),
            Err(DraftError::ExceedsLimit)
        );
        assert_eq!(draft.full_text(), source);
        assert_eq!(draft.selection_utf16(), 0..0);
        assert!(!draft.can_undo());
    }

    #[test]
    fn separate_replacement_callbacks_remain_separate_undo_groups() {
        let mut draft = MarkdownDraft::from_markdown("ab").unwrap();
        draft.set_selection_utf16(2..2).unwrap();
        draft.replace_utf16_range(1..2, "B").unwrap();
        draft.replace_utf16_range(2..2, "C").unwrap();
        assert_eq!(draft.full_text(), "aBC");
        assert_eq!(draft.history.undo.len(), 2);

        assert!(draft.undo());
        assert_eq!(draft.full_text(), "aB");
        assert!(draft.undo());
        assert_eq!(draft.full_text(), "ab");
        assert!(!draft.undo());
    }

    #[test]
    fn undo_redo_preserve_grapheme_safe_deletion() {
        let original = "A🙂e\u{301}Z";
        let mut draft = MarkdownDraft::from_markdown(original).unwrap();
        draft.set_selection_utf16(5..5).unwrap();
        draft.delete_backward().unwrap();
        assert_eq!(draft.full_text(), "A🙂Z");
        assert_eq!(draft.selection_utf16(), 3..3);

        assert!(draft.undo());
        assert_eq!(draft.full_text(), original);
        assert_eq!(draft.selection_utf16(), 5..5);
        assert!(draft.redo());
        assert_eq!(draft.full_text(), "A🙂Z");
        assert_eq!(draft.selection_utf16(), 3..3);
    }

    #[test]
    fn no_op_replacement_does_not_create_a_record_but_can_end_composition() {
        let mut draft = MarkdownDraft::from_markdown("abc").unwrap();
        draft.set_selection_utf16(1..1).unwrap();
        draft.replace_utf16_range(1..1, "").unwrap();
        assert!(!draft.can_undo());
        assert!(draft.history.undo.is_empty());

        draft.replace_and_mark_utf16_range(1..1, "x", 1..1).unwrap();
        assert!(draft.can_undo());
        draft.replace_utf16_range(2..2, "").unwrap();
        assert_eq!(draft.marked_range_utf16(), None);
        assert_eq!(
            draft.history.undo.len(),
            1,
            "the no-op adds no second record"
        );
        assert!(draft.undo());
        assert_eq!(draft.full_text(), "abc");
    }

    #[test]
    fn undo_cancels_unchanged_ime_preedit_before_older_edits() {
        let mut draft = MarkdownDraft::from_markdown("abc").unwrap();
        draft.replace_range(0..0, "x").unwrap();
        draft.set_selection_utf16(1..1).unwrap();
        draft.replace_and_mark_utf16_range(1..2, "a", 0..1).unwrap();
        assert_eq!(draft.full_text(), "xabc");
        assert_eq!(draft.marked_range_utf16(), Some(1..2));
        assert!(draft.can_undo());

        assert!(draft.undo(), "the first undo cancels the unchanged preedit");
        assert_eq!(draft.full_text(), "xabc");
        assert_eq!(draft.selection_utf16(), 1..1);
        assert_eq!(draft.marked_range_utf16(), None);
        assert!(draft.can_undo(), "the older text edit remains available");

        assert!(draft.undo());
        assert_eq!(draft.full_text(), "abc");
    }

    #[test]
    fn undo_during_ime_preedit_clears_mark_and_redo_restores_committed_text() {
        let mut draft = MarkdownDraft::from_markdown("A🙂Z").unwrap();
        draft.set_selection_utf16_oriented(1..3, true).unwrap();
        draft
            .replace_and_mark_utf16_range(1..3, "かな", 2..2)
            .unwrap();
        assert_eq!(draft.marked_range_utf16(), Some(1..3));

        assert!(draft.undo());
        assert_eq!(draft.full_text(), "A🙂Z");
        assert_eq!(draft.selection_utf16(), 1..3);
        assert!(draft.selection_reversed());
        assert_eq!(draft.marked_range_utf16(), None);
        assert!(draft.can_redo());

        assert!(draft.redo());
        assert_eq!(draft.full_text(), "AかなZ");
        assert_eq!(draft.selection_utf16(), 3..3);
        assert!(!draft.selection_reversed());
        assert_eq!(draft.marked_range_utf16(), None);
    }

    #[test]
    fn ime_preedit_updates_and_commit_form_one_undoable_edit() {
        let mut draft = MarkdownDraft::from_markdown("A🙂Z").unwrap();
        draft.set_selection_utf16_oriented(1..3, true).unwrap();

        draft
            .replace_and_mark_utf16_range(1..3, "かな", 2..2)
            .unwrap();
        assert_eq!(draft.full_text(), "AかなZ");
        assert!(draft.can_undo());
        draft
            .replace_and_mark_utf16_range(1..3, "かな🙂", 2..4)
            .unwrap();
        assert_eq!(draft.full_text(), "Aかな🙂Z");
        draft.replace_utf16_range(1..5, "仮名").unwrap();
        assert_eq!(draft.full_text(), "A仮名Z");
        assert_eq!(draft.marked_range_utf16(), None);
        assert_eq!(
            draft.history.undo.len(),
            1,
            "the IME session is one edit group"
        );

        assert!(draft.undo());
        assert_eq!(draft.full_text(), "A🙂Z");
        assert_eq!(draft.selection_utf16(), 1..3);
        assert!(draft.selection_reversed());
        assert!(draft.redo());
        assert_eq!(draft.full_text(), "A仮名Z");
        assert_eq!(draft.selection_utf16(), 3..3);
    }

    #[test]
    fn undo_history_obeys_byte_and_entry_budgets_and_clears_redo_on_new_edits() {
        let half = MAX_UNDO_HISTORY_BYTES / 2;
        let original = "a".repeat(half * 2);
        let mut draft = MarkdownDraft::from_markdown(&original).unwrap();
        let first_half = "b".repeat(half);
        let second_half = "c".repeat(half);
        draft.replace_range(0..half, &first_half).unwrap();
        draft.replace_range(half..half * 2, &second_half).unwrap();
        assert!(draft.history_payload_bytes() <= MAX_UNDO_HISTORY_BYTES);
        assert_eq!(draft.history.undo.len(), 1, "the oldest record is evicted");
        assert!(draft.undo());
        assert_eq!(
            draft.full_text(),
            format!("{first_half}{}", "a".repeat(half))
        );
        assert!(!draft.undo(), "an evicted operation cannot be undone");
        assert!(draft.redo());
        assert_eq!(draft.full_text(), format!("{first_half}{second_half}"));

        let mut entries = MarkdownDraft::from_markdown("").unwrap();
        for _ in 0..=MAX_UNDO_HISTORY_ENTRIES {
            let end = entries.len_bytes();
            entries.replace_range(end..end, "x").unwrap();
        }
        assert_eq!(entries.history.undo.len(), MAX_UNDO_HISTORY_ENTRIES);
        for _ in 0..MAX_UNDO_HISTORY_ENTRIES {
            assert!(entries.undo());
        }
        assert_eq!(entries.full_text(), "x");
        assert!(!entries.undo());

        let mut branched = MarkdownDraft::from_markdown("ab").unwrap();
        branched.replace_range(2..2, "c").unwrap();
        assert!(branched.undo());
        assert!(branched.can_redo());
        branched.replace_range(1..1, "x").unwrap();
        assert!(
            !branched.can_redo(),
            "a new edit invalidates the redo branch"
        );
    }

    #[test]
    fn unrecordable_large_edit_clears_history_without_rejecting_the_edit() {
        let source = "a".repeat(MAX_UNDO_HISTORY_BYTES / 2 + 1);
        let replacement = "b".repeat(source.len());
        let mut draft = MarkdownDraft::from_markdown(&source).unwrap();
        draft.replace_range(0..1, "x").unwrap();
        assert!(draft.can_undo());

        draft.replace_range(0..source.len(), &replacement).unwrap();
        assert_eq!(draft.full_text(), replacement);
        assert!(!draft.can_undo());
        assert!(!draft.can_redo());
        assert!(draft.history_payload_bytes() <= MAX_UNDO_HISTORY_BYTES);
    }

    #[test]
    fn native_replacement_and_marked_text_update_selection_atomically() {
        let mut draft = MarkdownDraft::from_markdown("A🙂Z").unwrap();
        draft
            .replace_and_mark_utf16_range(1..3, "かな🙂", 2..4)
            .unwrap();
        assert_eq!(draft.full_text(), "Aかな🙂Z");
        assert_eq!(draft.marked_range_utf16(), Some(1..5));
        assert_eq!(draft.selection_utf16(), 3..5);
        draft.unmark_text();
        assert_eq!(draft.marked_range_utf16(), None);

        let before = draft.full_text();
        assert_eq!(
            draft.replace_utf16_range(0..99, "reject"),
            Err(DraftError::RangeOutOfBounds)
        );
        assert_eq!(draft.full_text(), before);
    }

    #[test]
    fn over_limit_native_edit_is_rejected_without_changing_draft_or_selection() {
        let mut draft = MarkdownDraft::new();
        let full = "x".repeat(MAX_MARKDOWN_DRAFT_BYTES);
        draft.replace_range(0..0, &full).unwrap();
        draft.set_selection_utf16(0..0).unwrap();
        assert_eq!(
            draft.replace_utf16_range(0..0, "y"),
            Err(DraftError::ExceedsLimit)
        );
        assert_eq!(draft.len_bytes(), MAX_MARKDOWN_DRAFT_BYTES);
        assert_eq!(draft.selection_utf16(), 0..0);
    }

    #[test]
    fn markdown_draft_rejects_bad_ranges_without_mutation() {
        let mut draft = MarkdownDraft::from_markdown("text").unwrap();
        assert_eq!(
            draft.replace_range(3..2, "x"),
            Err(DraftError::RangeOutOfBounds)
        );
        assert_eq!(
            draft.replace_range(0..5, "x"),
            Err(DraftError::RangeOutOfBounds)
        );
        assert_eq!(draft.full_text(), "text");
    }

    #[test]
    fn markdown_draft_enforces_hard_byte_limit_atomically() {
        let mut draft = MarkdownDraft::new();
        let input = "x".repeat(MAX_MARKDOWN_DRAFT_BYTES);
        draft.replace_range(0..0, &input).unwrap();
        assert_eq!(draft.len_bytes(), MAX_MARKDOWN_DRAFT_BYTES);
        assert_eq!(
            draft.replace_range(MAX_MARKDOWN_DRAFT_BYTES..MAX_MARKDOWN_DRAFT_BYTES, "y"),
            Err(DraftError::ExceedsLimit)
        );
        assert_eq!(draft.len_bytes(), MAX_MARKDOWN_DRAFT_BYTES);
        assert!(MarkdownDraft::from_markdown(&format!("{input}z")).is_err());
    }

    #[test]
    fn markdown_draft_can_delete_and_replace_without_rewriting_other_source() {
        // The old assertion here checked that a `String` did not reallocate, which
        // is meaningless for a piece table. What actually matters for the piece
        // table is that the retained backing storage does not grow with the edit
        // count, because an edit copies only the touched leaves.
        let mut draft = MarkdownDraft::from_markdown("one\n> keep this\nthree").unwrap();
        let backing = draft.source.retained_backing_bytes();
        draft.replace_range(0..4, "").unwrap();
        assert_eq!(draft.full_text(), "> keep this\nthree");
        assert!(
            draft.source.retained_backing_bytes() <= backing + 4096,
            "one edit must not retain more than a leaf of new backing storage"
        );
    }

    #[test]
    fn default_draft_is_empty_and_retains_no_document_storage() {
        // Replaces a `String::with_capacity(10 MiB)` assertion. The piece table
        // made the 10 MiB up-front reservation unnecessary, and asserting it is
        // gone is the point: an empty draft should not hold a document budget.
        let draft = MarkdownDraft::default();
        assert!(draft.is_empty());
        assert_eq!(draft.len_bytes(), 0);
        assert_eq!(
            draft.source.retained_backing_bytes(),
            0,
            "an empty draft must not reserve the document cap"
        );
    }

    #[test]
    fn empty_input_has_no_windows() {
        let mut input = Cursor::new(Vec::<u8>::new());
        let mut visited = Vec::new();
        let result = visit_utf8_windows(&mut input, 4, |window| {
            visited.push(window.to_owned());
            ControlFlow::<()>::Continue(())
        })
        .unwrap();

        assert_eq!(result, ControlFlow::Continue(WindowStats::default()));
        assert!(visited.is_empty());
    }

    #[test]
    fn splits_only_at_utf8_boundaries_and_preserves_all_text() {
        let source = "abé界🙂cd";
        let mut input = Cursor::new(source.as_bytes());
        let mut windows = Vec::new();
        let result = visit_utf8_windows(&mut input, 5, |window| {
            assert!(window.len() <= 5);
            windows.push(window.to_owned());
            ControlFlow::<()>::Continue(())
        })
        .unwrap();

        assert_eq!(windows.concat(), source);
        assert_eq!(
            result,
            ControlFlow::Continue(WindowStats {
                windows: 4,
                bytes: 13
            })
        );
    }

    #[test]
    fn handles_a_code_point_straddling_the_window_limit() {
        let source = "abcéz";
        let mut input = Cursor::new(source.as_bytes());
        let mut windows = Vec::new();
        visit_utf8_windows(&mut input, 4, |window| {
            assert!(window.len() <= 4);
            windows.push(window.to_owned());
            ControlFlow::<()>::Continue(())
        })
        .unwrap();

        assert_eq!(windows, vec!["abc".to_owned(), "éz".to_owned()]);
    }

    #[test]
    fn reports_invalid_utf8_instead_of_lossy_replacement() {
        let mut input = Cursor::new([b'a', 0xff, b'b']);
        let mut visits = 0;
        let error = visit_utf8_windows(&mut input, 4, |_| {
            visits += 1;
            ControlFlow::<()>::Continue(())
        })
        .unwrap_err();

        assert_eq!(error.kind(), ErrorKind::InvalidData);
        assert_eq!(visits, 0);
    }

    #[test]
    fn callback_can_stop_after_one_window_with_bounded_read_ahead() {
        let mut input = Cursor::new(b"abcdefgh".to_vec());
        let result = visit_utf8_windows(&mut input, 4, |_| ControlFlow::Break("stop")).unwrap();

        assert_eq!(result, ControlFlow::Break("stop"));
        assert_eq!(input.position(), 8);
    }

    #[test]
    fn rejects_limits_outside_the_hard_bound() {
        let mut input = Cursor::new(b"text".to_vec());
        for limit in [3, TARGET_WINDOW_BYTES + 1] {
            let error = visit_utf8_windows(&mut input, limit, |_| ControlFlow::<()>::Continue(()))
                .unwrap_err();
            assert_eq!(error.kind(), ErrorKind::InvalidInput);
        }
    }
}
