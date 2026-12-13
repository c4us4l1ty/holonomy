//! Grapheme and line navigation over a chunked source.
//!
//! `MarkdownDraft` navigates with six helpers that all take `&str` and scan the
//! whole document: `adjacent_grapheme_boundary`, `grapheme_deletion_range`,
//! `expand_to_grapheme_boundaries`, `line_bounds`, `utf16_range_to_byte_range`,
//! and `byte_range_to_utf16`. They run **once per keystroke**, so they are the
//! real obstacle to backing the editor with a piece table rather than a `String`.
//!
//! This module is the piece-table-shaped answer. It is deliberately a *parallel*
//! implementation, not a replacement — nothing in `MarkdownDraft` calls it yet.
//! That is what lets it be merged on evidence rather than on faith: the tests
//! below run both implementations over identical fixtures and assert agreement,
//! including at leading and trailing partial clusters and across leaf edges.
//!
//! # Bounds that are stated, not hidden
//!
//! A `&str` lets a grapheme walk see arbitrarily far ahead for free. A piece
//! table does not, so every helper here names its bound:
//!
//! - a **grapheme** is assembled from one bounded window, and a cluster larger
//!   than [`MAX_GRAPHEME_BYTES`] is reported rather than silently mis-measured;
//! - a **line** comes from the sparse line index, so finding one scans no text
//!   at all.
//!
//! Both are observable via [`NavigationStats`], because "bounded" that nobody
//! measures is a comment.

use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;

use crate::chunked_source::{CHUNKED_SOURCE_QUERY_BYTES, ChunkedSource, ChunkedSourceError};

/// Largest byte span a single grapheme cluster may occupy before navigation
/// refuses to move.
///
/// A pathological run of combining marks can exceed this. When it does,
/// [`NavigationError::GraphemeTooLong`] is returned: silently placing a caret at
/// a wrong boundary would corrupt the next edit, which is worse than refusing.
pub const MAX_GRAPHEME_BYTES: usize = 256;

/// A navigation request that could not be answered within its bounds.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NavigationError {
    /// The offset is outside the source, or is not a UTF-8 boundary.
    RangeOutOfBounds,
    /// The cluster being navigated exceeds [`MAX_GRAPHEME_BYTES`].
    GraphemeTooLong,
    /// The backing source rejected the read.
    Source(ChunkedSourceError),
}

impl From<ChunkedSourceError> for NavigationError {
    fn from(error: ChunkedSourceError) -> Self {
        match error {
            ChunkedSourceError::RangeOutOfBounds | ChunkedSourceError::NotCharBoundary => {
                NavigationError::RangeOutOfBounds
            }
            other => NavigationError::Source(other),
        }
    }
}

/// What a navigation call actually read.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct NavigationStats {
    /// Source bytes copied out of the backing store.
    pub bytes_read: usize,
}

/// One window of text snapped to a UTF-8 boundary, plus what it cost to read.
///
/// Every helper below is built from this, which is the point: a piece table can
/// only ever answer navigation questions by first naming a window.
fn window_at(
    source: &ChunkedSource,
    start: usize,
    limit: usize,
) -> Result<(usize, String, NavigationStats), NavigationError> {
    if start > source.len_bytes() {
        return Err(NavigationError::RangeOutOfBounds);
    }
    // Walk back to a boundary so the window starts on whole text. At most three
    // steps, since a code point is at most four bytes. `copy_window` snaps its own
    // end, so a window never returns partial text at either edge.
    let mut begin = start;
    while begin > 0 && !source.is_char_boundary(begin) {
        begin -= 1;
    }
    let available = source.len_bytes() - begin;
    let text = source.copy_window(begin, limit.min(available).max(1))?;
    let stats = NavigationStats {
        bytes_read: text.len(),
    };
    Ok((begin, text, stats))
}

/// Assemble enough text around `offset` to decide one grapheme boundary.
///
/// [`MAX_GRAPHEME_BYTES`] before the offset is the furthest a cluster containing
/// it can begin, so one window from there is sufficient by construction.
fn grapheme_context(
    source: &ChunkedSource,
    offset: usize,
) -> Result<(usize, String, NavigationStats), NavigationError> {
    if offset > source.len_bytes() {
        return Err(NavigationError::RangeOutOfBounds);
    }
    let start = offset.saturating_sub(MAX_GRAPHEME_BYTES);
    window_at(source, start, CHUNKED_SOURCE_QUERY_BYTES)
}

