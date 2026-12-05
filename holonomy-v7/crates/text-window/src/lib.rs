//! Bounded, UTF-8-safe streaming windows for Markdown source.
//!
//! This is only a low-level input primitive. It does not parse Markdown, enforce
//! a process-wide plaintext budget, or prevent a callback from retaining/copying
//! the borrowed text. The caller must keep callbacks short and account for every
//! copy it creates.

use std::io::{self, Error, ErrorKind, Read};
use std::ops::ControlFlow;

/// Maximum bytes in an ordinary active text window used by the v7 design.
/// This is a target for future integration, not a measured memory guarantee.
pub const TARGET_WINDOW_BYTES: usize = 64 * 1024;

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
