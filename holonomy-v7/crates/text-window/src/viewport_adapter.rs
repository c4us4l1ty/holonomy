//! Bounded viewport text adapter over [`ChunkedSource`].
//!
//! This is the model-layer half of the "integrate viewport text windows" step in
//! `LONG-DOCUMENT-DESIGN.md`. It selects the visible lines for a viewport and
//! materialises their text in bounded windows, never returning more than
//! [`CHUNKED_SOURCE_QUERY_BYTES`] (4 KiB) in a single payload, and records how
//! many source bytes it actually requested and materialised.
//!
//! It is deliberately *not* wired into the GPUI shell yet. It proves the
//! property the design doc requires before shell integration: a render request
//! touches only viewport-plus-overscan bytes, not the whole document, and no
//! single returned payload exceeds 4 KiB. It does not render, lay out, choose
//! fonts, or assert any latency.

use crate::chunked_source::{CHUNKED_SOURCE_QUERY_BYTES, ChunkedSource, ChunkedSourceError};
use std::ops::Range;

/// A single bounded text payload for one rendered segment.
///
/// `byte_range` is the global byte range the payload covers; `text` is the
/// copied UTF-8 slice and is always at most [`CHUNKED_SOURCE_QUERY_BYTES`] long.
/// A long logical line is split into several adjacent segments.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ViewportSegment {
    /// Global byte range in the logical source this segment covers.
    pub byte_range: Range<usize>,
    /// Copied UTF-8 text for this segment (<= 4 KiB).
    pub text: String,
    /// Global logical line index this segment belongs to.
    pub line_index: usize,
    /// True when this segment is the first segment of its logical line.
    pub starts_line: bool,
}

impl ViewportSegment {
    /// Number of materialised UTF-8 bytes in this segment.
    pub fn len_bytes(&self) -> usize {
        self.text.len()
    }

    /// Materialised UTF-16 code units in this segment.
    pub fn len_utf16(&self) -> usize {
        self.text.encode_utf16().count()
    }
}

/// One viewport request outcome plus the source fetches it was built from.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ViewportFrame {
    /// Ordered, non-overlapping segments covering the requested visible lines.
    pub segments: Vec<ViewportSegment>,
    /// Logical line ranges the request asked for (viewport + overscan).
    pub line_ranges: Vec<Range<usize>>,
    /// Total source bytes requested across all `copy_window` calls, counting
    /// overlap between adjacent segments once per call.
    pub requested_source_bytes: usize,
    /// Total UTF-8 bytes actually copied into `segments`.
    pub materialized_bytes: usize,
}

impl ViewportFrame {
    /// Largest single materialised payload in this frame.
    pub fn max_segment_bytes(&self) -> usize {
        self.segments
            .iter()
            .map(ViewportSegment::len_bytes)
            .max()
            .unwrap_or(0)
    }

    /// Whether every segment respects the 4 KiB per-payload bound.
    pub fn all_segments_bounded(&self) -> bool {
        self.segments
            .iter()
            .all(|segment| segment.len_bytes() <= CHUNKED_SOURCE_QUERY_BYTES)
    }

    /// Materialised text joined in order. Intended for tests/debug only; callers
    /// must not use this as a whole-document accessor.
    pub fn joined_text(&self) -> String {
        let mut out = String::with_capacity(self.materialized_bytes);
        for segment in &self.segments {
            out.push_str(&segment.text);
        }
        out
    }
}

/// A rejected viewport request.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ViewportError {
    /// The underlying chunked source rejected the request.
    Source(ChunkedSourceError),
    /// `visible_lines` plus twice the overscan would exceed the 512-line budget.
    TooManyVisibleLines,
}

impl From<ChunkedSourceError> for ViewportError {
    fn from(error: ChunkedSourceError) -> Self {
        ViewportError::Source(error)
    }
}

/// Read-only viewport adapter over a [`ChunkedSource`].
pub struct ViewportAdapter<'a> {
    source: &'a ChunkedSource,
}

impl<'a> ViewportAdapter<'a> {
    /// Wrap a chunked source for viewport reads.
    pub fn new(source: &'a ChunkedSource) -> Self {
        Self { source }
    }

    /// Number of logical lines the source exposes.
    pub fn line_count(&self) -> usize {
        self.source.line_count()
    }