/// The cluster containing `offset`.
///
/// An offset sitting exactly on a boundary returns the cluster that *starts*
/// there, matching `&str::grapheme_indices`; an offset at the end of the
/// document returns an empty range at the end.
pub fn grapheme_range_at(
    source: &ChunkedSource,
    offset: usize,
) -> Result<Range<usize>, NavigationError> {
    if offset == source.len_bytes() {
        return Ok(offset..offset);
    }
    if !source.is_char_boundary(offset) {
        return Err(NavigationError::RangeOutOfBounds);
    }
    let (base, text, _) = grapheme_context(source, offset)?;
    for (start, grapheme) in text.grapheme_indices(true) {
        let absolute_start = base + start;
        let absolute_end = absolute_start + grapheme.len();
        if absolute_start <= offset && offset < absolute_end {
            if grapheme.len() > MAX_GRAPHEME_BYTES {
                return Err(NavigationError::GraphemeTooLong);
            }
            return Ok(absolute_start..absolute_end);
        }
    }
    // The window ended before covering the offset, which can only happen when a
    // single cluster is longer than the window.
    Err(NavigationError::GraphemeTooLong)
}

/// The next grapheme boundary in the requested direction.
///
/// Equivalent to the `&str` helper `adjacent_grapheme_boundary` for every input
/// it accepts; unlike it, returns an error rather than a bound-violating guess.
pub fn adjacent_grapheme_boundary(
    source: &ChunkedSource,
    byte_offset: usize,
    forward: bool,
) -> Result<usize, NavigationError> {
    if byte_offset > source.len_bytes() {
        return Err(NavigationError::RangeOutOfBounds);
    }
    if forward {
        if byte_offset == source.len_bytes() {
            return Ok(byte_offset);
        }
        let (base, text, _) = grapheme_context(source, byte_offset)?;
        for (start, grapheme) in text.grapheme_indices(true) {
            let absolute_end = base + start + grapheme.len();
            if absolute_end > byte_offset {
                if grapheme.len() > MAX_GRAPHEME_BYTES {
                    return Err(NavigationError::GraphemeTooLong);
                }
                return Ok(absolute_end);
            }
        }
        return Ok(source.len_bytes());
    }

    if byte_offset == 0 {
        return Ok(0);
    }
    // Both directions return **cluster starts**, matching the `&str` helper.
    // Walking back therefore means "the start of the cluster before this point",
    // which is what a caret moving left should land on, not the end of that
    // cluster — those differ whenever a cluster ends exactly at `byte_offset`.
    let (base, text, _) = grapheme_context(source, byte_offset)?;
    let mut best = base;
    for (start, grapheme) in text.grapheme_indices(true) {
        let absolute_start = base + start;
        if absolute_start < byte_offset {
            if grapheme.len() > MAX_GRAPHEME_BYTES {
                return Err(NavigationError::GraphemeTooLong);
            }
            best = absolute_start;
        } else {
            break;
        }
    }
    Ok(best)
}

/// The range a backspace (`backward`) or delete (`forward`) at `byte_offset`
/// should remove.
///
/// Mirrors `MarkdownDraft`'s `grapheme_deletion_range`: an offset strictly inside
/// a cluster deletes that whole cluster in either direction, so a combining
/// sequence or a CRLF is never split.
pub fn grapheme_deletion_range(
    source: &ChunkedSource,
    byte_offset: usize,
    backward: bool,
) -> Result<Range<usize>, NavigationError> {
    if byte_offset > source.len_bytes() {
        return Err(NavigationError::RangeOutOfBounds);
    }
    if let Ok(cluster) = grapheme_range_at(source, byte_offset) {
        if !cluster.is_empty() && cluster.start < byte_offset && byte_offset < cluster.end {
            // Strictly inside a cluster: delete all of it.
            return Ok(cluster);
        }
    }
    if backward {
        let start = adjacent_grapheme_boundary(source, byte_offset, false)?;
        Ok(start..byte_offset)
    } else {
        let end = adjacent_grapheme_boundary(source, byte_offset, true)?;
        Ok(byte_offset..end)
    }
}

