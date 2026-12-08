//! Bounded, UTF-8-safe Markdown text primitives.
//!
//! The streaming helper below is only a low-level input primitive. It does not
//! parse Markdown, enforce a process-wide plaintext budget, or prevent a
//! callback from retaining/copying the borrowed text. The caller must keep
//! callbacks short and account for every copy it creates.

use std::io::{self, Error, ErrorKind, Read};
use std::ops::{ControlFlow, Range};
use unicode_segmentation::UnicodeSegmentation;

/// Maximum bytes in an ordinary active text window used by the v7 design.
/// This is a target for future integration, not a measured memory guarantee.
pub const TARGET_WINDOW_BYTES: usize = 64 * 1024;

/// Hard logical byte limit for the temporary, in-memory Markdown edit model.
///
/// This model is deliberately limited to one small draft. It is not the final
/// long-document editor or secure scroll lease. The input widget, renderer,
/// caller-owned buffers, and allocator behavior are outside this model's bound.
pub const MAX_MARKDOWN_DRAFT_BYTES: usize = TARGET_WINDOW_BYTES;

/// A small UTF-8 Markdown draft with a fixed-capacity text buffer.
///
/// It preserves Markdown as source text and performs byte-range edits only at
/// UTF-8 character boundaries. It has no parser, file I/O, undo history, or
/// claim that copies made elsewhere in the application are erased. The backing
/// allocation is reserved once to the draft limit, so accepted edits do not
/// need to grow the buffer.
#[derive(Debug, Eq, PartialEq)]
pub struct MarkdownDraft {
    source: String,
    selection: Range<usize>,
    selection_reversed: bool,
    marked_range: Option<Range<usize>>,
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

impl MarkdownDraft {
    /// Create an empty draft with storage reserved up to its hard byte limit.
    pub fn new() -> Self {
        Self {
            source: String::with_capacity(MAX_MARKDOWN_DRAFT_BYTES),
            selection: 0..0,
            selection_reversed: false,
            marked_range: None,
        }
    }

    /// Create a draft from Markdown source if it fits the byte limit.
    pub fn from_markdown(source: &str) -> Result<Self, DraftError> {
        if source.len() > MAX_MARKDOWN_DRAFT_BYTES {
            return Err(DraftError::ExceedsLimit);
        }
        let mut draft = Self::new();
        draft.source.push_str(source);
        draft.selection = source.len()..source.len();
        draft.selection_reversed = false;
        Ok(draft)
    }

    /// Borrow the current Markdown source without making a copy.
    pub fn as_markdown(&self) -> &str {
        &self.source
    }

    /// Current source size in bytes.
    pub fn len_bytes(&self) -> usize {
        self.source.len()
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
                adjacent_grapheme_boundary(&self.source, head, forward)
            } else if forward {
                self.selection.end
            } else {
                self.selection.start
            };
            self.set_selection_bytes(target..target, false);
            return;
        }