    /// Build a bounded viewport frame for `visible_lines` starting at
    /// `first_visible_line`, with `overscan_lines` of context above and below.
    ///
    /// Each returned segment is at most 4 KiB. Lines are split across segments
    /// when longer than the query bound; the reported byte ranges stay
    /// contiguous and cover exactly the requested line ranges.
    pub fn frame(
        &self,
        first_visible_line: usize,
        visible_lines: usize,
        overscan_lines: usize,
    ) -> Result<ViewportFrame, ViewportError> {
        let line_ranges =
            match self
                .source
                .visible_line_ranges(first_visible_line, visible_lines, overscan_lines)
            {
                Ok(ranges) => ranges,
                Err(ChunkedSourceError::TooManyVisibleLines) => {
                    return Err(ViewportError::TooManyVisibleLines);
                }
                Err(error) => return Err(ViewportError::Source(error)),
            };

        let mut frame = ViewportFrame {
            line_ranges: line_ranges.clone(),
            ..ViewportFrame::default()
        };

        for (offset, line_range) in line_ranges.iter().enumerate() {
            let line_index = first_visible_line
                .saturating_sub(overscan_lines)
                .saturating_add(offset);
            self.push_line_segments(&mut frame, line_index, line_range.clone())?;
        }

        Ok(frame)
    }

