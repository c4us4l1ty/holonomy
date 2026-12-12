//! Chunked UTF-8 source storage for long-document editor experiments.
//!
//! This prototype keeps immutable source leaves small and exposes bounded copy
//! APIs instead of a whole-document `String` accessor. Edits rebuild a flat
//! descriptor index in O(number of pieces), but do not rescan or flatten the
//! document; fragmentation beyond a fixed descriptor budget triggers a
//! streaming re-chunk. Benchmark before integrating it into the GPUI shell or
//! treating it as production-ready.

use crate::visit_utf8_windows;
use std::collections::HashSet;
use std::io::{ErrorKind, Read};
use std::ops::{ControlFlow, Range};
use std::sync::Arc;

/// Maximum bytes in one immutable UTF-8 backing leaf.
pub const CHUNKED_SOURCE_LEAF_BYTES: usize = 4 * 1024;
/// Maximum bytes returned by one text window or exact-search query.
pub const CHUNKED_SOURCE_QUERY_BYTES: usize = 4 * 1024;
/// Hard logical source bound for this storage prototype.
pub const MAX_CHUNKED_SOURCE_BYTES: usize = 10 * 1024 * 1024;
/// Maximum live piece descriptors before a streaming local-leaf compaction.
pub const MAX_CHUNKED_SOURCE_PIECES: usize =
    MAX_CHUNKED_SOURCE_BYTES.div_ceil(CHUNKED_SOURCE_LEAF_BYTES) * 4;
/// Maximum visible-line descriptors returned by one viewport request.
pub const MAX_VISIBLE_LINE_RANGES: usize = 512;

/// A rejected operation on [`ChunkedSource`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ChunkedSourceError {
    /// A byte, UTF-16, or line range falls outside the logical source.
    RangeOutOfBounds,
    /// A byte endpoint falls inside a UTF-8 code point.
    NotCharBoundary,
    /// The source or resulting edit exceeds the configured 10 MiB bound.
    ExceedsLimit,
    /// A window or query exceeds the 4 KiB per-request bound.
    QueryTooLarge,
    /// Exact search does not accept an empty query.
    EmptyQuery,
    /// A viewport request exceeds the visible-line descriptor budget.
    TooManyVisibleLines,
    /// The streamed input is not valid UTF-8.
    InvalidUtf8,
    /// The input reader returned an I/O error.
    Io(ErrorKind),
}

#[derive(Clone, Eq, PartialEq)]
struct Piece {
    storage: Arc<str>,
    range: Range<usize>,
    utf16_len: usize,
    line_breaks: usize,
    starts_with_lf: bool,
    ends_with_cr: bool,
}

impl Piece {
    fn from_storage(storage: Arc<str>, range: Range<usize>) -> Self {
        let text = &storage[range.clone()];
        let mut line_breaks = 0;
        let mut previous_was_cr = false;
        for byte in text.bytes() {
            if byte == b'\r' {
                line_breaks += 1;
                previous_was_cr = true;
            } else if byte == b'\n' {
                if !previous_was_cr {
                    line_breaks += 1;
                }
                previous_was_cr = false;
            } else {
                previous_was_cr = false;
            }
        }
        let utf16_len = text.encode_utf16().count();
        let starts_with_lf = text.as_bytes().first() == Some(&b'\n');
        let ends_with_cr = text.as_bytes().last() == Some(&b'\r');
        Self {
            storage,
            range,
            utf16_len,
            line_breaks,
            starts_with_lf,
            ends_with_cr,
        }
    }

    fn text(&self) -> &str {
        &self.storage[self.range.clone()]
    }

    fn len_bytes(&self) -> usize {
        self.range.len()
    }
}

/// A bounded, piece-table-like UTF-8 source store.
///
/// Source is held in immutable leaves of at most 4 KiB. Editing clones piece
/// descriptors and stores only replacement bytes; it never concatenates the
/// logical document. A sparse per-piece line index and UTF-16/byte prefix
/// indexes are rebuilt in O(number of pieces). If fragmentation exceeds
/// [`MAX_CHUNKED_SOURCE_PIECES`], compaction streams the source into fresh
/// bounded leaves using only a leaf-sized scratch buffer. Use
/// [`Self::copy_window`] for rendering or native text queries, and keep those
/// returned windows at or below 4 KiB. This is an engineering prototype, not
/// yet integrated with the shell or undo history.
#[derive(Clone, Eq, PartialEq)]
pub struct ChunkedSource {
    pieces: Vec<Piece>,
    byte_starts: Vec<usize>,
    utf16_starts: Vec<usize>,
    byte_len: usize,
    utf16_len: usize,
    /// Sparse cumulative line-break counts, one entry per source piece.
    line_break_starts: Vec<usize>,
    line_count: usize,
    /// Bumped on every accepted edit, so "did this change" is a counter
    /// comparison rather than re-reading the document.
    revision: u64,
}

impl std::fmt::Debug for ChunkedSource {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ChunkedSource")
            .field("byte_len", &self.byte_len)
            .field("utf16_len", &self.utf16_len)
            .field("piece_count", &self.pieces.len())
            .field("line_count", &self.line_count)
            .finish()
    }
}

impl ChunkedSource {
    /// Copy UTF-8 source into immutable leaves, rejecting input above 10 MiB.
    pub fn from_text(source: &str) -> Result<Self, ChunkedSourceError> {
        if source.len() > MAX_CHUNKED_SOURCE_BYTES {
            return Err(ChunkedSourceError::ExceedsLimit);
        }
        let pieces = split_text_into_pieces(source);
        Ok(Self::from_pieces(pieces))
    }

    /// Stream at most 10 MiB plus one sentinel byte into bounded UTF-8 leaves.
    ///
    /// The reader's own allocation behavior is outside this type's bound. The
    /// implementation retains no full-document `String` and uses the existing
    /// bounded UTF-8 visitor as its only ingestion buffer.
    pub fn from_reader<R: Read>(reader: R) -> Result<Self, ChunkedSourceError> {
        let limit = (MAX_CHUNKED_SOURCE_BYTES as u64).saturating_add(1);
        let mut reader = reader.take(limit);
        let mut pieces = Vec::new();
        let result = visit_utf8_windows(&mut reader, CHUNKED_SOURCE_LEAF_BYTES, |window| {
            let storage: Arc<str> = Arc::from(window);
            pieces.push(Piece::from_storage(storage, 0..window.len()));
            ControlFlow::<()>::Continue(())
        })
        .map_err(|error| match error.kind() {
            ErrorKind::InvalidData => ChunkedSourceError::InvalidUtf8,
            kind => ChunkedSourceError::Io(kind),
        })?;

        let bytes_read = match result {
            ControlFlow::Continue(stats) => stats.bytes,
            ControlFlow::Break(()) => unreachable!("the ingestion visitor never stops early"),
        };
        if bytes_read > MAX_CHUNKED_SOURCE_BYTES {
            return Err(ChunkedSourceError::ExceedsLimit);
        }
        Ok(Self::from_pieces(pieces))
    }