        let anchor = self.selection_anchor_byte();
        let target = adjacent_grapheme_boundary(&self.source, head, forward);
        self.set_selection_bytes(anchor.min(target)..anchor.max(target), target < anchor);
    }

    /// Move the active head to the start or end of its source line.
    pub fn move_selection_to_line_boundary(&mut self, to_end: bool, extend: bool) {
        let head = self.selection_head_byte();
        let (line_start, line_end) = line_bounds(&self.source, head);
        let target = if to_end { line_end } else { line_start };
        if !extend {
            self.set_selection_bytes(target..target, false);
            return;
        }

        let anchor = self.selection_anchor_byte();
        self.set_selection_bytes(anchor.min(target)..anchor.max(target), target < anchor);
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
            grapheme_deletion_range(&self.source, self.selection_head_byte(), backward)
        } else {
            let selection = self
                .utf16_range_to_bytes(self.selection_utf16())
                .expect("draft selection is a valid UTF-16 range");
            expand_to_grapheme_boundaries(&self.source, selection)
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

    /// Borrow at most `max_bytes` from a requested native UTF-16 range.
    ///
    /// Returns the actual UTF-16 range alongside the borrowed text. The caller
    /// may copy that slice for an OS text-input API; the requested range is never
    /// materialized as an unbounded `String` by this model.
    pub fn text_for_utf16_range(
        &self,
        range: Range<usize>,
        max_bytes: usize,
    ) -> Result<(Range<usize>, &str), DraftError> {
        let requested = self.utf16_range_to_bytes(range)?;
        let cap = requested.start.saturating_add(max_bytes).min(requested.end);
        let mut end = cap;
        while !self.source.is_char_boundary(end) {
            end -= 1;
        }
        let actual_bytes = requested.start..end;
        let actual_utf16 = self.byte_range_to_utf16(actual_bytes.clone())?;
        Ok((actual_utf16, &self.source[actual_bytes]))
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
    pub fn replace_and_mark_utf16_range(
        &mut self,
        range: Range<usize>,
        replacement: &str,
        selected_range_in_replacement: Range<usize>,
    ) -> Result<(), DraftError> {
        let replacement_selection =
            utf16_range_to_byte_range(replacement, selected_range_in_replacement)?;
        let replace_bytes = self.utf16_range_to_bytes(range)?;
        let inserted_start = replace_bytes.start;
        self.replace_range(replace_bytes, replacement)?;
        let inserted_end = inserted_start + replacement.len();
        let selection = (inserted_start + replacement_selection.start)
            ..(inserted_start + replacement_selection.end);
        if selection.start > inserted_end || selection.end > inserted_end {
            return Err(DraftError::RangeOutOfBounds);
        }
        self.selection = selection;
        self.selection_reversed = false;
        self.marked_range = (inserted_start < inserted_end).then_some(inserted_start..inserted_end);
        Ok(())
    }

    /// Clear the IME composition mark without changing source text.
    pub fn unmark_text(&mut self) {
        self.marked_range = None;
    }

    /// Convert a native UTF-16 range to a UTF-8 byte range in the draft.
    ///
    /// Surrogate-interior endpoints expand outward to the containing character's
    /// boundaries, preventing native offsets from splitting a Rust `char`.
    pub fn utf16_range_to_bytes(&self, range: Range<usize>) -> Result<Range<usize>, DraftError> {
        utf16_range_to_byte_range(&self.source, range)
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
        self.selection = range;
        self.selection_reversed = reversed && self.selection.start != self.selection.end;
        self.marked_range = None;
    }

    fn byte_range_to_utf16(&self, range: Range<usize>) -> Result<Range<usize>, DraftError> {
        byte_range_to_utf16(&self.source, range)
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
        if range.start > range.end || range.end > self.source.len() {
            return Err(DraftError::RangeOutOfBounds);
        }
        if !self.source.is_char_boundary(range.start) || !self.source.is_char_boundary(range.end) {
            return Err(DraftError::NotCharBoundary);
        }

        let replaced_bytes = range.end - range.start;
        let final_bytes = self
            .source
            .len()
            .checked_sub(replaced_bytes)
            .and_then(|remaining| remaining.checked_add(replacement.len()))
            .ok_or(DraftError::ExceedsLimit)?;
        if final_bytes > MAX_MARKDOWN_DRAFT_BYTES {
            return Err(DraftError::ExceedsLimit);
        }

        let caret = range.start + replacement.len();
        self.source.replace_range(range, replacement);
        self.selection = caret..caret;
        self.selection_reversed = false;
        self.marked_range = None;
        debug_assert!(self.source.len() <= MAX_MARKDOWN_DRAFT_BYTES);
        Ok(())
    }
}

fn adjacent_grapheme_boundary(text: &str, byte_offset: usize, forward: bool) -> usize {
    let boundaries = text
        .grapheme_indices(true)
        .map(|(offset, _)| offset)
        .chain([text.len()]);
    if forward {
        boundaries
            .filter(|boundary| *boundary > byte_offset)
            .min()
            .unwrap_or(text.len())
    } else {
        boundaries
            .filter(|boundary| *boundary < byte_offset)
            .max()
            .unwrap_or(0)
    }
}

fn grapheme_deletion_range(text: &str, byte_offset: usize, backward: bool) -> Range<usize> {
    let mut previous = byte_offset..byte_offset;
    for (start, grapheme) in text.grapheme_indices(true) {
        let end = start + grapheme.len();
        if byte_offset > start && byte_offset < end {
            return start..end;
        }
        if backward {
            if byte_offset < end {
                return previous;
            }
            previous = start..end;
        } else if byte_offset <= start {
            return start..end;
        }
    }

    if backward {
        previous
    } else {
        text.len()..text.len()
    }
}

fn expand_to_grapheme_boundaries(text: &str, range: Range<usize>) -> Range<usize> {
    let mut expanded = range;
    for (start, grapheme) in text.grapheme_indices(true) {
        let end = start + grapheme.len();
        if expanded.start > start && expanded.start < end {
            expanded.start = start;
        }
        if expanded.end > start && expanded.end < end {
            expanded.end = end;
        }
    }
    expanded
}

fn line_bounds(text: &str, byte_offset: usize) -> (usize, usize) {
    let bytes = text.as_bytes();
    let mut line_start = 0;
    let mut cursor = 0;

    while cursor < bytes.len() {
        if matches!(bytes[cursor], b'\r' | b'\n') {
            let break_len = if bytes[cursor] == b'\r' && bytes.get(cursor + 1) == Some(&b'\n') {
                2
            } else {
                1
            };
            let break_end = cursor + break_len;
            if byte_offset < break_end {
                return (line_start, cursor);
            }
            line_start = break_end;
            cursor = break_end;
        } else {
            let character_len = text[cursor..]
                .chars()
                .next()
                .expect("cursor is within a UTF-8 string")
                .len_utf8();
            cursor += character_len;
        }
    }

    (line_start, text.len())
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

fn byte_range_to_utf16(text: &str, range: Range<usize>) -> Result<Range<usize>, DraftError> {
    if range.start > range.end || range.end > text.len() {
        return Err(DraftError::RangeOutOfBounds);
    }
    if !text.is_char_boundary(range.start) || !text.is_char_boundary(range.end) {
        return Err(DraftError::NotCharBoundary);
    }
    let start = text[..range.start].encode_utf16().count();
    let end = start + text[range.clone()].encode_utf16().count();
    Ok(start..end)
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
        assert_eq!(draft.as_markdown(), "# Notes\n\nKeep **source**.");
        draft.replace_range(2..7, "📝").unwrap();
        assert_eq!(draft.as_markdown(), "# 📝\n\nKeep **source**.");
    }

    #[test]
    fn markdown_draft_rejects_non_character_boundaries_without_mutation() {
        let mut draft = MarkdownDraft::from_markdown("a📝b").unwrap();
        assert_eq!(
            draft.replace_range(2..3, "x"),
            Err(DraftError::NotCharBoundary)
        );
        assert_eq!(draft.as_markdown(), "a📝b");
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
        assert_eq!(draft.as_markdown(), "A🙂Z");
        assert_eq!(draft.selection_utf16(), 3..3);

        assert_eq!(draft.grapheme_deletion_range_utf16(false), 3..4);
        draft.delete_forward().unwrap();
        assert_eq!(draft.as_markdown(), "A🙂");
        assert_eq!(draft.selection_utf16(), 3..3);

        draft
            .set_selection_utf16_oriented(1..3, true)
            .unwrap();
        assert_eq!(draft.grapheme_deletion_range_utf16(true), 1..3);
        assert_eq!(draft.grapheme_deletion_range_utf16(false), 1..3);
        draft.delete_forward().unwrap();
        assert_eq!(draft.as_markdown(), "A");
        assert_eq!(draft.selection_utf16(), 1..1);
        assert!(!draft.selection_reversed());

        draft.delete_backward().unwrap();
        assert_eq!(draft.as_markdown(), "");
        assert_eq!(draft.selection_utf16(), 0..0);
        draft.delete_backward().unwrap();
        draft.delete_forward().unwrap();
        assert_eq!(draft.as_markdown(), "");
        assert_eq!(draft.selection_utf16(), 0..0);
    }

    #[test]
    fn deletion_inside_a_grapheme_or_crlf_removes_the_complete_cluster() {
        let mut combining = MarkdownDraft::from_markdown("e\u{301}X").unwrap();
        combining.set_selection_utf16(1..1).unwrap();
        assert_eq!(combining.grapheme_deletion_range_utf16(true), 0..2);
        assert_eq!(combining.grapheme_deletion_range_utf16(false), 0..2);
        combining.delete_backward().unwrap();
        assert_eq!(combining.as_markdown(), "X");
        assert_eq!(combining.selection_utf16(), 0..0);

        let mut crlf = MarkdownDraft::from_markdown("a\r\nb").unwrap();
        crlf.set_selection_utf16(1..1).unwrap();
        assert_eq!(crlf.grapheme_deletion_range_utf16(false), 1..3);
        crlf.delete_forward().unwrap();
        assert_eq!(crlf.as_markdown(), "ab");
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
        assert_eq!(partial_grapheme_selection.as_markdown(), "X");

        let mut partial_crlf_selection = MarkdownDraft::from_markdown("a\r\nb").unwrap();
        partial_crlf_selection
            .set_selection_utf16(1..2)
            .unwrap();
        assert_eq!(
            partial_crlf_selection.grapheme_deletion_range_utf16(false),
            1..3
        );
        partial_crlf_selection.delete_backward().unwrap();
        assert_eq!(partial_crlf_selection.as_markdown(), "ab");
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
        assert_eq!(draft.as_markdown(), "first\nsrowd");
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
    fn native_replacement_and_marked_text_update_selection_atomically() {
        let mut draft = MarkdownDraft::from_markdown("A🙂Z").unwrap();
        draft
            .replace_and_mark_utf16_range(1..3, "かな🙂", 2..4)
            .unwrap();
        assert_eq!(draft.as_markdown(), "Aかな🙂Z");
        assert_eq!(draft.marked_range_utf16(), Some(1..5));
        assert_eq!(draft.selection_utf16(), 3..5);
        draft.unmark_text();
        assert_eq!(draft.marked_range_utf16(), None);

        let before = draft.as_markdown().to_owned();
        assert_eq!(
            draft.replace_utf16_range(0..99, "reject"),
            Err(DraftError::RangeOutOfBounds)
        );
        assert_eq!(draft.as_markdown(), before);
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
        assert_eq!(draft.as_markdown(), "text");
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
        let mut draft = MarkdownDraft::from_markdown("one\n> keep this\nthree").unwrap();
        let capacity = draft.source.capacity();
        draft.replace_range(0..4, "").unwrap();
        assert_eq!(draft.as_markdown(), "> keep this\nthree");
        assert_eq!(draft.source.capacity(), capacity);
    }

    #[test]
    fn default_draft_reserves_the_same_bounded_capacity() {
        let draft = MarkdownDraft::default();
        assert!(draft.source.capacity() >= MAX_MARKDOWN_DRAFT_BYTES);
        assert!(draft.is_empty());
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