    fn push_line_segments(
        &self,
        frame: &mut ViewportFrame,
        line_index: usize,
        line_range: Range<usize>,
    ) -> Result<(), ViewportError> {
        // A blank line has no bytes but must still render as one empty segment.
        if line_range.is_empty() {
            frame.segments.push(ViewportSegment {
                byte_range: line_range,
                text: String::new(),
                line_index,
                starts_line: true,
            });
            return Ok(());
        }

        let mut cursor = line_range.start;
        let mut first = true;
        while cursor < line_range.end {
            // Never ask the source for more than this line still needs, so a
            // viewport of short lines does not pull 4 KiB per line.
            let ask = CHUNKED_SOURCE_QUERY_BYTES.min(line_range.end - cursor);
            frame.requested_source_bytes += ask;

            let window = self.source.copy_window(cursor, ask)?;
            debug_assert!(!window.is_empty(), "non-empty span copied no bytes");
            let text_len = window.len();
            frame.materialized_bytes += text_len;
            frame.segments.push(ViewportSegment {
                byte_range: cursor..cursor + text_len,
                text: window,
                line_index,
                starts_line: first,
            });
            first = false;
            cursor += text_len;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chunked_source::{
        CHUNKED_SOURCE_LEAF_BYTES, MAX_CHUNKED_SOURCE_BYTES, MAX_VISIBLE_LINE_RANGES,
    };

    #[test]
    fn empty_source_yields_one_empty_line() {
        // An empty source still exposes a single logical line so the viewport
        // has somewhere to place a caret.
        let source = ChunkedSource::from_text("").unwrap();
        assert_eq!(source.line_count(), 1);
        let adapter = ViewportAdapter::new(&source);
        let frame = adapter.frame(0, 10, 2).unwrap();
        assert_eq!(frame.segments.len(), 1);
        assert!(frame.segments[0].text.is_empty());
        assert!(frame.segments[0].starts_line);
        assert_eq!(frame.materialized_bytes, 0);
        assert_eq!(frame.requested_source_bytes, 0);
        assert_eq!(frame.max_segment_bytes(), 0);
    }

    #[test]
    fn every_segment_respects_the_query_bound() {
        // A single extremely long line forces segmentation.
        let source = ChunkedSource::from_text(&"a".repeat(20_000)).unwrap();
        let adapter = ViewportAdapter::new(&source);
        let frame = adapter.frame(0, 1, 0).unwrap();
        assert!(frame.segments.len() > 1);
        assert!(frame.all_segments_bounded());
        assert!(frame.max_segment_bytes() <= CHUNKED_SOURCE_QUERY_BYTES);
        assert_eq!(frame.materialized_bytes, 20_000);
        assert_eq!(frame.joined_text().len(), 20_000);

        // Segments are contiguous and cover the whole line.
        let mut cursor = 0;
        for segment in &frame.segments {
            assert_eq!(segment.byte_range.start, cursor);
            cursor = segment.byte_range.end;
        }
        assert_eq!(cursor, 20_000);
    }

    #[test]
    fn line_splitting_preserves_utf8_boundaries() {
        // Build a long single line made of multi-byte characters so that any
        // naive 4 KiB slice would split a code point.
        let mut line = String::new();
        while line.len() < 9_000 {
            line.push('🙂'); // 4 bytes each
        }
        let source = ChunkedSource::from_text(&line).unwrap();
        let adapter = ViewportAdapter::new(&source);
        let frame = adapter.frame(0, 1, 0).unwrap();
        let joined = frame.joined_text();
        assert_eq!(joined, line);
        assert!(frame.all_segments_bounded());
        // Reconstruct via reported byte ranges and confirm each is a valid slice.
        for segment in &frame.segments {
            assert_eq!(&line[segment.byte_range.clone()], segment.text);
        }
    }

    #[test]
    fn viewport_reads_only_viewport_plus_overscan_bytes() {
        // 1 MiB source, small viewport: requested bytes must be far below the
        // document size. Line layout: one newline every 32 bytes.
        let mut text = String::new();
        for _ in 0..32 {
            text.push_str("0123456789012345678901234567890\n"); // 32 bytes/line
        }
        // Repeat to ~1 MiB.
        let block = text.clone();
        while text.len() < 1024 * 1024 {
            text.push_str(&block);
        }
        let source = ChunkedSource::from_text(&text).unwrap();
        let adapter = ViewportAdapter::new(&source);
        let total = source.len_bytes();
        let frame = adapter.frame(1000, 20, 8).unwrap();
        assert!(frame.all_segments_bounded());
        // 36 lines * ~32 bytes = ~1.2 KiB requested, not ~1 MiB.
        assert!(
            frame.requested_source_bytes < 8192,
            "requested {} bytes for a {}-byte source",
            frame.requested_source_bytes,
            total
        );
        assert!(frame.materialized_bytes < 8192);
    }

    #[test]
    fn frame_covers_visible_lines_with_overscan_in_order() {
        let source = ChunkedSource::from_text("a\nb\nc\nd\ne\nf\ng\nh").unwrap();
        let adapter = ViewportAdapter::new(&source);
        // visible_line_ranges uses a half-open window: lines [2, 6) for
        // first=3, visible=2, overscan=1. That is c, d, e, f (indexes 2..=5).
        let frame = adapter.frame(3, 2, 1).unwrap();
        let indexes: Vec<usize> = frame.segments.iter().map(|s| s.line_index).collect();
        assert_eq!(indexes, vec![2, 3, 4, 5]);
        assert!(frame.segments.iter().all(|s| s.starts_line));
        let line_texts: Vec<&str> = frame.segments.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(line_texts, vec!["c", "d", "e", "f"]);
    }

    #[test]
    fn blank_lines_are_preserved_as_empty_segments() {
        let source = ChunkedSource::from_text("a\n\nb").unwrap();
        let adapter = ViewportAdapter::new(&source);
        let frame = adapter.frame(0, 3, 0).unwrap();
        // Second line is empty but must still appear.
        assert_eq!(frame.segments.len(), 3);
        assert_eq!(frame.segments[1].text, "");
        assert!(frame.segments[1].starts_line);
    }

    #[test]
    fn descriptor_budget_is_enforced() {
        // A source with more lines than the 512-descriptor budget, viewed in
        // one tall request, must be rejected rather than truncated.
        let mut text = String::new();
        for _ in 0..(MAX_VISIBLE_LINE_RANGES + 8) {
            text.push_str("x\n");
        }
        let source = ChunkedSource::from_text(&text).unwrap();
        assert!(source.line_count() > MAX_VISIBLE_LINE_RANGES);
        let adapter = ViewportAdapter::new(&source);
        let err = adapter
            .frame(0, MAX_VISIBLE_LINE_RANGES + 1, 0)
            .unwrap_err();
        assert_eq!(err, ViewportError::TooManyVisibleLines);
    }

    #[test]
    fn huge_source_viewport_stays_bounded() {
        // Guarantee many short lines so the viewport byte count is
        // unambiguously small: 15 bytes + LF = 16 bytes per line.
        let line = "012345678901234\n"; // 16 bytes
        let mut text = String::with_capacity(MAX_CHUNKED_SOURCE_BYTES);
        while text.len() + line.len() <= MAX_CHUNKED_SOURCE_BYTES {
            text.push_str(line);
        }
        let source = ChunkedSource::from_text(&text).unwrap();
        // The source is essentially the full 10 MiB design cap.
        assert!(source.len_bytes() >= 10 * 1024 * 1024 - line.len());
        let adapter = ViewportAdapter::new(&source);
        let mid = source.line_count() / 2;
        let frame = adapter.frame(mid, 30, 6).unwrap();
        assert!(frame.all_segments_bounded());
        // 42 lines * 16 bytes = 672 bytes, nowhere near the source size.
        assert!(
            frame.requested_source_bytes <= 42 * 16,
            "mid-document viewport requested too much: {}",
            frame.requested_source_bytes
        );
        assert!(frame.materialized_bytes <= 42 * 16);
        assert_eq!(frame.segments.len(), 42);
        // The source still retains the whole document; only the viewport is small.
        assert!(source.retained_backing_bytes() >= text.len());
    }

    #[test]
    fn leaf_boundaries_do_not_split_segments() {
        // Ensure a line spanning several 4 KiB leaves still yields contiguous,
        // bounded, boundary-correct segments.
        let leaf = CHUNKED_SOURCE_LEAF_BYTES;
        let mut text = String::new();
        for _ in 0..(leaf / 4 + 10) {
            text.push('🙂');
        }
        let source = ChunkedSource::from_text(&text).unwrap();
        let adapter = ViewportAdapter::new(&source);
        let frame = adapter.frame(0, 1, 0).unwrap();
        let mut rebuilt = String::new();
        for segment in &frame.segments {
            rebuilt.push_str(&text[segment.byte_range.clone()]);
        }
        assert_eq!(rebuilt, text);
        assert!(frame.all_segments_bounded());
    }
}