    fn from_pieces(pieces: Vec<Piece>) -> Self {
        let mut source = Self {
            pieces,
            byte_starts: Vec::new(),
            utf16_starts: Vec::new(),
            byte_len: 0,
            utf16_len: 0,
            line_break_starts: Vec::new(),
            line_count: 1,
            revision: 0,
        };
        source.rebuild_indexes();
        source
    }

    /// Logical source length in UTF-8 bytes.
    pub fn len_bytes(&self) -> usize {
        self.byte_len
    }

    /// Logical source length in UTF-16 code units.
    pub fn len_utf16(&self) -> usize {
        self.utf16_len
    }

    /// Whether the logical source contains no text.
    pub fn is_empty(&self) -> bool {
        self.byte_len == 0
    }

    /// Number of live piece descriptors. Splits may create multiple pieces per leaf.
    /// A counter that changes on every accepted edit.
    ///
    /// Lets callers ask "has this changed" without re-reading any text.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn piece_count(&self) -> usize {
        self.pieces.len()
    }

    /// Largest immutable backing leaf retained by this source.
    pub fn max_backing_leaf_bytes(&self) -> usize {
        self.pieces
            .iter()
            .map(|piece| piece.storage.len())
            .max()
            .unwrap_or(0)
    }

    /// Unique backing-leaf bytes retained, including any slack in split leaves.
    pub fn retained_backing_bytes(&self) -> usize {
        let mut seen = HashSet::new();
        self.pieces
            .iter()
            .filter_map(|piece| {
                let pointer = Arc::as_ptr(&piece.storage) as *const () as usize;
                seen.insert(pointer).then_some(piece.storage.len())
            })
            .sum()
    }

    /// Number of sparse per-piece line-index entries, not the total lines.
    pub fn line_index_entry_count(&self) -> usize {
        self.line_break_starts.len()
    }

    /// Number of logical lines, with an empty final line after a trailing newline.
    pub fn line_count(&self) -> usize {
        self.line_count
    }

    /// Map a UTF-8 byte boundary to its global UTF-16 code-unit offset.
    pub fn byte_offset_to_utf16(&self, byte_offset: usize) -> Result<usize, ChunkedSourceError> {
        let (piece_index, local_byte) = self.locate_byte(byte_offset)?;
        if piece_index == self.pieces.len() {
            return Ok(self.utf16_len);
        }
        let piece = &self.pieces[piece_index];
        if !piece.text().is_char_boundary(local_byte) {
            return Err(ChunkedSourceError::NotCharBoundary);
        }
        Ok(self.utf16_starts[piece_index] + piece.text()[..local_byte].encode_utf16().count())
    }

    /// Map a UTF-16 range to UTF-8 bytes, expanding surrogate-interior endpoints.
    pub fn utf16_range_to_bytes(
        &self,
        range: Range<usize>,
    ) -> Result<Range<usize>, ChunkedSourceError> {
        if range.start > range.end || range.end > self.utf16_len {
            return Err(ChunkedSourceError::RangeOutOfBounds);
        }
        let start = self.utf16_offset_to_byte(range.start, false)?;
        let end = self.utf16_offset_to_byte(range.end, true)?;
        Ok(start..end)
    }

    /// Copy a byte window no larger than 4 KiB from the logical source.
    ///
    /// The start must be a UTF-8 boundary. If the requested end lands inside a
    /// code point, the window ends just before that code point.
    pub fn copy_window(
        &self,
        start_byte: usize,
        max_bytes: usize,
    ) -> Result<String, ChunkedSourceError> {
        if max_bytes > CHUNKED_SOURCE_QUERY_BYTES {
            return Err(ChunkedSourceError::QueryTooLarge);
        }
        self.validate_byte_boundary(start_byte)?;
        let mut end = start_byte.saturating_add(max_bytes).min(self.byte_len);
        while end > start_byte && !self.is_byte_boundary(end) {
            end -= 1;
        }
        self.copy_range(start_byte..end)
    }

    /// Copy at most 4 KiB from a global UTF-16 range and report the returned range.
    pub fn copy_utf16_window(
        &self,
        range: Range<usize>,
        max_bytes: usize,
    ) -> Result<(Range<usize>, String), ChunkedSourceError> {
        if max_bytes > CHUNKED_SOURCE_QUERY_BYTES {
            return Err(ChunkedSourceError::QueryTooLarge);
        }
        let requested = self.utf16_range_to_bytes(range)?;
        let mut end = requested.start.saturating_add(max_bytes).min(requested.end);
        while end > requested.start && !self.is_byte_boundary(end) {
            end -= 1;
        }
        let bytes = requested.start..end;
        let actual_utf16 = self.byte_range_to_utf16(bytes.clone())?;
        Ok((actual_utf16, self.copy_range(bytes)?))
    }

    /// Replace a UTF-8-aligned byte range without flattening the logical source.
    pub fn replace_range(
        &mut self,
        range: Range<usize>,
        replacement: &str,
    ) -> Result<(), ChunkedSourceError> {
        if range.start > range.end || range.end > self.byte_len {
            return Err(ChunkedSourceError::RangeOutOfBounds);
        }
        self.validate_byte_boundary(range.start)?;
        self.validate_byte_boundary(range.end)?;
        let final_len = self
            .byte_len
            .checked_sub(range.len())
            .and_then(|len| len.checked_add(replacement.len()))
            .ok_or(ChunkedSourceError::ExceedsLimit)?;
        if final_len > MAX_CHUNKED_SOURCE_BYTES {
            return Err(ChunkedSourceError::ExceedsLimit);
        }

        let mut next = Vec::with_capacity(
            self.pieces
                .len()
                .saturating_add(replacement.len().div_ceil(CHUNKED_SOURCE_LEAF_BYTES))
                .saturating_add(2),
        );
        next.extend(self.pieces_for_range(0..range.start));
        next.extend(split_text_into_pieces(replacement));
        next.extend(self.pieces_for_range(range.end..self.byte_len));
        let mut next = coalesce_adjacent_pieces(next);
        if next.len() > MAX_CHUNKED_SOURCE_PIECES {
            next = compact_pieces(next);
        }
        self.pieces = next;
        self.rebuild_indexes();
        self.revision = self.revision.wrapping_add(1);
        Ok(())
    }

    /// Find the next exact UTF-8 query at or after a byte boundary.
    ///
    /// Search carries KMP state across leaves and allocates only a prefix table
    /// bounded by the 4 KiB query limit. This method does not wrap or mutate text.
    pub fn find_next_exact(
        &self,
        query: &str,
        from_byte: usize,
    ) -> Result<Option<Range<usize>>, ChunkedSourceError> {
        if query.is_empty() {
            return Err(ChunkedSourceError::EmptyQuery);
        }
        if query.len() > CHUNKED_SOURCE_QUERY_BYTES {
            return Err(ChunkedSourceError::QueryTooLarge);
        }
        let (first_piece, first_local_byte) = self.locate_byte(from_byte)?;
        if first_piece == self.pieces.len() {
            return Ok(None);
        }

        let pattern = query.as_bytes();
        let prefix = kmp_prefix_table(pattern);
        let mut matched = 0;
        for piece_index in first_piece..self.pieces.len() {
            let piece = &self.pieces[piece_index];
            let local_start = if piece_index == first_piece {
                first_local_byte
            } else {
                0
            };
            if !piece.text().is_char_boundary(local_start) {
                return Err(ChunkedSourceError::NotCharBoundary);
            }
            let global_start = self.byte_starts[piece_index] + local_start;
            for (relative_byte, byte) in piece.text()[local_start..].bytes().enumerate() {
                while matched > 0 && pattern[matched] != byte {
                    matched = prefix[matched - 1];
                }
                if pattern[matched] == byte {
                    matched += 1;
                }
                if matched == pattern.len() {
                    let end = global_start + relative_byte + 1;
                    return Ok(Some((end - pattern.len())..end));
                }
            }
        }
        Ok(None)
    }

    /// Exact backwards search: the last match ending at or before `from_byte`.
    ///
    /// `from_byte` is an exclusive upper bound, so the first call is
    /// `find_previous_exact(query, source.len_bytes())`. "Ending at or before"
    /// is the same convention [`Self::find_next_exact`] uses for its lower
    /// bound, and it is what makes repeated calls walk backwards without
    /// revisiting the match they just found.
    ///
    /// Matches are not allowed to straddle into bytes after `from_byte`, so a
    /// query that starts earlier but ends later is not reported. That is the
    /// least surprising reading for a bounded backwards search and matches
    /// `str::rfind` over the prefix `[..from_byte]`.
    ///
    /// Like the forward search this scans from the start of the first relevant
    /// piece and keeps the last match, so it is O(document) in the worst case
    /// rather than O(prefix). Making it genuinely backward-scanning is a
    /// separate change; this exists so that the semantics are pinned and
    /// differentially tested first.
    pub fn find_previous_exact(
        &self,
        query: &str,
        from_byte: usize,
    ) -> Result<Option<Range<usize>>, ChunkedSourceError> {
        if query.is_empty() {
            return Err(ChunkedSourceError::EmptyQuery);
        }
        if query.len() > CHUNKED_SOURCE_QUERY_BYTES {
            return Err(ChunkedSourceError::QueryTooLarge);
        }
        if from_byte > self.byte_len {
            return Err(ChunkedSourceError::RangeOutOfBounds);
        }
        if !self.is_char_boundary(from_byte) {
            return Err(ChunkedSourceError::NotCharBoundary);
        }

        let pattern = query.as_bytes();
        let prefix = kmp_prefix_table(pattern);
        let mut matched = 0;
        let mut last: Option<Range<usize>> = None;
        let mut consumed = 0usize;
        'outer: for (piece_index, piece) in self.pieces.iter().enumerate() {
            let piece_start = self.byte_starts[piece_index];
            for (relative_byte, byte) in piece.text().bytes().enumerate() {
                let global = piece_start + relative_byte;
                // Stop before the first byte that would be outside the bound.
                if global >= from_byte {
                    break 'outer;
                }
                while matched > 0 && pattern[matched] != byte {
                    matched = prefix[matched - 1];
                }
                if pattern[matched] == byte {
                    matched += 1;
                }
                consumed = global + 1;
                if matched == pattern.len() {
                    last = Some((consumed - pattern.len())..consumed);
                    // Continue: a later match may still end before the bound,
                    // and KMP's fallback keeps overlapping matches reachable.
                    matched = prefix[matched - 1];
                }
            }
        }
        Ok(last)
    }

    /// Whether `offset` is a valid UTF-8 boundary in the source, including the
    /// end of the document.
    pub fn is_char_boundary(&self, offset: usize) -> bool {
        match self.locate_byte(offset) {
            Ok((piece_index, local)) if piece_index < self.pieces.len() => {
                self.pieces[piece_index].text().is_char_boundary(local)
            }
            Ok(_) => true,
            Err(_) => false,
        }
    }

    /// Return the byte range of a logical line without its CR/LF terminator.
    pub fn line_range(&self, line_index: usize) -> Result<Range<usize>, ChunkedSourceError> {
        if line_index >= self.line_count {
            return Err(ChunkedSourceError::RangeOutOfBounds);
        }
        let start = if line_index == 0 {
            0
        } else {
            let break_start = self
                .find_line_break(line_index - 1)
                .ok_or(ChunkedSourceError::RangeOutOfBounds)?;
            self.line_break_end(break_start)
        };
        let end = self.find_line_break(line_index).unwrap_or(self.byte_len);
        Ok(start..end)
    }

    /// Describe only visible lines plus fixed overscan, never more than 512 lines.
    pub fn visible_line_ranges(
        &self,
        first_visible_line: usize,
        visible_lines: usize,
        overscan_lines: usize,
    ) -> Result<Vec<Range<usize>>, ChunkedSourceError> {
        if first_visible_line > self.line_count {
            return Err(ChunkedSourceError::RangeOutOfBounds);
        }
        if visible_lines == 0 || first_visible_line == self.line_count {
            return Ok(Vec::new());
        }
        let start = first_visible_line.saturating_sub(overscan_lines);
        let end = first_visible_line
            .saturating_add(visible_lines)
            .saturating_add(overscan_lines)
            .min(self.line_count);
        if end.saturating_sub(start) > MAX_VISIBLE_LINE_RANGES {
            return Err(ChunkedSourceError::TooManyVisibleLines);
        }
        (start..end).map(|line| self.line_range(line)).collect()
    }

    fn utf16_offset_to_byte(
        &self,
        offset: usize,
        round_up: bool,
    ) -> Result<usize, ChunkedSourceError> {
        if offset > self.utf16_len {
            return Err(ChunkedSourceError::RangeOutOfBounds);
        }
        if offset == self.utf16_len {
            return Ok(self.byte_len);
        }

        let piece_index = self
            .utf16_starts
            .partition_point(|start| *start <= offset)
            .saturating_sub(1);
        let piece = &self.pieces[piece_index];
        let local_offset = offset - self.utf16_starts[piece_index];
        let mut units = 0;
        for (byte, character) in piece.text().char_indices() {
            if local_offset == units {
                return Ok(self.byte_starts[piece_index] + byte);
            }
            let next_units = units + character.len_utf16();
            if local_offset < next_units {
                return Ok(self.byte_starts[piece_index]
                    + if round_up {
                        byte + character.len_utf8()
                    } else {
                        byte
                    });
            }
            units = next_units;
        }
        if local_offset == units {
            Ok(self.byte_starts[piece_index] + piece.len_bytes())
        } else {
            Err(ChunkedSourceError::RangeOutOfBounds)
        }
    }

    fn byte_range_to_utf16(&self, range: Range<usize>) -> Result<Range<usize>, ChunkedSourceError> {
        if range.start > range.end || range.end > self.byte_len {
            return Err(ChunkedSourceError::RangeOutOfBounds);
        }
        self.validate_byte_boundary(range.start)?;
        self.validate_byte_boundary(range.end)?;
        Ok(self.byte_offset_to_utf16(range.start)?..self.byte_offset_to_utf16(range.end)?)
    }

    fn locate_byte(&self, offset: usize) -> Result<(usize, usize), ChunkedSourceError> {
        if offset > self.byte_len {
            return Err(ChunkedSourceError::RangeOutOfBounds);
        }
        if offset == self.byte_len {
            return Ok((self.pieces.len(), 0));
        }
        let piece_index = self
            .byte_starts
            .partition_point(|start| *start <= offset)
            .saturating_sub(1);
        Ok((piece_index, offset - self.byte_starts[piece_index]))
    }

    fn validate_byte_boundary(&self, offset: usize) -> Result<(), ChunkedSourceError> {
        let (piece_index, local_byte) = self.locate_byte(offset)?;
        if piece_index == self.pieces.len()
            || self.pieces[piece_index].text().is_char_boundary(local_byte)
        {
            Ok(())
        } else {
            Err(ChunkedSourceError::NotCharBoundary)
        }
    }

    fn is_byte_boundary(&self, offset: usize) -> bool {
        self.validate_byte_boundary(offset).is_ok()
    }

    fn copy_range(&self, range: Range<usize>) -> Result<String, ChunkedSourceError> {
        if range.start > range.end || range.end > self.byte_len {
            return Err(ChunkedSourceError::RangeOutOfBounds);
        }
        self.validate_byte_boundary(range.start)?;
        self.validate_byte_boundary(range.end)?;
        let mut copied = String::with_capacity(range.len());
        let (mut piece_index, _) = self.locate_byte(range.start)?;
        let mut position = range.start;
        while position < range.end && piece_index < self.pieces.len() {
            let piece = &self.pieces[piece_index];
            let piece_start = self.byte_starts[piece_index];
            let local_start = position - piece_start;
            let local_end = (range.end - piece_start).min(piece.len_bytes());
            copied.push_str(&piece.text()[local_start..local_end]);
            position = piece_start + local_end;
            piece_index += 1;
        }
        Ok(copied)
    }

    fn pieces_for_range(&self, range: Range<usize>) -> Vec<Piece> {
        let mut result = Vec::new();
        for (piece_index, piece) in self.pieces.iter().enumerate() {
            let piece_start = self.byte_starts[piece_index];
            let piece_end = piece_start + piece.len_bytes();
            let overlap_start = range.start.max(piece_start);
            let overlap_end = range.end.min(piece_end);
            if overlap_start < overlap_end {
                let local_start = piece.range.start + (overlap_start - piece_start);
                let local_end = piece.range.start + (overlap_end - piece_start);
                if local_start == piece.range.start && local_end == piece.range.end {
                    result.push(piece.clone());
                } else {
                    result.push(Piece::from_storage(
                        piece.storage.clone(),
                        local_start..local_end,
                    ));
                }
            }
            if piece_start >= range.end {
                break;
            }
        }
        result
    }

    fn find_line_break(&self, break_index: usize) -> Option<usize> {
        if break_index >= self.line_count.saturating_sub(1) {
            return None;
        }
        let piece_index = self
            .line_break_starts
            .partition_point(|start| *start <= break_index)
            .saturating_sub(1);
        let piece = &self.pieces[piece_index];
        let mut local_break_index = break_index - self.line_break_starts[piece_index];
        if piece_index > 0 && self.pieces[piece_index - 1].ends_with_cr && piece.starts_with_lf {
            local_break_index += 1;
        }

        let base_byte = self.byte_starts[piece_index];
        let mut found = 0;
        let mut previous_was_cr = false;
        for (local_byte, byte) in piece.text().bytes().enumerate() {
            let is_break = if byte == b'\r' {
                previous_was_cr = true;
                true
            } else if byte == b'\n' {
                let is_break = !previous_was_cr;
                previous_was_cr = false;
                is_break
            } else {
                previous_was_cr = false;
                false
            };
            if is_break {
                if found == local_break_index {
                    return Some(base_byte + local_byte);
                }
                found += 1;
            }
        }
        None
    }

    fn line_break_end(&self, break_start: usize) -> usize {
        if self.byte_at(break_start) == Some(b'\r') && self.byte_at(break_start + 1) == Some(b'\n')
        {
            break_start + 2
        } else {
            break_start + 1
        }
    }

    fn byte_at(&self, offset: usize) -> Option<u8> {
        let (piece_index, local_byte) = self.locate_byte(offset).ok()?;
        (piece_index < self.pieces.len())
            .then(|| self.pieces[piece_index].text().as_bytes()[local_byte])
    }

    fn rebuild_indexes(&mut self) {
        self.byte_starts.clear();
        self.utf16_starts.clear();
        self.line_break_starts.clear();
        self.byte_len = 0;
        self.utf16_len = 0;
        let mut line_break_count = 0;
        let mut previous_ends_cr = false;

        for piece in &self.pieces {
            self.byte_starts.push(self.byte_len);
            self.utf16_starts.push(self.utf16_len);
            self.line_break_starts.push(line_break_count);
            self.byte_len += piece.len_bytes();
            self.utf16_len += piece.utf16_len;
            let boundary_crlf = if previous_ends_cr && piece.starts_with_lf {
                1
            } else {
                0
            };
            line_break_count += piece.line_breaks - boundary_crlf;
            previous_ends_cr = piece.ends_with_cr;
        }
        self.line_count = line_break_count + 1;
    }
}