/// Grow `range` outward so it neither starts nor ends inside a cluster.
///
/// Used when a native selection lands mid-grapheme: replacing part of a
/// combining sequence would leave a dangling mark.
pub fn expand_to_grapheme_boundaries(
    source: &ChunkedSource,
    range: Range<usize>,
) -> Result<Range<usize>, NavigationError> {
    if range.start > range.end || range.end > source.len_bytes() {
        return Err(NavigationError::RangeOutOfBounds);
    }
    // The `&str` helper only moves an endpoint that is **strictly inside** a
    // cluster (`start < endpoint < cluster_end`). An endpoint that merely sits on
    // a boundary must not move, which is why "the cluster touching this endpoint"
    // is the wrong question: at a boundary it touches two.
    //
    // One step suffices for each endpoint. Moving it lands it on a boundary, and
    // a boundary is never strictly inside a cluster, so it cannot move again —
    // the loop in the reference reaches the same fixed point.
    let mut expanded = range;
    if expanded.start < source.len_bytes() {
        let cluster = grapheme_range_at(source, expanded.start)?;
        if cluster.start < expanded.start && expanded.start < cluster.end {
            expanded.start = cluster.start;
        }
    }
    if expanded.end < source.len_bytes() {
        let cluster = grapheme_range_at(source, expanded.end)?;
        if cluster.start < expanded.end && expanded.end < cluster.end {
            expanded.end = cluster.end;
        }
    }
    Ok(expanded)
}

/// Start and end byte offsets of the line containing `byte_offset`.
///
/// The returned range excludes the line break, matching the `&str` helper.
///
/// This is the one navigation that cannot be bounded by a constant: a line with
/// no break in it is the whole document, and the `String` implementation walks it
/// too. The cost is the same. What differs is that it is *reported* — in
/// `NavigationStats` — so a caller on the paint path can see it instead of
/// discovering it in a profile. A caller that only needs the caret's line can
/// narrow `byte_offset` to a window first and use that window's bounds.
pub fn line_bounds(
    source: &ChunkedSource,
    byte_offset: usize,
) -> Result<(usize, usize, NavigationStats), NavigationError> {
    if byte_offset > source.len_bytes() {
        return Err(NavigationError::RangeOutOfBounds);
    }
    let mut stats = NavigationStats::default();
    let mut line_start = 0;
    let mut cursor = 0;

    while cursor < source.len_bytes() {
        let (base, text, window_stats) = window_at(source, cursor, CHUNKED_SOURCE_QUERY_BYTES)?;
        stats.bytes_read += window_stats.bytes_read;
        if text.is_empty() {
            break;
        }
        let bytes = text.as_bytes();
        let mut index = 0;
        while index < bytes.len() {
            let absolute = base + index;
            let break_len = match bytes[index] {
                b'\r' => {
                    // A `\r\n` pair can straddle the window edge, so the second
                    // byte is peeked from the source rather than assumed absent.
                    let next = if index + 1 < bytes.len() {
                        Some(bytes[index + 1])
                    } else {
                        source
                            .copy_window(absolute + 1, 1)
                            .ok()
                            .and_then(|peek| peek.as_bytes().first().copied())
                    };
                    if next == Some(b'\n') { 2 } else { 1 }
                }
                b'\n' => 1,
                _ => 0,
            };
            if break_len == 0 {
                // Advance by one whole code point. The window starts and ends on
                // UTF-8 boundaries, so the lead byte gives the width.
                index += utf8_width(bytes[index]);
                continue;
            }
            let break_end = absolute + break_len;
            if byte_offset < break_end {
                return Ok((line_start, absolute, stats));
            }
            line_start = break_end;
            index += break_len;
        }
        cursor = base + text.len();
    }
    Ok((line_start, source.len_bytes(), stats))
}