fn split_text_into_pieces(text: &str) -> Vec<Piece> {
    let mut pieces = Vec::new();
    let mut start = 0;
    while start < text.len() {
        let mut end = start
            .saturating_add(CHUNKED_SOURCE_LEAF_BYTES)
            .min(text.len());
        while end > start && !text.is_char_boundary(end) {
            end -= 1;
        }
        debug_assert!(end > start);
        let storage: Arc<str> = Arc::from(&text[start..end]);
        let len = storage.len();
        pieces.push(Piece::from_storage(storage, 0..len));
        start = end;
    }
    pieces
}

fn coalesce_adjacent_pieces(pieces: Vec<Piece>) -> Vec<Piece> {
    let mut coalesced: Vec<Piece> = Vec::with_capacity(pieces.len());
    for piece in pieces {
        if let Some(previous) = coalesced.last_mut()
            && Arc::ptr_eq(&previous.storage, &piece.storage)
            && previous.range.end == piece.range.start
        {
            let storage = previous.storage.clone();
            let range = previous.range.start..piece.range.end;
            *previous = Piece::from_storage(storage, range);
        } else if !piece.range.is_empty() {
            coalesced.push(piece);
        }
    }
    coalesced
}

fn compact_pieces(pieces: Vec<Piece>) -> Vec<Piece> {
    let total_bytes = pieces.iter().map(Piece::len_bytes).sum::<usize>();
    let mut compacted = Vec::with_capacity(total_bytes.div_ceil(CHUNKED_SOURCE_LEAF_BYTES));
    let mut buffer = String::with_capacity(CHUNKED_SOURCE_LEAF_BYTES);

    for piece in pieces {
        for character in piece.text().chars() {
            if buffer.len() + character.len_utf8() > CHUNKED_SOURCE_LEAF_BYTES {
                push_compacted_leaf(&mut compacted, &mut buffer);
            }
            buffer.push(character);
        }
    }
    push_compacted_leaf(&mut compacted, &mut buffer);
    compacted
}

fn push_compacted_leaf(pieces: &mut Vec<Piece>, buffer: &mut String) {
    if buffer.is_empty() {
        return;
    }
    let storage: Arc<str> = Arc::from(std::mem::take(buffer));
    let len = storage.len();
    pieces.push(Piece::from_storage(storage, 0..len));
    *buffer = String::with_capacity(CHUNKED_SOURCE_LEAF_BYTES);
}

fn kmp_prefix_table(pattern: &[u8]) -> Vec<usize> {
    let mut prefix = vec![0; pattern.len()];
    let mut matched = 0;
    for index in 1..pattern.len() {
        while matched > 0 && pattern[matched] != pattern[index] {
            matched = prefix[matched - 1];
        }
        if pattern[matched] == pattern[index] {
            matched += 1;
        }
        prefix[index] = matched;
    }
    prefix
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn from_reader_chunks_large_utf8_without_a_flat_source_accessor() {
        let source = format!("{}🙂tail", "a".repeat(MAX_CHUNKED_SOURCE_BYTES - 8));
        assert_eq!(source.len(), MAX_CHUNKED_SOURCE_BYTES);
        let streamed = ChunkedSource::from_reader(Cursor::new(source.as_bytes())).unwrap();
        assert_eq!(streamed.len_bytes(), MAX_CHUNKED_SOURCE_BYTES);
        assert!(streamed.piece_count() > 1);
        assert!(streamed.max_backing_leaf_bytes() <= CHUNKED_SOURCE_LEAF_BYTES);
        assert_eq!(streamed.retained_backing_bytes(), MAX_CHUNKED_SOURCE_BYTES);
        assert_eq!(
            streamed
                .copy_window(MAX_CHUNKED_SOURCE_BYTES - 4, 4)
                .unwrap(),
            "tail"
        );
    }

    #[test]
    fn reader_rejects_oversized_and_invalid_utf8_sources() {
        let oversized = vec![b'a'; MAX_CHUNKED_SOURCE_BYTES + 1];
        assert_eq!(
            ChunkedSource::from_reader(Cursor::new(oversized)).unwrap_err(),
            ChunkedSourceError::ExceedsLimit
        );
        assert_eq!(
            ChunkedSource::from_reader(Cursor::new([b'a', 0xff, b'b'])).unwrap_err(),
            ChunkedSourceError::InvalidUtf8
        );
    }

    #[test]
    fn copy_windows_and_utf16_mapping_stay_bounded_across_unicode_leaf_edges() {
        let source = format!("{}🙂e\u{301}Z", "x".repeat(CHUNKED_SOURCE_LEAF_BYTES - 1));
        let chunked = ChunkedSource::from_text(&source).unwrap();
        let emoji = (CHUNKED_SOURCE_LEAF_BYTES - 1)..(CHUNKED_SOURCE_LEAF_BYTES + 3);
        let window = chunked
            .copy_window(emoji.start, CHUNKED_SOURCE_QUERY_BYTES)
            .unwrap();
        assert!(window.len() <= CHUNKED_SOURCE_QUERY_BYTES);
        assert!(window.starts_with('🙂'));
        assert_eq!(chunked.utf16_range_to_bytes(4095..4097).unwrap(), emoji);
        assert_eq!(chunked.byte_offset_to_utf16(emoji.end).unwrap(), 4097);
        let (actual, copied) = chunked
            .copy_utf16_window(4095..4097, CHUNKED_SOURCE_QUERY_BYTES)
            .unwrap();
        assert_eq!(actual, 4095..4097);
        assert_eq!(copied, "🙂");
        assert!(chunked.max_backing_leaf_bytes() <= CHUNKED_SOURCE_LEAF_BYTES);
    }

    #[test]
    fn edits_retain_only_small_leaves_and_preserve_untouched_source() {
        let source = "x".repeat(1024 * 1024);
        let mut chunked = ChunkedSource::from_text(&source).unwrap();
        let position = source.len() / 2;
        chunked.replace_range(position..position + 1, "🙂").unwrap();
        assert_eq!(chunked.len_bytes(), source.len() + 3);
        assert!(chunked.max_backing_leaf_bytes() <= CHUNKED_SOURCE_LEAF_BYTES);
        assert!(chunked.retained_backing_bytes() <= source.len() + CHUNKED_SOURCE_LEAF_BYTES);
        assert_eq!(chunked.copy_window(0, 8).unwrap(), "xxxxxxxx");
        assert_eq!(chunked.copy_window(position - 1, 5).unwrap(), "x🙂");
        assert_eq!(chunked.copy_window(position + 4, 4).unwrap(), "xxxx");
    }

    #[test]
    fn fragmented_sources_rechunk_when_the_piece_budget_is_reached() {
        let pieces = (0..MAX_CHUNKED_SOURCE_PIECES)
            .map(|_| {
                let storage: Arc<str> = Arc::from("x");
                Piece::from_storage(storage, 0..1)
            })
            .collect();
        let mut chunked = ChunkedSource::from_pieces(pieces);
        assert_eq!(chunked.piece_count(), MAX_CHUNKED_SOURCE_PIECES);

        chunked.replace_range(0..0, "z").unwrap();
        assert!(chunked.piece_count() < 4);
        assert_eq!(chunked.max_backing_leaf_bytes(), CHUNKED_SOURCE_LEAF_BYTES);
        assert_eq!(chunked.retained_backing_bytes(), chunked.len_bytes());
        assert_eq!(chunked.copy_window(0, 8).unwrap(), "zxxxxxxx");
    }

    #[test]
    fn exact_search_carries_across_leaves_without_copying_the_document() {
        let source = format!("{}needlexxx", "x".repeat(CHUNKED_SOURCE_LEAF_BYTES - 2));
        let chunked = ChunkedSource::from_text(&source).unwrap();
        let hit = CHUNKED_SOURCE_LEAF_BYTES - 2;
        assert_eq!(
            chunked.find_next_exact("needle", 0).unwrap(),
            Some(hit..hit + 6)
        );
        assert_eq!(chunked.find_next_exact("missing", 0).unwrap(), None);
        assert_eq!(chunked.retained_backing_bytes(), source.len());
        assert!(chunked.piece_count() > 1);
    }

    #[test]
    fn edits_joining_crlf_across_pieces_keep_line_index_consistent() {
        let source = format!("{}\rX\nend", "x".repeat(CHUNKED_SOURCE_LEAF_BYTES - 1));
        let mut chunked = ChunkedSource::from_text(&source).unwrap();
        assert_eq!(chunked.line_count(), 3);
        chunked
            .replace_range(CHUNKED_SOURCE_LEAF_BYTES..CHUNKED_SOURCE_LEAF_BYTES + 1, "")
            .unwrap();
        assert_eq!(chunked.line_count(), 2);
        assert_eq!(
            chunked.line_range(0).unwrap(),
            0..CHUNKED_SOURCE_LEAF_BYTES - 1
        );
        assert_eq!(
            chunked.line_range(1).unwrap(),
            (CHUNKED_SOURCE_LEAF_BYTES + 1)..(CHUNKED_SOURCE_LEAF_BYTES + 4)
        );
    }

    #[test]
    fn exact_search_preserves_utf8_boundaries_across_leaf_splits() {
        let source = format!("{}🙂tail", "x".repeat(CHUNKED_SOURCE_LEAF_BYTES - 1));
        let chunked = ChunkedSource::from_text(&source).unwrap();
        let emoji_start = CHUNKED_SOURCE_LEAF_BYTES - 1;
        assert_eq!(
            chunked.find_next_exact("🙂", 0).unwrap(),
            Some(emoji_start..emoji_start + 4)
        );
        assert_eq!(
            chunked.find_next_exact("🙂", emoji_start + 1),
            Err(ChunkedSourceError::NotCharBoundary)
        );
        assert_eq!(
            chunked.find_next_exact("🙂", source.len() + 1),
            Err(ChunkedSourceError::RangeOutOfBounds)
        );
    }

    #[test]
    fn sparse_line_virtualization_handles_crlf_boundaries_and_newline_dense_source() {
        let source = format!("{}\r\nend", "x".repeat(CHUNKED_SOURCE_LEAF_BYTES - 1));
        let chunked = ChunkedSource::from_text(&source).unwrap();
        assert_eq!(chunked.line_count(), 2);
        assert_eq!(
            chunked.line_range(0).unwrap(),
            0..CHUNKED_SOURCE_LEAF_BYTES - 1
        );
        assert_eq!(
            chunked.line_range(1).unwrap(),
            (CHUNKED_SOURCE_LEAF_BYTES + 1)..(CHUNKED_SOURCE_LEAF_BYTES + 4)
        );
        let newline_dense = ChunkedSource::from_text(&"\n".repeat(1024 * 1024)).unwrap();
        assert_eq!(newline_dense.line_count(), 1024 * 1024 + 1);
        assert!(newline_dense.line_index_entry_count() < 10_000);
        assert!(newline_dense.line_index_entry_count() * 100 < newline_dense.line_count());
        let visible = newline_dense.visible_line_ranges(500_000, 20, 4).unwrap();
        assert_eq!(visible.len(), 28);
        assert!(visible.iter().all(Range::is_empty));
        assert_eq!(newline_dense.copy_window(0, 8).unwrap(), "\n".repeat(8));
    }

    #[test]
    fn empty_trailing_newline_and_long_line_cases_keep_line_ranges_exact() {
        for text in ["", "\n", "\r", "\r\n", "a\n", "a\r\n", "a\rb"] {
            let source = ChunkedSource::from_text(text).unwrap();
            assert_source_matches_reference(&source, text);
        }

        let long_line = format!("{}🙂\r\n", "x".repeat(CHUNKED_SOURCE_LEAF_BYTES * 3 + 7));
        let source = ChunkedSource::from_text(&long_line).unwrap();
        let line_end = long_line.len() - 2;
        assert_eq!(source.line_count(), 2);
        assert_eq!(source.line_range(0).unwrap(), 0..line_end);
        assert_eq!(
            source.line_range(1).unwrap(),
            long_line.len()..long_line.len()
        );
        let middle = CHUNKED_SOURCE_LEAF_BYTES * 2;
        let window = source.copy_window(middle, 16).unwrap();
        assert_eq!(window, long_line[middle..middle + 16]);
        assert!(window.len() <= CHUNKED_SOURCE_QUERY_BYTES);
        assert_eq!(source.copy_window(long_line.len() - 6, 4).unwrap(), "🙂");
    }

    #[test]
    fn compaction_preserves_utf8_and_crlf_across_new_leaf_boundaries() {
        let carriage_return: Arc<str> = Arc::from("\r");
        let line_feed_and_emoji: Arc<str> = Arc::from("\n🙂");
        let mut pieces = Vec::with_capacity(MAX_CHUNKED_SOURCE_PIECES);
        for _ in 0..MAX_CHUNKED_SOURCE_PIECES / 2 {
            pieces.push(Piece::from_storage(carriage_return.clone(), 0..1));
            pieces.push(Piece::from_storage(
                line_feed_and_emoji.clone(),
                0..line_feed_and_emoji.len(),
            ));
        }
        let mut source = ChunkedSource::from_pieces(pieces);
        assert_eq!(source.piece_count(), MAX_CHUNKED_SOURCE_PIECES);
        assert_eq!(source.line_count(), MAX_CHUNKED_SOURCE_PIECES / 2 + 1);

        source.replace_range(0..0, "e\u{301}").unwrap();

        assert!(source.piece_count() < MAX_CHUNKED_SOURCE_PIECES);
        assert!(source.max_backing_leaf_bytes() <= CHUNKED_SOURCE_LEAF_BYTES);
        assert_eq!(source.retained_backing_bytes(), source.len_bytes());
        assert_eq!(source.line_count(), MAX_CHUNKED_SOURCE_PIECES / 2 + 1);
        assert_eq!(source.copy_window(0, 9).unwrap(), "e\u{301}\r\n🙂");
        assert_eq!(source.line_range(0).unwrap(), 0..3);
        assert_eq!(source.line_range(1).unwrap(), 5..9);
        assert_eq!(
            source.line_range(source.line_count() - 1).unwrap(),
            (source.len_bytes() - 4)..source.len_bytes()
        );
    }

    #[test]
    fn exhaustive_short_utf8_inputs_match_flat_mapping_search_and_line_oracles() {
        let tokens = ["a", "\r", "\n", "🙂", "e\u{301}"];
        let mut inputs = Vec::new();
        let mut prefix = String::new();
        append_short_strings(&mut prefix, 3, &tokens, &mut inputs);
        assert_eq!(inputs.len(), 156);

        for text in inputs {
            let source = ChunkedSource::from_text(&text).unwrap();
            assert_source_matches_reference(&source, &text);
        }
    }

    #[test]
    fn exhaustive_short_edits_match_flat_text_and_line_oracles() {
        let tokens = ["a", "\r", "\n", "🙂", "e\u{301}"];
        let replacements = ["", "z", "🙂", "\r\n"];
        let mut inputs = Vec::new();
        let mut prefix = String::new();
        append_short_strings(&mut prefix, 2, &tokens, &mut inputs);

        for text in inputs {
            let source = ChunkedSource::from_text(&text).unwrap();
            let boundaries: Vec<_> = (0..=text.len())
                .filter(|byte| text.is_char_boundary(*byte))
                .collect();
            for (start_index, &start) in boundaries.iter().enumerate() {
                for &end in &boundaries[start_index..] {
                    for replacement in replacements {
                        let mut edited = source.clone();
                        edited.replace_range(start..end, replacement).unwrap();
                        let mut expected =
                            String::with_capacity(text.len() - (end - start) + replacement.len());
                        expected.push_str(&text[..start]);
                        expected.push_str(replacement);
                        expected.push_str(&text[end..]);
                        assert_source_matches_reference(&edited, &expected);
                    }
                }
            }
        }
    }

    fn append_short_strings(
        prefix: &mut String,
        remaining: usize,
        tokens: &[&str],
        output: &mut Vec<String>,
    ) {
        output.push(prefix.clone());
        if remaining == 0 {
            return;
        }
        for token in tokens {
            let previous_len = prefix.len();
            prefix.push_str(token);
            append_short_strings(prefix, remaining - 1, tokens, output);
            prefix.truncate(previous_len);
        }
    }

    fn assert_source_matches_reference(source: &ChunkedSource, text: &str) {
        assert_eq!(source.len_bytes(), text.len(), "byte length for {text:?}");
        assert_eq!(
            source.len_utf16(),
            text.encode_utf16().count(),
            "UTF-16 length for {text:?}"
        );
        assert_eq!(
            materialize_with_bounded_windows(source),
            text,
            "text for {text:?}"
        );

        for byte in 0..=text.len() {
            if text.is_char_boundary(byte) {
                assert_eq!(
                    source.byte_offset_to_utf16(byte).unwrap(),
                    text[..byte].encode_utf16().count(),
                    "byte-to-UTF-16 mapping for {text:?} at {byte}"
                );
            } else {
                assert_eq!(
                    source.byte_offset_to_utf16(byte).unwrap_err(),
                    ChunkedSourceError::NotCharBoundary,
                    "interior UTF-8 byte for {text:?} at {byte}"
                );
            }
        }

        let expected_lines = reference_line_ranges(text);
        assert_eq!(
            source.line_count(),
            expected_lines.len(),
            "line count for {text:?}"
        );
        for (line, expected) in expected_lines.iter().enumerate() {
            assert_eq!(
                source.line_range(line).unwrap(),
                expected.clone(),
                "line {line} for {text:?}"
            );
        }
        assert_eq!(
            source
                .visible_line_ranges(0, expected_lines.len(), 0)
                .unwrap(),
            expected_lines,
            "visible lines for {text:?}"
        );
        assert_eq!(
            source.line_range(expected_lines.len()).unwrap_err(),
            ChunkedSourceError::RangeOutOfBounds,
            "out-of-range line for {text:?}"
        );

        let utf16_len = text.encode_utf16().count();
        for start in 0..=utf16_len {
            for end in start..=utf16_len {
                let expected = reference_utf16_to_byte(text, start, false)
                    ..reference_utf16_to_byte(text, end, true);
                assert_eq!(
                    source.utf16_range_to_bytes(start..end).unwrap(),
                    expected,
                    "UTF-16 range for {text:?}: {start}..{end}"
                );
            }
        }

        for start in 0..=text.len() {
            if !text.is_char_boundary(start) {
                continue;
            }
            for max_bytes in [0, 1, 2, 3, 4, 8] {
                let mut end = start.saturating_add(max_bytes).min(text.len());
                while end > start && !text.is_char_boundary(end) {
                    end -= 1;
                }
                assert_eq!(
                    source.copy_window(start, max_bytes).unwrap(),
                    text[start..end],
                    "window for {text:?} at {start} with {max_bytes} bytes"
                );
            }
            for query in ["a", "\r", "\n", "\r\n", "🙂", "e\u{301}", "missing"] {
                let expected = text[start..].find(query).map(|relative_start| {
                    let match_start = start + relative_start;
                    match_start..match_start + query.len()
                });
                assert_eq!(
                    source.find_next_exact(query, start).unwrap(),
                    expected,
                    "search for {query:?} in {text:?} from {start}"
                );
            }
        }
    }

    #[test]
    fn find_previous_exact_walks_backwards_and_bounds_at_every_offset() {
        let text = "abab aaaa 🙂🙂 éé\r\nend abab";
        let chunked = ChunkedSource::from_text(text).unwrap();

        for query in [
            "ab", "a", "aaaa", "🙂", "🙂🙂", "é", "\r\n", "missing", "end",
        ] {
            for bound in 0..=text.len() {
                if !text.is_char_boundary(bound) {
                    continue;
                }
                let expected = text[..bound].rfind(query).map(|start| {
                    let end = start + query.len();
                    start..end
                });
                assert_eq!(
                    chunked.find_previous_exact(query, bound).unwrap(),
                    expected,
                    "backwards search for {query:?} with bound {bound} in {text:?}"
                );
            }
        }
    }

    #[test]
    fn find_previous_exact_reports_matches_that_straddle_a_leaf_boundary() {
        // Force the needle to cross the 4 KiB leaf boundary, which is where a
        // per-leaf scan would miss it.
        let leaf = CHUNKED_SOURCE_LEAF_BYTES;
        let pad = "x".repeat(leaf - 2);
        let text = format!("{pad}needle{pad}needle");
        let chunked = ChunkedSource::from_text(&text).unwrap();
        assert!(
            chunked.piece_count() > 1,
            "fixture must span several leaves"
        );

        let found = chunked
            .find_previous_exact("needle", text.len())
            .unwrap()
            .expect("the straddling needle is found");
        assert_eq!(found, text.len() - 6..text.len());
        let earlier = chunked
            .find_previous_exact("needle", found.start)
            .unwrap()
            .expect("the earlier needle is found");
        assert_eq!(earlier, leaf - 2..leaf + 4);
        assert!(
            chunked
                .find_previous_exact("needle", earlier.start)
                .unwrap()
                .is_none(),
            "walking back from the first needle finds nothing earlier"
        );
    }

    #[test]
    fn find_previous_exact_rejects_invalid_bounds_and_queries() {
        let chunked = ChunkedSource::from_text("body 🙂").unwrap();
        assert_eq!(
            chunked.find_previous_exact("", 0),
            Err(ChunkedSourceError::EmptyQuery)
        );
        assert_eq!(
            chunked.find_previous_exact("body", chunked.len_bytes() + 1),
            Err(ChunkedSourceError::RangeOutOfBounds)
        );
        let inside_emoji = chunked.len_bytes() - 3;
        assert!(!chunked.is_char_boundary(inside_emoji));
        assert_eq!(
            chunked.find_previous_exact("b", inside_emoji),
            Err(ChunkedSourceError::NotCharBoundary)
        );
        assert!(chunked.is_char_boundary(chunked.len_bytes()));
        let oversized = "q".repeat(CHUNKED_SOURCE_QUERY_BYTES + 1);
        assert_eq!(
            chunked.find_previous_exact(&oversized, 0),
            Err(ChunkedSourceError::QueryTooLarge)
        );
    }

    fn materialize_with_bounded_windows(source: &ChunkedSource) -> String {
        let mut output = String::new();
        let mut byte = 0;
        while byte < source.len_bytes() {
            let window = source
                .copy_window(byte, CHUNKED_SOURCE_QUERY_BYTES)
                .unwrap();
            assert!(
                !window.is_empty(),
                "non-empty source window made no progress"
            );
            byte += window.len();
            output.push_str(&window);
        }
        output
    }

    fn reference_line_ranges(text: &str) -> Vec<std::ops::Range<usize>> {
        let bytes = text.as_bytes();
        let mut ranges = Vec::new();
        let mut line_start = 0;
        let mut byte = 0;
        while byte < bytes.len() {
            if bytes[byte] == b'\r' || bytes[byte] == b'\n' {
                ranges.push(line_start..byte);
                if bytes[byte] == b'\r' && bytes.get(byte + 1) == Some(&b'\n') {
                    byte += 2;
                } else {
                    byte += 1;
                }
                line_start = byte;
            } else {
                byte += 1;
            }
        }
        ranges.push(line_start..bytes.len());
        ranges
    }

    fn reference_utf16_to_byte(text: &str, offset: usize, round_up: bool) -> usize {
        let mut units = 0;
        for (byte, character) in text.char_indices() {
            if offset == units {
                return byte;
            }
            let next_units = units + character.len_utf16();
            if offset < next_units {
                return byte + if round_up { character.len_utf8() } else { 0 };
            }
            units = next_units;
        }
        assert_eq!(offset, units, "reference offset outside UTF-16 text");
        text.len()
    }
}