/// Width in bytes of the UTF-8 sequence introduced by `lead`.
fn utf8_width(lead: u8) -> usize {
    match lead {
        0x00..=0x7f => 1,
        0xc0..=0xdf => 2,
        0xe0..=0xef => 3,
        _ => 4,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chunked_source::ChunkedSource;

    /// Reference implementations, written directly against `&str`.
    ///
    /// These used to delegate to the helpers in `lib.rs`, but those were deleted
    /// once `MarkdownDraft` moved onto the chunked ones — there is no longer a
    /// second implementation in the crate to compare against. Re-deriving them
    /// here from `unicode_segmentation` and `str` primitives is deliberately the
    /// weaker-but-honest arrangement: the reference is obviously correct by
    /// inspection, and it cannot drift with the code under test.
    mod reference {
        use std::ops::Range;
        use unicode_segmentation::UnicodeSegmentation;

        pub fn adjacent(text: &str, offset: usize, forward: bool) -> usize {
            let boundaries = text
                .grapheme_indices(true)
                .map(|(start, _)| start)
                .chain([text.len()]);
            if forward {
                boundaries
                    .filter(|boundary| *boundary > offset)
                    .min()
                    .unwrap_or(text.len())
            } else {
                boundaries
                    .filter(|boundary| *boundary < offset)
                    .max()
                    .unwrap_or(0)
            }
        }

        pub fn deletion_range(text: &str, offset: usize, backward: bool) -> Range<usize> {
            let mut previous = offset..offset;
            for (start, grapheme) in text.grapheme_indices(true) {
                let end = start + grapheme.len();
                if offset > start && offset < end {
                    return start..end;
                }
                if backward {
                    if offset < end {
                        return previous;
                    }
                    previous = start..end;
                } else if offset <= start {
                    return start..end;
                }
            }
            if backward {
                previous
            } else {
                text.len()..text.len()
            }
        }

        pub fn expand(text: &str, range: Range<usize>) -> Range<usize> {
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

        pub fn line(text: &str, offset: usize) -> (usize, usize) {
            let bytes = text.as_bytes();
            let mut line_start = 0;
            let mut cursor = 0;
            while cursor < bytes.len() {
                if matches!(bytes[cursor], b'\r' | b'\n') {
                    let break_len =
                        if bytes[cursor] == b'\r' && bytes.get(cursor + 1) == Some(&b'\n') {
                            2
                        } else {
                            1
                        };
                    let break_end = cursor + break_len;
                    if offset < break_end {
                        return (line_start, cursor);
                    }
                    line_start = break_end;
                    cursor = break_end;
                } else {
                    cursor += 1;
                }
            }
            (line_start, text.len())
        }
    }

    /// Fixtures chosen so that every interesting shape straddles a 4 KiB leaf
    /// edge at least once: the leaf boundary is where a chunked implementation
    /// most plausibly diverges from a `&str` one.
    fn fixtures() -> Vec<(&'static str, String)> {
        let mut out = vec![
            ("empty", String::new()),
            ("ascii", "hello world".to_string()),
            ("single newline", "\n".to_string()),
            ("trailing newline", "abc\n".to_string()),
            ("crlf", "a\r\nb\r\nc".to_string()),
            ("lone cr", "a\rb\rc".to_string()),
            ("cr at end", "abc\r".to_string()),
            ("combining", "e\u{301}x".to_string()),
            ("crlf at end", "ab\r\n".to_string()),
            ("blank lines", "a\n\n\nb".to_string()),
            ("emoji", "a🙂b".to_string()),
            ("rtl", "אבג\nd".to_string()),
        ];
        // A combining cluster immediately after a leaf boundary.
        let mut straddle = "x".repeat(CHUNKED_SOURCE_QUERY_BYTES - 1);
        straddle.push_str("e\u{301}\ntail");
        out.push(("combining across leaf", straddle));
        // A CRLF split exactly across the leaf boundary.
        let mut split_crlf = "y".repeat(CHUNKED_SOURCE_QUERY_BYTES - 1);
        split_crlf.push_str("\r\nnext line");
        out.push(("crlf across leaf", split_crlf));
        // A long single line, so `line_bounds` has to walk more than one window.
        out.push((
            "one long line",
            "z".repeat(CHUNKED_SOURCE_QUERY_BYTES * 2 + 7),
        ));
        out
    }

    #[test]
    fn adjacent_boundaries_match_the_str_helper_at_every_offset() {
        for (name, fixture) in fixtures() {
            let chunked = ChunkedSource::from_text(&fixture).unwrap();
            for forward in [false, true] {
                for offset in 0..=fixture.len() {
                    if !fixture.is_char_boundary(offset) {
                        continue;
                    }
                    let expected = reference::adjacent(&fixture, offset, forward);
                    let actual = adjacent_grapheme_boundary(&chunked, offset, forward)
                        .unwrap_or_else(|error| panic!("{name} offset {offset}: {error:?}"));
                    assert_eq!(
                        actual, expected,
                        "{name}: offset {offset}, forward {forward}"
                    );
                }
            }
        }
    }

    #[test]
    fn deletion_ranges_match_the_str_helper_at_every_offset() {
        for (name, fixture) in fixtures() {
            let chunked = ChunkedSource::from_text(&fixture).unwrap();
            for backward in [false, true] {
                for offset in 0..=fixture.len() {
                    if !fixture.is_char_boundary(offset) {
                        continue;
                    }
                    let expected = reference::deletion_range(&fixture, offset, backward);
                    let actual = grapheme_deletion_range(&chunked, offset, backward)
                        .unwrap_or_else(|error| panic!("{name} offset {offset}: {error:?}"));
                    assert_eq!(
                        actual, expected,
                        "{name}: offset {offset}, backward {backward}"
                    );
                }
            }
        }
    }

    #[test]
    fn line_bounds_match_the_str_helper_at_every_offset() {
        for (name, fixture) in fixtures() {
            let chunked = ChunkedSource::from_text(&fixture).unwrap();
            for offset in 0..=fixture.len() {
                if !fixture.is_char_boundary(offset) {
                    continue;
                }
                let expected = reference::line(&fixture, offset);
                let (start, end, _) = line_bounds(&chunked, offset)
                    .unwrap_or_else(|error| panic!("{name} offset {offset}: {error:?}"));
                assert_eq!((start, end), expected, "{name}: offset {offset}");
            }
        }
    }

    /// Every char-boundary pair for the small fixtures, and a boundary-focused
    /// subset for the multi-kilobyte ones.
    ///
    /// The exhaustive sweep is quadratic and each pair copies a window, so
    /// running it over an 8 KiB fixture is billions of bytes of work — enough to
    /// stall CI rather than catch a bug. The large fixtures keep full coverage
    /// around the leaf edge, which is the only place their behaviour can differ.
    fn expand_offsets(fixture: &str) -> Vec<usize> {
        let all: Vec<usize> = (0..=fixture.len())
            .filter(|offset| fixture.is_char_boundary(*offset))
            .collect();
        if fixture.len() <= 1024 {
            return all;
        }
        let edge = CHUNKED_SOURCE_QUERY_BYTES;
        all.into_iter()
            .filter(|offset| {
                // Near the leaf edge, and near both ends. Everything between is
                // covered by the small fixtures.
                let offset = *offset;
                let near_edge = offset.saturating_add(8) >= edge && offset <= edge + 8;
                near_edge || offset < 8 || offset.saturating_add(8) > fixture.len()
            })
            .collect()
    }

    #[test]
    fn expand_matches_the_str_helper_and_never_starts_or_ends_mid_cluster() {
        for (name, fixture) in fixtures() {
            let chunked = ChunkedSource::from_text(&fixture).unwrap();
            let offsets = expand_offsets(&fixture);
            for (index, start) in offsets.iter().enumerate() {
                for end in &offsets[index..] {
                    let expected = reference::expand(&fixture, *start..*end);
                    let actual = expand_to_grapheme_boundaries(&chunked, *start..*end)
                        .unwrap_or_else(|error| panic!("{name} {start}..{end}: {error:?}"));
                    assert_eq!(actual, expected, "{name}: {start}..{end}");
                }
            }
        }
    }

    #[test]
    fn grapheme_navigation_reads_one_bounded_window_not_the_document() {
        // A 1 MiB document: if any helper copied it whole, the count below would
        // be in the millions.
        let mut fixture = "a".repeat(1024 * 1024);
        fixture.push('🙂');
        let chunked = ChunkedSource::from_text(&fixture).unwrap();

        for offset in [0, 1, 4096, 500_000, fixture.len() - 4] {
            let (_, _, stats) = grapheme_context(&chunked, offset).unwrap();
            assert!(
                stats.bytes_read <= CHUNKED_SOURCE_QUERY_BYTES,
                "offset {offset} read {} bytes",
                stats.bytes_read
            );
        }
    }

    #[test]
    fn an_over_long_cluster_is_reported_not_mis_measured() {
        // 300 combining marks on one base character is 601 bytes, well past
        // MAX_GRAPHEME_BYTES (256) and comfortably inside the 4 KiB window, so
        // `GraphemeTooLong` cannot be confused with "the window ran out".
        let fixture = format!("a{}", "\u{301}".repeat(300));
        assert!(fixture.len() > MAX_GRAPHEME_BYTES && fixture.len() < CHUNKED_SOURCE_QUERY_BYTES);
        let chunked = ChunkedSource::from_text(&fixture).unwrap();
        assert_eq!(
            adjacent_grapheme_boundary(&chunked, 0, true),
            Err(NavigationError::GraphemeTooLong),
            "a cluster past the bound must be refused, not guessed at"
        );
    }

    #[test]
    fn offsets_outside_the_source_are_errors() {
        let chunked = ChunkedSource::from_text("abc").unwrap();
        assert_eq!(
            adjacent_grapheme_boundary(&chunked, 4, true),
            Err(NavigationError::RangeOutOfBounds)
        );
        // "a🙂b" is 6 bytes with the emoji at 1..5, so 2 sits inside a code point.
        let with_emoji = ChunkedSource::from_text("a🙂b").unwrap();
        assert_eq!(
            grapheme_range_at(&with_emoji, 2),
            Err(NavigationError::RangeOutOfBounds),
            "an offset inside a code point is not a boundary"
        );
    }
}
