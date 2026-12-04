//! The editor loop: intents in, a frame out — the headless half of Block 6's shell.
//!
//! Block 5 ended with a chain of parts that each had a test and none had a caller: the height index
//! knew where a viewport was, the window join turned that into bytes, the reader turned bytes into
//! text, and the run tree turned text into geometry that paint and hit-test both walk. This crate
//! is the loop that closes the ring — an **intent** (a keystroke, a click, a scroll, a resize)
//! changes one of the parts, and a **frame** is what a window would draw.
//!
//! # What this is not
//!
//! There is no window, no font, no GPU, no palette and no GPUI in this crate, and nothing here
//! claims any of Block 6's gates. Those gates are about a shipped app on reference hardware: a
//! budget table in seconds, kill-power recovery, a hand-off drill, zero idle repaint. What can be
//! built and *proven* before any of that exists is the loop itself, and that is what this is. The
//! shaper is still a trait the shell is generic over, so the fake stands where Block 8's pipeline
//! will stand, and gate 2's clock stays unclaimed (AUDIT OQ-12).
//!
//! # The height write-back, and why it is a loop
//!
//! The Eye's height index is *measured*, never known: leaf heights are zero until something lays
//! the leaf out. A shell is exactly the thing that lays leaves out, so [`Editor::frame`] does what
//! no earlier layer could — it writes what the layout measured back into the index. Three
//! consequences are worth stating rather than discovering:
//!
//! * A leaf's height is the height of the **lines that start in it**. That partitions the document
//!   exactly (every line starts once, so the heights sum to the height of one continuous layout of
//!   the document) which is why the index also stores **where each leaf's first cluster sits in its
//!   line, whether the leaf ended on a bare CR, and the segmentation state its text ended in**.
//!   Without the first, a paragraph split across two leaves would break where the leaf ends and the
//!   scroll bar would grow a line per boundary (AUDIT OQ-16, D-20); without the second, a `\r\n`
//!   whose two bytes fall either side of a leaf cut would be charged two lines instead of one
//!   (AUDIT D-21); without the third, a leaf that opens inside a cluster would invent a caret no
//!   renderer draws and would stop a backspace at its edge (AUDIT OQ-17, D-22).
//! * Because the carry is stored, a frame can begin at a **line** rather than at a leaf. A screen
//!   that began at a leaf boundary would re-wrap the paragraph from a point the document never
//!   breaks at, and every cluster below it would be drawn where the document does not put it.
//! * A **width change is a new geometry.** Every measured height and every carried offset is a
//!   claim about the old wrap width, so [`Editor::resize`] empties both rather than adjusting them,
//!   and the next frame is *provisional*: with nothing measured there is nothing to scroll by
//!   either, so it starts at the top and widens leaf by leaf until the screen is full.
//!   [`Frame::provisional`] says so.
//!
//! # The caret is the document's, the cluster is the Eye's
//!
//! Editing deletes clusters, not bytes and not characters: `backspace` asks the document for the
//! bytes of the leaf the caret is in, asks the Eye's segmentation where the last cluster begins,
//! and cuts there. The two layers agree because the caret only ever lands on a boundary the Eye
//! produced — which is the check OQ-15 said was missing, and which `tests/editing.rs` now performs
//! over every caret a frame offers.

mod intent;
pub mod theme;

use std::sync::Arc;

pub use crate::intent::{Effect, Intent, Move};
pub use crate::theme::{HeadingToken, PageTheme, Rgba8, QUIET_MD_DARK_THEME, QUIET_MD_THEME};

use holonomy_eye::{
    byte_window, layout_styled_in_paragraph, window_text, Caret, ClusterContext, Clusters, Fixed,
    HeightModel, Layout, ParagraphContext, Picture, Point, ShapedWindow, Shaper, Style, StyledRun,
    StyledText, View, Window, WindowText, WindowTextError,
};
use holonomy_text::{
    LiveSpan, ResidentSet, SearchMatch, SearchSummary, SegmentSink, SegmentSource, Selection,
    StylePatch, ToolbarState, TriState, Typing, TypingError, WipeRegistry,
};

/// Document word and page statistics returned by [`Editor::status_metrics`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DocumentMetrics {
    /// Current 1-based page at the viewport scroll position (`1..=total_pages`).
    pub current_page: usize,
    /// Total pages derived in `O(log N)` from the measured height index (`>= 1`).
    pub total_pages: usize,
    /// Words before the caret (`0..=total_words`).
    pub words_before_caret: u64,
    /// Total words (exact up to `2 MiB`, byte-proportional estimate above `2 MiB`).
    pub total_words: u64,
    /// Whether word counts are exact cluster counts vs O(1) estimates (`L-2` / `L-3`).
    pub words_exact: bool,
    /// Total measured document height in logical units.
    pub total_height: Fixed,
    /// Current viewport top scroll offset in logical units.
    pub scroll_top: Fixed,
    /// Current viewport height in logical units.
    pub viewport_height: Fixed,
}

#[derive(Debug, Clone, Copy)]
struct ClusterMeta {
    start: u64,
    end: u64,
    is_word: bool,
    is_space: bool,
    is_newline: bool,
}

/// Why an intent could not be carried out.
#[derive(Debug)]
pub enum ShellError {
    /// The document refused the edit — an offset inside a character, or a spine range it will not
    /// take.
    Typing(TypingError),
    /// The window's text could not be read: a source the register does not know, a refused
    /// fault-in, or a range whose edge is not a character boundary (OQ-15).
    Read(WindowTextError),
}

impl std::fmt::Display for ShellError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Typing(error) => write!(formatter, "{error}"),
            Self::Read(error) => write!(formatter, "{error}"),
        }
    }
}

impl std::error::Error for ShellError {}

impl From<TypingError> for ShellError {
    fn from(error: TypingError) -> Self {
        Self::Typing(error)
    }
}

impl From<WindowTextError> for ShellError {
    fn from(error: WindowTextError) -> Self {
        Self::Read(error)
    }
}

/// One frame: the text of the viewport, its layout, and what it cost.
#[derive(Debug)]
pub struct Frame<'a> {
    text: &'a str,
    origin: u64,
    layout: Layout<'a>,
    leaves: Window,
    reads: u64,
    shaped: usize,
    provisional: bool,
    caret: Option<Caret>,
    selection: Option<(u64, u64)>,
}

impl<'a> Frame<'a> {
    /// The viewport's text, in document coordinates starting at [`Self::origin`].
    #[must_use]
    pub fn text(&self) -> &'a str {
        self.text
    }

    /// The document offset of the frame's first byte — what the run tree was laid out from.
    #[must_use]
    pub fn origin(&self) -> u64 {
        self.origin
    }

    /// The run tree both consumers walk: paint through a [`View`], hit-test through the same one.
    #[must_use]
    pub fn layout(&self) -> &Layout<'a> {
        &self.layout
    }

    /// The leaves the height index said were on screen.
    #[must_use]
    pub fn leaves(&self) -> Window {
        self.leaves
    }

    /// How many height-index cells this frame read. The cost number, counted, not asserted.
    #[must_use]
    pub fn reads(&self) -> u64 {
        self.reads
    }

    /// How many clusters this frame shaped.
    #[must_use]
    pub fn shaped(&self) -> usize {
        self.shaped
    }

    /// Whether the geometry this frame was built on had been measured — false means the heights
    /// were empty and the frame widened from the top of the document instead of from the scroll
    /// position.
    #[must_use]
    pub fn provisional(&self) -> bool {
        self.provisional
    }

    /// Where the caret is, when it is inside this frame.
    #[must_use]
    pub fn caret(&self) -> Option<Caret> {
        self.caret
    }

    /// The selection this frame was drawn for, as ordered byte ends, when it is not empty.
    ///
    /// A frame carries the selection as well as the caret because a renderer paints both from one
    /// picture; it never re-derives a selection from the editor between a frame and its paint.
    #[must_use]
    pub fn selection(&self) -> Option<(u64, u64)> {
        self.selection
    }

    /// This frame as a picture: an owned, drawable view model (ROADMAP Block 5, `docs/TO-APP.md`
    /// M1).
    ///
    /// Nothing is recomputed here — the clusters' x and advances are the layout's, the caret is
    /// [`Layout::paint_point`]'s, and the selection's runs come from the same walk that places
    /// carets. A renderer drops the frame, keeps the picture, and draws it later.
    #[must_use]
    pub fn picture(&self) -> Picture {
        self.layout
            .picture(self.caret.map(|caret| caret.byte), self.selection)
    }
}

/// How many leaves one cluster is followed across by `cluster_before`/`cluster_after`.
///
/// A leaf cut can land inside a cluster, and a cluster — a base plus any number of marks — can
/// therefore span leaves. The walk follows it, but a document that is thousands of leaves of
/// nothing but combining marks would make one backspace a walk of the document, so it stops here
/// and the part of the cluster it has is the answer. Eight leaves of one grapheme is a guard
/// against a hostile document, not a claim about text.
const CLUSTER_LEAF_LIMIT: usize = 8;

/// The editor loop: a session, a resident set, a height index, a view and a selection.
///
/// One frame is a pure function of those five and the shaper; an intent is the smallest edit to one
/// of them that the user asked for. Nothing here holds a window's state — the shell's job is to be
/// the thing a window *calls*, not the thing it *is*.
pub struct Editor<S, R: SegmentSource, H> {
    typing: Typing<S>,
    residency: ResidentSet<R>,
    measured: Measured,
    shaper: H,
    window: Option<WindowText>,
    width: Fixed,
    viewport: Fixed,
    scroll: Fixed,
    view: View,
    selection: Selection,
    /// The spine's length when the measured index was last brought in step with it (D-50).
    ///
    /// Leaf *counts* cannot tell a tail append from a mid-document insert: both add one leaf. What
    /// tells them apart is where the new leaf begins — at the byte where the document used to end,
    /// or before it. This records that byte, so `sync_measured` can answer the question instead of
    /// guessing.
    len_synced: u64,
    /// The height and carry of the **open** tail leaf, and the document length they were measured
    /// at — or `None` while nothing has measured it (D-58).
    ///
    /// The index has one entry per *sealed* leaf, and the bytes a user is typing are in none of
    /// them until the buffer seals. A document that fits one buffer therefore measured zero
    /// height: `reflow` laid out nothing, `scroll_to` clamped every scroll to zero, and Page Down
    /// did nothing at all on a document that was several screens long. The tail is kept apart from
    /// the index rather than appended to it because the index's leaf *i* must be the spine's leaf
    /// *i* — the window's own assertion — and this leaf has no spine entry.
    tail: Option<Tail>,
    wipe_registry: Option<Arc<dyn WipeRegistry>>,
    window_slot: Option<usize>,
}

/// The open tail leaf's measured height, and the length it described.
#[derive(Debug, Clone, Copy)]
struct Tail {
    /// The document's length when this was measured; a longer or shorter one invalidates it.
    len: u64,
    /// Height of the lines that start in the tail.
    height: Fixed,
}

impl<S: SegmentSink, R: SegmentSource, H: Shaper> Editor<S, R, H> {
    /// A shell over a session and a resident set, with nothing measured and nothing scrolled.
    ///
    /// `width` is the wrap width and `viewport` the visible height, both in logical units: they are
    /// what the window would report, and the loop treats them as fixed until [`Self::resize`].
    #[must_use]
    pub fn new(
        typing: Typing<S>,
        residency: ResidentSet<R>,
        shaper: H,
        width: Fixed,
        viewport: Fixed,
    ) -> Self {
        let leaves = typing.spine().slab_count() as usize;
        let len = typing.spine().len();
        let measured = Measured::new(leaves);
        Self {
            typing,
            residency,
            measured,
            shaper,
            window: None,
            width,
            viewport,
            scroll: Fixed::ZERO,
            view: View::IDENTITY,
            selection: Selection::caret(0),
            len_synced: len,
            tail: None,
            wipe_registry: None,
            window_slot: None,
        }
    }

    fn styled_runs_for(&self, from: u64, byte_len: usize) -> Vec<StyledRun> {
        if byte_len == 0 || self.typing.spine().styles().is_empty() {
            return Vec::new();
        }
        let spans = self.typing.draft().live_style_spans(
            self.typing.spine(),
            from,
            from.saturating_add(byte_len as u64),
        );
        StyledRun::from_doc_spans(&spans, from, byte_len as u64)
    }

    /// Attaches a [`WipeRegistry`] to the resident set, typing session, and live viewport window.
    ///
    /// # Safety
    ///
    /// The editor and its registered allocations must be quiescent during wiping, and later
    /// accesses must not invalidate the registered pointers. Register immediately before wiping.
    pub unsafe fn set_wipe_registry(&mut self, registry: Arc<dyn WipeRegistry>) {
        self.unarm_window();
        // SAFETY: the caller guarantees quiescence and pointer validity for both owned components.
        unsafe { self.residency.set_wipe_registry(Arc::clone(&registry)) };
        // SAFETY: the same guarantee applies to the typing buffers and their undo copies.
        unsafe { self.typing.set_wipe_registry(Arc::clone(&registry)) };
        self.wipe_registry = Some(registry);
        self.arm_window();
    }

    /// Volatile-zeroes all resident plaintext (`ResidentSet`, `Typing`, and `WindowText`) in place.
    pub fn wipe_all_in_place(&mut self) -> usize {
        self.unarm_window();
        let mut wiped = self.residency.wipe_all_in_place();
        wiped = wiped.saturating_add(self.typing.wipe_in_place());
        if let Some(mut win) = self.window.take() {
            wiped = wiped.saturating_add(win.wipe_in_place());
        }
        wiped
    }

    /// Computes [`ToolbarState`] for the active caret or selection (`UI-SPEC.md` §3, Law `U0`).
    #[must_use]
    pub fn toolbar_state(&self) -> ToolbarState {
        let (lo, hi) = self.selection.normalised();
        self.typing.toolbar_state(lo, hi)
    }

    /// Returns the uniform hyperlink URL at the current caret or selection, if any.
    #[must_use]
    pub fn link_at_caret(&self) -> Option<String> {
        match self.toolbar_state().link {
            TriState::Uniform(url) => url,
            TriState::Mixed => None,
        }
    }

    /// Computes O(log N) page metrics from the Fenwick height model and exact (<= 2 MiB) or
    /// bounded O(1) (> 2 MiB) word counts (`UI-SPEC.md` §6, Laws `L-2`, `L-3`).
    pub fn status_metrics(&mut self) -> DocumentMetrics {
        const EXACT_WORD_CAP_BYTES: u64 = 2 * 1024 * 1024;
        let doc_len = self.typing.document_len();
        let caret = self.typing.caret().min(doc_len);
        let sealed_h = self.measured.total();
        let tail_h = self.tail_height().unwrap_or(Fixed::ZERO);
        let total_height = sealed_h + tail_h;
        let vp = self.viewport.max(Fixed::ONE);
        let doc_q = total_height.sixtyfourths().max(0);
        let vp_q = vp.sixtyfourths().max(1);
        let total_pages = usize::try_from(((doc_q + vp_q - 1) / vp_q).max(1)).unwrap_or(1);
        let scroll_q = self.scroll.sixtyfourths().clamp(0, doc_q);
        let current_page =
            usize::try_from(((scroll_q / vp_q) + 1).clamp(1, total_pages as i64)).unwrap_or(1);

        if doc_len == 0 {
            return DocumentMetrics {
                current_page,
                total_pages,
                words_before_caret: 0,
                total_words: 0,
                words_exact: true,
                total_height,
                scroll_top: self.scroll,
                viewport_height: self.viewport,
            };
        }

        if doc_len <= EXACT_WORD_CAP_BYTES {
            if let Ok((before, total)) = self.count_words_bounded(caret) {
                return DocumentMetrics {
                    current_page,
                    total_pages,
                    words_before_caret: before,
                    total_words: total,
                    words_exact: true,
                    total_height,
                    scroll_top: self.scroll,
                    viewport_height: self.viewport,
                };
            }
        }

        DocumentMetrics {
            current_page,
            total_pages,
            words_before_caret: if caret == 0 { 0 } else { (caret / 6).max(1) },
            total_words: (doc_len / 6).max(1),
            words_exact: false,
            total_height,
            scroll_top: self.scroll,
            viewport_height: self.viewport,
        }
    }

    fn count_words_bounded(&mut self, caret: u64) -> Result<(u64, u64), ShellError> {
        let leaf_count = self.typing.spine().slab_count() as usize;
        let doc_len = self.typing.document_len();
        let mut ranges: Vec<(u64, u64)> = Vec::new();
        if leaf_count == 0 {
            if doc_len > 0 {
                ranges.push((0, doc_len));
            }
        } else {
            for leaf in 0..leaf_count {
                let Some((start, end)) = self.leaf_bounds(leaf) else {
                    continue;
                };
                if start < end {
                    ranges.push((start, end));
                }
            }
        }
        let mut total_words = 0u64;
        let mut words_before = 0u64;
        let mut in_word = false;
        let mut captured_caret = caret == 0;

        for (start, end) in ranges {
            let read = self.read(start, end)?;
            for (rel, ch) in read.text().char_indices() {
                let byte_pos = start + rel as u64;
                if !captured_caret && byte_pos >= caret {
                    words_before = total_words;
                    captured_caret = true;
                }
                let word_char = ch.is_alphanumeric() || ch == '_';
                if word_char {
                    if !in_word {
                        total_words += 1;
                    }
                    in_word = true;
                } else {
                    in_word = false;
                }
            }
        }
        if !captured_caret {
            words_before = total_words;
        }
        Ok((words_before, total_words))
    }

    /// Applies `patch` over the active selection as one undoable Spine transaction.
    pub fn format_selection(&mut self, patch: &StylePatch) -> Result<bool, ShellError> {
        let (lo, hi) = self.selection.normalised();
        if lo == hi {
            return Ok(false);
        }
        let before = self.typing.spine().clone();
        self.typing.apply_style(lo, hi, patch)?;
        let changed = !self.typing.spine().ptr_eq(&before);
        self.invalidate_after_cut_or_restore(&before);
        if changed {
            self.selection = Selection::new(lo, hi.min(self.typing.document_len()));
        }
        Ok(changed)
    }

    /// Applies a batch of `(start, end, patch)` style edits as one single-undo Spine transaction
    /// across arbitrary slab boundaries (Block 7 Gate 3).
    pub fn apply_styles_batch(
        &mut self,
        edits: &[(u64, u64, StylePatch)],
    ) -> Result<bool, ShellError> {
        let before = self.typing.spine().clone();
        self.typing.apply_styles_batch(edits)?;
        let changed = !self.typing.spine().ptr_eq(&before);
        self.invalidate_after_cut_or_restore(&before);
        Ok(changed)
    }

    /// Sets or clears (`url = None`) a hyperlink target across the active selection.
    pub fn set_selection_link(&mut self, url: Option<&str>) -> Result<bool, ShellError> {
        let (lo, hi) = self.selection.normalised();
        if lo == hi {
            return Ok(false);
        }
        let before = self.typing.spine().clone();
        self.typing.set_link(lo, hi, url)?;
        let changed = !self.typing.spine().ptr_eq(&before);
        self.invalidate_after_cut_or_restore(&before);
        if changed {
            self.selection = Selection::new(lo, hi.min(self.typing.document_len()));
        }
        Ok(changed)
    }

    /// Collects non-overlapping matches without widening [`ResidentSet`], refusing result sets
    /// above [`holonomy_text::MAX_COLLECTED_MATCHES`]. Use [`Self::find_nth`] for dense searches.
    pub fn find_all(&mut self, needle: &str) -> Result<Vec<SearchMatch>, ShellError> {
        self.typing
            .find_all(needle.as_bytes(), self.residency.source_mut())
            .map_err(|err| ShellError::Typing(TypingError::Search(err)))
    }

    /// Counts matches and selects one by index without collecting all match positions.
    ///
    /// # Errors
    ///
    /// Returns an error when scanning cannot complete or the needle exceeds the scan limit.
    pub fn find_nth(&mut self, needle: &str, index: u64) -> Result<SearchSummary, ShellError> {
        self.typing
            .find_nth(needle.as_bytes(), index, self.residency.source_mut())
            .map_err(|err| ShellError::Typing(TypingError::Search(err)))
    }

    /// Selects `[start, end)` (clamped to document bounds) and positions the caret at `end`.
    pub fn select_range(&mut self, start: u64, end: u64) -> Result<(), ShellError> {
        let doc_len = self.typing.document_len();
        let lo = start.min(doc_len);
        let hi = end.min(doc_len);
        self.typing.insert_at(hi, &[])?;
        self.selection = Selection::new(lo, hi);
        Ok(())
    }

    /// Atomically replaces every non-overlapping occurrence of `needle` with `replacement` across
    /// the entire document as one undoable transaction without widening [`ResidentSet`].
    pub fn replace_all(&mut self, needle: &str, replacement: &str) -> Result<usize, ShellError> {
        let before = self.typing.spine().clone();
        let count = self.typing.replace_all(
            needle.as_bytes(),
            replacement.as_bytes(),
            self.residency.source_mut(),
        )?;
        self.invalidate_after_cut_or_restore(&before);
        if count > 0 {
            self.selection = Selection::caret(self.typing.caret());
        }
        Ok(count)
    }

    /// Merges any adjacent contiguous same-segment leaves in the active spine (`OQ-9`), returning
    /// whether the tree shape changed.
    pub fn coalesce(&mut self) -> bool {
        let before = self.typing.spine().clone();
        let merged = self.typing.coalesce();
        if merged {
            self.invalidate_after_cut_or_restore(&before);
        }
        merged
    }

    /// Restores the live document geometry to `next_spine` (for example from a historical witness)
    /// as one undoable and durably committed transition (`Block 8`).
    ///
    /// # Errors
    ///
    /// Returns an error if `next_spine` cannot be validated or committed to the sink.
    pub fn restore_spine(&mut self, next_spine: holonomy_text::Spine) -> Result<(), ShellError> {
        let before = self.typing.spine().clone();
        self.typing.restore_spine(next_spine)?;
        self.invalidate_after_cut_or_restore(&before);
        self.selection = Selection::caret(self.typing.caret());
        Ok(())
    }

    /// Reads the active selection (bounded to `max_bytes` UTF-8 bytes on a character boundary)
    /// through the resident set for clipboard export, returning `Ok(None)` when the selection is
    /// empty.
    ///
    /// # Errors
    ///
    /// Returns [`ShellError::Read`] if reading resident segments fails or the selected slice is not
    /// valid UTF-8.
    pub fn copy_selection(&mut self, max_bytes: usize) -> Result<Option<String>, ShellError> {
        if self.selection.is_empty() || max_bytes == 0 {
            return Ok(None);
        }
        let (lo, hi) = self.selection.clamped(self.document_len()).normalised();
        let target_end = hi.min(lo.saturating_add(max_bytes as u64));
        if target_end <= lo {
            return Ok(None);
        }
        let raw = holonomy_text::copy(
            &mut self.residency,
            self.typing.spine(),
            self.typing.draft(),
            self.typing.sources(),
            Selection::new(lo, target_end),
            self.typing.pending(),
        )
        .map_err(WindowTextError::from)?;
        let mut valid_len = raw.len();
        while valid_len > 0 && std::str::from_utf8(&raw[..valid_len]).is_err() {
            if raw.len() - valid_len >= 4 {
                return Err(ShellError::Read(WindowTextError::NotText { at: lo }));
            }
            valid_len -= 1;
        }
        let text = String::from_utf8(raw[..valid_len].to_vec())
            .map_err(|_| ShellError::Read(WindowTextError::NotText { at: lo }))?;
        Ok(Some(text))
    }

    /// The typing session — the document's live geometry and its history.
    #[must_use]
    pub fn typing(&self) -> &Typing<S> {
        &self.typing
    }

    /// The resident set, for a caller that wants to report what is in memory.
    #[must_use]
    pub fn residency(&self) -> &ResidentSet<R> {
        &self.residency
    }

    /// The measured heights, one per leaf.
    #[must_use]
    pub fn heights(&self) -> &HeightModel {
        &self.measured.heights
    }

    /// The document's live length, drafts applied.
    #[must_use]
    pub fn document_len(&self) -> u64 {
        self.typing.document_len()
    }

    /// The caret, as a document offset.
    #[must_use]
    pub fn caret(&self) -> u64 {
        self.typing.caret()
    }

    /// The selection, whose focus is the caret.
    #[must_use]
    pub fn selection(&self) -> Selection {
        self.selection
    }

    /// The document coordinate of the viewport's top edge.
    #[must_use]
    pub fn scroll(&self) -> Fixed {
        self.scroll
    }

    /// The wrap width in logical units.
    #[must_use]
    pub fn width(&self) -> Fixed {
        self.width
    }

    /// The viewport's height in logical units.
    #[must_use]
    pub fn viewport(&self) -> Fixed {
        self.viewport
    }

    /// The zoom and DPI transform, shared by paint and hit-test.
    #[must_use]
    pub fn view(&self) -> View {
        self.view
    }

    /// Sets the zoom and DPI transform. Geometry is unaffected: the run tree is logical.
    pub fn set_view(&mut self, view: View) {
        self.view = view;
    }

    /// Scrolls so `top` is the viewport's first logical unit, clamped into the document.
    ///
    /// The document's height here includes the **open tail** (D-58). Without it a document still
    /// inside its buffer measured nothing, and every scroll clamped to zero — Page Down did
    /// nothing on a document several screens long. A tail that cannot be read is not a reason to
    /// refuse the scroll: the clamp then uses the sealed height alone, which is what it used to do
    /// always, and the frame that follows reports the refusal.
    ///
    /// The clamp has a second way to be short, and it is the one a long document hits: the index
    /// holds heights only for the leaves a frame has **laid out**, which is the screen it drew, so
    /// on a document longer than that the measured total is the height of what has been seen. A
    /// scroll past it was refused, so no frame moved, so no frame laid the leaf below out, so the
    /// total never grew — the document stopped at its first screen and every further scroll was a
    /// no-op. The GUI never showed this because it calls `reflow` when it opens a document; the
    /// native window measures lazily and has no `reflow`, so it scrolled nowhere at all.
    ///
    /// The leaves the request needs are measured here, one screen ahead of it so a single page of
    /// scroll is always reachable, and bounded so one wheel event can never shape a whole
    /// document (see [`Self::measure_ahead`]).
    pub fn scroll_to(&mut self, top: Fixed) {
        if top > Fixed::ZERO {
            // Best effort: a leaf that cannot be read is the frame's to report, and refusing the
            // scroll would strand the user at the top of a document they can see continues.
            let _ = self.measure_ahead(top + self.viewport + self.viewport);
        }
        let sealed = self.measured.total();
        let tail = self.tail_height().unwrap_or(Fixed::ZERO);
        self.scroll_to_within(top, sealed + tail);
    }

    /// Measures leaves forward until the index reaches `extent`, a bounded walk per call.
    ///
    /// The walk begins at the first leaf nothing has measured and carries the line the way
    /// [`Self::reflow`] does, writing each height back as it goes. `MAX_SCROLL_MEASURE_LEAVES`
    /// bounds one request: a scroll that arrives with a document of tiny leaves — a page of a
    /// four-thousand-leaf file — measures the leaves it needs and leaves the rest to the next
    /// event rather than stalling the one it arrived on.
    ///
    /// A hole in the middle of the index (a leaf revealed after a jump, with the leaves between it
    /// and the scroll never framed) is filled from its own first leaf, because the carry each leaf
    /// hands on is only recoverable by walking forward from one that is measured.
    ///
    /// # Errors
    ///
    /// As [`Self::measure_leaf`]: a leaf the document could not read. What was measured before the
    /// refusal stays measured, since each height written back is complete on its own.
    fn measure_ahead(&mut self, extent: Fixed) -> Result<(), ShellError> {
        const MAX_SCROLL_MEASURE_LEAVES: usize = 16;
        let leaves = self.measured.len();
        let Some(mut gap) = (0..leaves).find(|&leaf| !self.measured.is_measured(leaf)) else {
            return Ok(());
        };
        let mut carried = if gap == 0 {
            Carry::default()
        } else {
            // The index stores the carry a leaf is measured **with**, not the one it hands on —
            // the difference is the cluster tail it looked past its own end to place (AUDIT D-25)
            // — so the leaf before the hole is measured again to recover it, as `measure_through`
            // does.
            let inherited = self.measured.carry(gap - 1);
            self.measure_leaf((gap - 1) as u32, inherited)?.1
        };
        let mut measured = 0;
        while gap < leaves && self.measured.total() < extent && measured < MAX_SCROLL_MEASURE_LEAVES
        {
            let (height, next) = self.measure_leaf(gap as u32, carried)?;
            self.measured.set(gap, height, carried);
            carried = next;
            gap += 1;
            measured += 1;
        }
        Ok(())
    }

    /// Sets the scroll position, clamped so `top` can be reached even when the index is short.
    ///
    /// `measured.total()` is the document's height only while every leaf has been measured. A
    /// tail leaf is pushed by `sync_measured` with no height and measured by the frame that draws
    /// it, so between a keystroke and that frame the total is **short by the leaf the user is
    /// typing into** — and clamping to it makes the reveal a no-op exactly when the caret is in
    /// that leaf (D-58). `known` is the furthest document position the caller has evidence for;
    /// the clamp is against whichever is larger.
    fn scroll_to_within(&mut self, top: Fixed, known: Fixed) {
        let document = self.measured.total().max(known);
        let max = document.sixtyfourths() - self.viewport.sixtyfourths();
        let max = if max < 0 {
            Fixed::ZERO
        } else {
            Fixed::from_64ths(max)
        };
        self.scroll = if top < Fixed::ZERO {
            Fixed::ZERO
        } else if top > max {
            max
        } else {
            top
        };
    }

    /// Scrolls by `delta` logical units, clamped like [`Self::scroll_to`].
    pub fn scroll_by(&mut self, delta: Fixed) {
        self.scroll_to(self.scroll + delta);
    }

    /// Reports the window's new size.
    ///
    /// A different **width** is a different geometry: every measured height described the old wrap,
    /// so the index is emptied and the scroll position goes with it — there is nothing to scroll to
    /// until something has been measured. A different height alone measures nothing new.
    pub fn resize(&mut self, width: Fixed, viewport: Fixed) {
        if width != self.width {
            // Every measured height and every carried line offset described the old wrap.
            let leaves = self.typing.spine().slab_count() as usize;
            self.measured = Measured::new(leaves);
            self.len_synced = self.typing.spine().len();
            // The open tail's height described the old wrap as much as the index did.
            self.tail = None;
            self.scroll = Fixed::ZERO;
        }
        self.width = width;
        self.viewport = viewport;
        // The maximum scroll is a function of the viewport, not of the document: a taller window
        // can leave the current position past the end, showing the document's last line at the top
        // of an empty screen. `scroll_to` is the one place that clamp lives, so it is asked again.
        self.scroll_to(self.scroll);
    }

    /// Types `text` at the caret, replacing the selection first if there is one.
    ///
    /// # Errors
    ///
    /// As [`Typing::insert`], or a read that the loop needed to place the caret afterwards.
    pub fn type_text(&mut self, text: &str) -> Result<(), ShellError> {
        if text.is_empty() {
            return Ok(());
        }
        if !self.selection.is_empty() {
            self.delete_selection()?;
        }
        self.typing.insert(text.as_bytes())?;
        self.selection = Selection::caret(self.typing.caret());
        Ok(())
    }

    /// Discards cached leaf heights when a deletion, undo, or redo swaps the spine root, even when
    /// the leaf count happens to stay the same (for example, trimming the tail of a single leaf).
    /// In-buffer edits keep the same [`holonomy_text::Spine`] `Arc`, so they remain O(1).
    fn invalidate_after_cut_or_restore(&mut self, before: &holonomy_text::Spine) {
        if !self.typing.spine().ptr_eq(before) {
            let leaves = self.typing.spine().slab_count() as usize;
            self.measured = Measured::new(leaves);
            self.len_synced = self.typing.spine().len();
            self.tail = None;
            if self.typing.document_len() == 0 {
                self.scroll = Fixed::ZERO;
            }
        }
    }

    /// Deletes the selection, reporting whether there was one.
    ///
    /// # Errors
    ///
    /// As [`Typing::delete`].
    pub fn delete_selection(&mut self) -> Result<bool, ShellError> {
        let (start, end) = self.selection.normalised();
        if start >= end {
            return Ok(false);
        }
        let before = self.typing.spine().clone();
        self.typing.delete(start, end)?;
        self.invalidate_after_cut_or_restore(&before);
        self.selection = Selection::caret(start);
        Ok(true)
    }

    /// Deletes the grapheme cluster before the caret — what a backspace key means.
    ///
    /// Inside the open buffer this is one in-place edit; across sealed text it is a cut, and the
    /// bytes stay in the world-line (OQ-14). Either way the **cluster** is what goes, not a byte:
    /// `e` + U+0301 leaves together, because the caret can only have been after both.
    ///
    /// # Errors
    ///
    /// A read of the leaf the caret is in, or a cut the geometry refuses.
    pub fn backspace(&mut self) -> Result<bool, ShellError> {
        if !self.selection.is_empty() {
            return self.delete_selection();
        }
        let caret = self.typing.caret();
        let Some(start) = self.cluster_before(caret)? else {
            return Ok(false);
        };
        let before = self.typing.spine().clone();
        self.typing.delete(start, caret)?;
        self.invalidate_after_cut_or_restore(&before);
        self.selection = Selection::caret(start);
        Ok(true)
    }

    /// Deletes the grapheme cluster after the caret — what a delete key means.
    ///
    /// # Errors
    ///
    /// A read of the leaf the caret is in, or a cut the geometry refuses.
    pub fn delete_forward(&mut self) -> Result<bool, ShellError> {
        if !self.selection.is_empty() {
            return self.delete_selection();
        }
        let caret = self.typing.caret();
        let Some(end) = self.cluster_after(caret)? else {
            return Ok(false);
        };
        let before = self.typing.spine().clone();
        self.typing.delete(caret, end)?;
        self.invalidate_after_cut_or_restore(&before);
        self.selection = Selection::caret(caret);
        Ok(true)
    }

    /// Seals whatever is open, so the document's geometry is final.
    ///
    /// A window would call this on an idle pause; a session that has been typed into and never
    /// sealed has no segment in the world-line, and nothing a reader can fault in.
    ///
    /// # Errors
    ///
    /// As [`Typing::flush`]: a refused append leaves the text in the buffer.
    pub fn flush(&mut self) -> Result<(), ShellError> {
        self.typing.flush()?;
        Ok(())
    }

    /// Selects everything.
    pub fn select_all(&mut self) {
        self.selection = Selection::new(0, self.typing.document_len());
    }

    /// Puts the caret where a click landed, dropping the selection, and reports the caret.
    ///
    /// The point is in **device** space and is resolved by the view transform — the same one paint
    /// uses — so a click can never land on a boundary the frame did not draw.
    ///
    /// # Errors
    ///
    /// A frame the document refused to read.
    pub fn click(&mut self, point: Point) -> Result<Option<Caret>, ShellError> {
        let caret = self.hit_test(point)?;
        let Some(caret) = caret else {
            return Ok(None);
        };
        self.move_caret(caret.byte)?;
        self.selection = Selection::caret(caret.byte);
        Ok(Some(caret))
    }

    /// Extends the selection to where a drag landed, keeping the anchor where it was.
    ///
    /// # Errors
    ///
    /// As [`Self::click`].
    pub fn drag_to(&mut self, point: Point) -> Result<Option<Caret>, ShellError> {
        let caret = self.hit_test(point)?;
        let Some(caret) = caret else {
            return Ok(None);
        };
        let anchor = self.selection.anchor();
        self.move_caret(caret.byte)?;
        self.selection = Selection::new(anchor, caret.byte).clamped(self.typing.document_len());
        Ok(Some(caret))
    }

    /// Closes the current undo step, so the next edit is a step of its own.
    ///
    /// Undo in this system is a stack of **marks**, not of keystrokes: `Typing` records a step when
    /// a caller marks, and returns to the last mark when it undoes. A window therefore marks at the
    /// start of a typing burst — consecutive keystrokes become one undo — and a headless caller
    /// that wants every edit to be its own step marks before each one. Nothing in the loop marks
    /// on its own; see AUDIT D-40 for what that cost when the keymap first used it.
    pub fn mark(&mut self) {
        self.typing.mark();
    }

    /// Undoes the last action, reporting whether there was one.
    ///
    /// # Errors
    ///
    /// As [`Typing::undo`].
    pub fn undo(&mut self) -> Result<bool, ShellError> {
        let before = self.typing.spine().clone();
        let undone = self.typing.undo()?;
        if undone {
            self.invalidate_after_cut_or_restore(&before);
            self.selection = Selection::caret(self.typing.caret());
        }
        Ok(undone)
    }

    /// Re-applies what undo took back, reporting whether there was anything.
    ///
    /// # Errors
    ///
    /// As [`Typing::redo`].
    pub fn redo(&mut self) -> Result<bool, ShellError> {
        let before = self.typing.spine().clone();
        let redone = self.typing.redo()?;
        if redone {
            self.invalidate_after_cut_or_restore(&before);
            self.selection = Selection::caret(self.typing.caret());
        }
        Ok(redone)
    }

    /// Scrolls the smallest amount that brings the caret into the viewport, reporting whether it
    /// moved.
    ///
    /// This is a policy, and the smallest one that is honest: a window would call it after every
    /// intent, and a caret off screen is the one scroll the loop must not leave to the user.
    ///
    /// It asks the **document** where the caret is drawn, not the frame. A frame holds the caret
    /// only when it is already on screen — which is exactly the case a scroll is not needed for —
    /// and its caret top is measured from the frame's first line, not from the document's top. Both
    /// mistakes look like a working reveal until the caret is one line above the scroll position or
    /// far below it: the first scrolls to the document's top to show something already visible, the
    /// second does nothing at all.
    ///
    /// # Errors
    ///
    /// A leaf the document could not read, with the same reasons as [`Self::frame`].
    pub fn reveal_caret(&mut self) -> Result<bool, ShellError> {
        let before = self.scroll;
        let Some((top, height)) = self.caret_place()? else {
            return Ok(false);
        };
        let bottom = top + height;
        // D-58: the caret's own line box is evidence the index may not have yet — the leaf holding
        // a just-typed byte is unmeasured until a frame draws it — so the clamp is told the extent
        // the caret establishes rather than trusting a total that is short by exactly that leaf.
        if top < self.scroll {
            self.scroll_to_within(top, bottom);
        } else if bottom > self.scroll + self.viewport {
            self.scroll_to_within(bottom - self.viewport, bottom);
        }
        Ok(self.scroll != before)
    }

    /// Moves the caret, extending the selection when `extend` is set.
    ///
    /// Left and right step one **cluster** through the document — the same clusters backspace and
    /// delete cut — so a mark or a joiner is one move, not two. Word-left and word-right jump
    /// across contiguous word or punctuation tokens across bounded leaf slices. Up, down, line
    /// start and line end ask the frame's own geometry where the target is: the point is built from
    /// the caret's own line box and handed to the same hit test a click goes through, which is what
    /// keeps a keyboard caret on boundaries the renderer actually drew.
    ///
    /// Reports whether the caret moved; a left at the document's start moves nothing.
    ///
    /// # Errors
    ///
    /// Whatever the frame or the document refuses to read.
    pub fn move_caret_to(&mut self, to: Move, extend: bool) -> Result<bool, ShellError> {
        let caret = self.typing.caret();
        let target = match to {
            Move::Left => self.cluster_before(caret)?.unwrap_or(0),
            Move::Right => self
                .cluster_after(caret)?
                .unwrap_or_else(|| self.typing.document_len()),
            Move::WordLeft => self.word_before(caret)?,
            Move::WordRight => self.word_after(caret)?,
            Move::DocumentStart => 0,
            Move::DocumentEnd => self.typing.document_len(),
            Move::Up | Move::Down | Move::LineStart | Move::LineEnd => {
                let Some(point) = self.geometry_point(to)? else {
                    return Ok(false);
                };
                let Some(caret) = self.hit_test(point)? else {
                    return Ok(false);
                };
                caret.byte
            }
        };
        let before = self.typing.caret();
        self.place_caret(target, extend)?;
        Ok(self.typing.caret() != before)
    }

    /// Deletes the word before the caret, or the selection if non-empty (`Ctrl+Backspace`).
    ///
    /// # Errors
    ///
    /// A read of the leaves around the caret, or a cut the geometry refuses.
    pub fn delete_word_before(&mut self) -> Result<bool, ShellError> {
        if !self.selection.is_empty() {
            return self.delete_selection();
        }
        let caret = self.typing.caret();
        let start = self.word_before(caret)?;
        if start >= caret {
            return Ok(false);
        }
        let before = self.typing.spine().clone();
        self.typing.delete(start, caret)?;
        self.invalidate_after_cut_or_restore(&before);
        self.selection = Selection::caret(start);
        Ok(true)
    }

    /// Deletes the word after the caret, or the selection if non-empty (`Ctrl+Delete`).
    ///
    /// # Errors
    ///
    /// A read of the leaves around the caret, or a cut the geometry refuses.
    pub fn delete_word_after(&mut self) -> Result<bool, ShellError> {
        if !self.selection.is_empty() {
            return self.delete_selection();
        }
        let caret = self.typing.caret();
        let end = self.word_after(caret)?;
        if end <= caret {
            return Ok(false);
        }
        let before = self.typing.spine().clone();
        self.typing.delete(caret, end)?;
        self.invalidate_after_cut_or_restore(&before);
        self.selection = Selection::caret(caret);
        Ok(true)
    }

    /// Selects the word (or whitespace/cluster token) under `point` (double-click, `L-8`).
    ///
    /// # Errors
    ///
    /// A frame or bounded leaf read the document refused.
    pub fn select_word_at(&mut self, point: Point) -> Result<bool, ShellError> {
        let Some(caret) = self.hit_test(point)? else {
            return Ok(false);
        };
        let (lo, hi) = self.word_bounds_at(caret.byte)?;
        self.move_caret(hi)?;
        self.selection = Selection::new(lo, hi);
        Ok(true)
    }

    /// Selects the visual line under `point` using the frame's own `Layout` lines (triple-click).
    ///
    /// # Errors
    ///
    /// A frame the document refused to read.
    pub fn select_visual_line_at(&mut self, point: Point) -> Result<bool, ShellError> {
        let Some(caret) = self.hit_test(point)? else {
            return Ok(false);
        };
        let range = {
            let frame = self.frame()?;
            let mut matched: Option<(u64, u64)> = None;
            for line in frame.layout().lines() {
                if caret.byte >= line.start_byte() && caret.byte <= line.end_byte() {
                    let is_same_top = (line.top() - caret.top).sixtyfourths().abs() <= 1;
                    matched = Some((line.start_byte(), line.end_byte()));
                    if is_same_top {
                        break;
                    }
                }
            }
            matched
        };
        let Some((lo, hi)) = range else {
            return Ok(false);
        };
        self.move_caret(hi)?;
        self.selection = Selection::new(lo, hi);
        Ok(true)
    }

    /// Selects the newline-delimited paragraph under `point` across bounded leaves (quad-click).
    ///
    /// # Errors
    ///
    /// A frame or bounded leaf read the document refused.
    pub fn select_paragraph_at(&mut self, point: Point) -> Result<bool, ShellError> {
        let Some(caret) = self.hit_test(point)? else {
            return Ok(false);
        };
        let (lo, hi) = self.paragraph_bounds_at(caret.byte)?;
        self.move_caret(hi)?;
        self.selection = Selection::new(lo, hi);
        Ok(true)
    }

    fn classify_cluster(start: u64, cluster: &str) -> ClusterMeta {
        ClusterMeta {
            start,
            end: start + cluster.len() as u64,
            is_word: cluster
                .chars()
                .next()
                .is_some_and(|c| c.is_alphanumeric() || c == '_'),
            is_space: cluster.chars().all(char::is_whitespace),
            is_newline: matches!(cluster, "\n" | "\r" | "\r\n"),
        }
    }

    fn collect_clusters_before(
        &mut self,
        at: u64,
        max_bytes: u64,
    ) -> Result<Vec<ClusterMeta>, ShellError> {
        if at == 0 {
            return Ok(Vec::new());
        }
        let mut ranges: Vec<(u64, u64)> = Vec::new();
        if let Some(mut leaf) = self.leaf_of(at - 1) {
            let mut collected = 0u64;
            let mut cursor_end = at;
            for _ in 0..8 {
                let Some((leaf_start, _)) = self.leaf_bounds(leaf) else {
                    break;
                };
                if leaf_start < cursor_end {
                    ranges.push((leaf_start, cursor_end));
                    collected = collected.saturating_add(cursor_end - leaf_start);
                    cursor_end = leaf_start;
                }
                if leaf == 0 || collected >= max_bytes {
                    break;
                }
                leaf -= 1;
            }
        } else {
            let guess = at.saturating_sub(max_bytes);
            for shift in 0..4u64 {
                let candidate = guess.saturating_add(shift);
                if candidate >= at {
                    break;
                }
                if self.read(candidate, at).is_ok() {
                    ranges.push((candidate, at));
                    break;
                }
            }
        }
        let mut out: Vec<ClusterMeta> = Vec::new();
        let mut carry = ClusterContext::START;
        for &(from, to) in ranges.iter().rev() {
            let read = self.read(from, to)?;
            let slice = read.text();
            let mut clusters = Clusters::continuing(slice, carry);
            let mut first = true;
            for (rel, c) in clusters.by_ref() {
                let abs_start = from + rel as u64;
                if first && rel == 0 && !out.is_empty() {
                    if let Some(ch) = c.chars().next() {
                        if carry.joins(ch) {
                            if let Some(prev) = out.last_mut() {
                                prev.end = abs_start + c.len() as u64;
                                first = false;
                                continue;
                            }
                        }
                    }
                }
                first = false;
                out.push(Self::classify_cluster(abs_start, c));
            }
            carry = clusters.carry();
        }
        Ok(out)
    }

    fn collect_clusters_after(
        &mut self,
        at: u64,
        max_bytes: u64,
    ) -> Result<Vec<ClusterMeta>, ShellError> {
        let doc_len = self.typing.document_len();
        if at >= doc_len {
            return Ok(Vec::new());
        }
        let Some(mut leaf) = self.leaf_of(at) else {
            let end_guess = at.saturating_add(max_bytes).min(doc_len);
            for shrink in 0..4u64 {
                let candidate = end_guess.saturating_sub(shrink);
                if candidate <= at {
                    break;
                }
                if let Ok(read) = self.read(at, candidate) {
                    return Ok(Clusters::continuing(read.text(), ClusterContext::START)
                        .map(|(rel, c)| Self::classify_cluster(at + rel as u64, c))
                        .collect());
                }
            }
            return Ok(Vec::new());
        };
        let mut out: Vec<ClusterMeta> = Vec::new();
        let mut collected = 0u64;
        let mut cursor = at;
        let mut carry = ClusterContext::START;
        let leaf_count = self.typing.spine().slab_count() as usize;
        for _ in 0..8 {
            if leaf >= leaf_count {
                break;
            }
            let Some((_, leaf_end)) = self.leaf_bounds(leaf) else {
                break;
            };
            let end = leaf_end.min(doc_len);
            if cursor < end {
                let read = self.read(cursor, end)?;
                let slice = read.text();
                let mut clusters = Clusters::continuing(slice, carry);
                let mut first = true;
                for (rel, c) in clusters.by_ref() {
                    let abs_start = cursor + rel as u64;
                    if first && rel == 0 && !out.is_empty() {
                        if let Some(ch) = c.chars().next() {
                            if carry.joins(ch) {
                                if let Some(prev) = out.last_mut() {
                                    prev.end = abs_start + c.len() as u64;
                                    first = false;
                                    continue;
                                }
                            }
                        }
                    }
                    first = false;
                    out.push(Self::classify_cluster(abs_start, c));
                }
                carry = clusters.carry();
                collected = collected.saturating_add(end - cursor);
                cursor = end;
            }
            if cursor >= doc_len || collected >= max_bytes {
                break;
            }
            leaf += 1;
        }
        Ok(out)
    }

    fn word_before(&mut self, at: u64) -> Result<u64, ShellError> {
        if at == 0 {
            return Ok(0);
        }
        let items = self.collect_clusters_before(at, 16 * 1024)?;
        let mut idx = items.len();
        while idx > 0 && items[idx - 1].is_space {
            idx -= 1;
        }
        if idx == 0 {
            return Ok(items.first().map_or(0, |c| c.start));
        }
        let want_word = items[idx - 1].is_word;
        while idx > 0 && !items[idx - 1].is_space && items[idx - 1].is_word == want_word {
            idx -= 1;
        }
        Ok(items.get(idx).map_or(0, |c| c.start))
    }

    fn word_after(&mut self, at: u64) -> Result<u64, ShellError> {
        let doc_len = self.typing.document_len();
        if at >= doc_len {
            return Ok(doc_len);
        }
        let items = self.collect_clusters_after(at, 16 * 1024)?;
        if items.is_empty() {
            return Ok(doc_len);
        }
        let mut idx = 0usize;
        while idx < items.len() && items[idx].is_space {
            idx += 1;
        }
        if idx >= items.len() {
            return Ok(items[items.len() - 1].end);
        }
        let want_word = items[idx].is_word;
        while idx < items.len() && !items[idx].is_space && items[idx].is_word == want_word {
            idx += 1;
        }
        Ok(items
            .get(idx)
            .map_or_else(|| items[items.len() - 1].end, |c| c.start))
    }

    fn word_bounds_at(&mut self, at: u64) -> Result<(u64, u64), ShellError> {
        let doc_len = self.typing.document_len();
        if doc_len == 0 {
            return Ok((0, 0));
        }
        let before = self.collect_clusters_before(at, 8 * 1024)?;
        let after = self.collect_clusters_after(at, 8 * 1024)?;
        let target_is_word = after
            .first()
            .map(|c| c.is_word)
            .or_else(|| before.last().map(|c| c.is_word))
            .unwrap_or(false);
        let target_is_space = after.first().is_some_and(|c| c.is_space && !c.is_newline);
        let matches = |c: &ClusterMeta| {
            (target_is_word && c.is_word) || (target_is_space && c.is_space && !c.is_newline)
        };

        let mut lo = at;
        for c in before.iter().rev() {
            if matches(c) {
                lo = c.start;
            } else {
                break;
            }
        }
        let mut hi = at;
        for c in &after {
            if matches(c) {
                hi = c.end;
            } else {
                break;
            }
        }
        if lo == hi {
            if let Some(c) = after.first() {
                return Ok((c.start, c.end));
            }
            if let Some(c) = before.last() {
                return Ok((c.start, c.end));
            }
        }
        Ok((lo, hi))
    }

    fn paragraph_bounds_at(&mut self, at: u64) -> Result<(u64, u64), ShellError> {
        let doc_len = self.typing.document_len();
        if doc_len == 0 {
            return Ok((0, 0));
        }
        let before = self.collect_clusters_before(at, 32 * 1024)?;
        let after = self.collect_clusters_after(at, 32 * 1024)?;
        let mut lo = before.first().map_or(0, |c| c.start);
        for c in before.iter().rev() {
            if c.is_newline {
                lo = c.end;
                break;
            }
        }
        let mut hi = after.last().map_or(at, |c| c.end);
        for c in &after {
            if c.is_newline {
                hi = c.start;
                break;
            }
        }
        Ok((lo, hi.max(lo)))
    }

    /// The device point a geometry move asks about, with the caret brought on screen first.
    fn geometry_point(&mut self, to: Move) -> Result<Option<Point>, ShellError> {
        let view = self.view;
        for attempt in 0..2 {
            let point = {
                let frame = self.frame()?;
                frame.caret().map(|caret| {
                    let y = caret.top + Fixed::ONE;
                    let point = match to {
                        Move::Up => Point::new(caret.x, caret.top - Fixed::ONE),
                        Move::Down => Point::new(caret.x, caret.top + caret.height + Fixed::ONE),
                        Move::LineStart => Point::new(Fixed::ZERO, y),
                        _ => {
                            let past = frame.layout().width() + frame.layout().width();
                            Point::new(caret.x + past, y)
                        }
                    };
                    Point::new(view.to_device(point.x), view.to_device(point.y))
                })
            };
            if point.is_some() {
                return Ok(point);
            }
            if attempt == 0 {
                self.reveal_caret()?;
            }
        }
        Ok(None)
    }

    /// Puts the caret at `at`, keeping or moving the selection's anchor.
    fn place_caret(&mut self, at: u64, extend: bool) -> Result<(), ShellError> {
        let anchor = self.selection.anchor();
        let at = at.min(self.typing.document_len());
        self.move_caret(at)?;
        self.selection = if extend {
            Selection::new(anchor, at).clamped(self.typing.document_len())
        } else {
            Selection::caret(at)
        };
        Ok(())
    }

    /// The caret's line box in **document** coordinates, whether or not it is on screen.
    ///
    /// The leaf the caret falls in is laid out from the carry its predecessor handed it — the same
    /// state [`Self::reflow`] carried — so the caret's y is the document's y. A caret at a soft
    /// wrap belongs to two lines at once; this answers with the line the caret starts on, which is
    /// the line a paint of the same byte would choose, and falls back to the previous cluster's
    /// leaf only when the caret's own leaf does not draw it.
    fn caret_place(&mut self) -> Result<Option<(Fixed, Fixed)>, ShellError> {
        // The index is brought in step with the spine **here**, not only in `frame`. This reads
        // `measured.heights.prefix(leaf)` with a leaf number that comes from the spine, and between
        // a keystroke and the frame that follows it the two disagree by design: a seal or an append
        // changed `slab_count` and nothing has measured the new leaf yet. `frame` calls this on its
        // own way in, so it always ran after a sync — until the keystroke path called a reveal
        // first (D-53), and then the prefix was asked for a leaf past the end of the model.
        self.sync_measured();
        let caret_at = self.typing.caret();
        for probe in [caret_at, caret_at.saturating_sub(1)] {
            let Some(leaf) = self.leaf_of(probe) else {
                continue;
            };
            // D-53/D-58: the y below is a **prefix of measured heights**, so a leaf the index has
            // not reached reads as zero and the caret's line is reported far higher than it is.
            // Typing a screenful past a frame leaves exactly that hole: `sync_measured` pushes one
            // zero-height leaf per seal, and nothing measures them until a frame draws them. The
            // reveal then scrolled to a fraction of the caret's line and the caret went off screen,
            // which is the failure D-53 is about. Measuring the gap is the cost of knowing where
            // the caret is; it is the same one-leaf-at-a-time walk `reflow` and `bootstrap` do.
            self.measure_through(leaf)?;
            let Some((start, end)) = self.leaf_bounds(leaf) else {
                continue;
            };
            let carried = self.carry_of(leaf)?;
            let read = self.read(start, end)?;
            let (text, from) = leaf_text(read.text(), start, carried);
            let runs = self.styled_runs_for(from, text.len());
            let layout = layout_styled_in_paragraph(
                StyledText::new(text, &runs),
                from,
                carried.x,
                carried.cluster,
                carried.paragraph,
                self.width,
                &self.shaper,
            );
            let base = if carried.x.is_zero() {
                Fixed::ZERO
            } else {
                layout
                    .lines()
                    .first()
                    .map_or(Fixed::ZERO, |line| line.height())
            };
            if let Some(caret) = layout.paint_point(caret_at) {
                return Ok(Some((
                    self.measured.heights.prefix(leaf) + (caret.top - base),
                    caret.height,
                )));
            }
        }
        Ok(None)
    }

    /// The carry `leaf` is measured from.
    ///
    /// D-57: a leaf the frame has not measured has no carry of its own, and `Carry::default()`
    /// says "this leaf begins a line" — true only when it really does. A tail leaf pushed by
    /// `sync_measured` is in exactly that state until the next frame measures it, so anything that
    /// asked before then laid it out from column zero: a reveal scrolled to a line the caret is not
    /// on, and a backspace could cut a `\n` away from the `\r` in front of it. The predecessor's
    /// answer is the leaf's, because that is what the carry chain means.
    fn carry_of(&mut self, leaf: usize) -> Result<Carry, ShellError> {
        let mut at = leaf;
        // The walk is bounded by the leaf count, not by the cluster limit: `Measured::push` can add
        // an arbitrarily long unmeasured run in one sync (a paste that crosses many leaves), and a
        // cap here would answer a *different* leaf's carry instead of reporting that it cannot. The
        // loop ends at leaf 0 at the latest, and `at` strictly decreases.
        while at > 0 && !self.measured.is_measured(at) {
            at -= 1;
        }
        if at == leaf {
            return Ok(self.measured.carry(leaf));
        }
        let mut carried = self.carry_after(at)?;
        // Every leaf after `at` begins where the one before it ended, and it trims nothing: the
        // carry the tail leaf would be measured with is the carry `at` ends at.
        carried.skip = 0;
        Ok(carried)
    }

    /// The open tail's height, measuring it if the open bytes have changed since the last time.
    ///
    /// Best effort: `None` when the tail cannot be read. No measurement is written on a refusal, so
    /// the next call tries again.
    fn tail_height(&mut self) -> Option<Fixed> {
        self.measure_tail().ok()?;
        self.tail.map(|tail| tail.height)
    }

    /// Measures the open tail leaf, if it has not been measured at its current length.
    ///
    /// One leaf, faulted in alone, with the carry the last sealed leaf handed on — the same walk
    /// [`Self::reflow`] makes, stopped at the leaf the spine does not have yet.
    fn measure_tail(&mut self) -> Result<(), ShellError> {
        let len = self.typing.document_len();
        if self.tail.is_some_and(|tail| tail.len == len) {
            return Ok(());
        }
        self.tail = None;
        let sealed = self.typing.spine().len();
        if len <= sealed {
            return Ok(());
        }
        // The carry the tail begins with is the one the last sealed leaf ended at, and the index
        // stores the carry a leaf was measured *with* — so that leaf is measured again, exactly as
        // `measure_through` does it.
        let leaves = self.typing.spine().slab_count();
        let carry = if leaves == 0 {
            Carry::default()
        } else {
            let inherited = self.measured.carry(leaves as usize - 1);
            self.measure_leaf(leaves - 1, inherited)?.1
        };
        // Bound outside the destructuring, not inside it: the text borrows the window, and a
        // `let` in the block would drop the window while the text still pointed into it.
        let read = self.read(sealed, len)?;
        let (text, from) = leaf_text(read.text(), sealed, carry);
        let runs = self.styled_runs_for(from, text.len());
        let layout = layout_styled_in_paragraph(
            StyledText::new(text, &runs),
            from,
            carry.x,
            carry.cluster,
            carry.paragraph,
            self.width,
            &self.shaper,
        );
        let mut height = Fixed::ZERO;
        for (index, line) in layout.lines().iter().enumerate() {
            // The first line is the tail of a line that began in the sealed text: it was charged
            // there, and it is not a line of this leaf.
            if index == 0 && !carry.x.is_zero() {
                continue;
            }
            height += line.height();
        }
        self.tail = Some(Tail { len, height });
        Ok(())
    }

    /// Measures every unmeasured leaf up to and including `leaf`, so its prefix height is exact.
    ///
    /// The index is a prefix of measured leaves and a tail of zero-height placeholders, which is
    /// fine for a frame — it measures what it draws — and not fine for anything that asks where a
    /// leaf *is*, because a zero height understates every position after it. The walk starts at the
    /// first leaf of the unmeasured run, carries the line the way [`Self::reflow`] does, and writes
    /// each measurement back, so the next question about the same leaf costs nothing.
    ///
    /// One leaf is faulted in at a time, like every other measurement in this file.
    fn measure_through(&mut self, leaf: usize) -> Result<(), ShellError> {
        const MAX_CONTIGUOUS_MEASURE_LEAVES: usize = 16;
        const MAX_TAIL_FILL_LEAVES: usize = 64;

        if self.measured.is_measured(leaf) {
            return Ok(());
        }
        // The run of unmeasured leaves ending at `leaf`: `from` is its first member, because
        // `from - 1` is measured or does not exist.
        let mut from = leaf;
        while from > 0 && !self.measured.is_measured(from - 1) {
            from -= 1;
        }
        if leaf - from < MAX_CONTIGUOUS_MEASURE_LEAVES {
            let mut carried = if from == 0 {
                Carry::default()
            } else {
                // The leaf before the run is re-measured to recover the carry it hands on. The
                // index stores the carry a leaf is measured **with**, not the one it ends at, and
                // the difference is the cluster tail it looked past its own end to place (AUDIT
                // D-25) — which `carry_after` sets to zero. Guessing there would write a height
                // off by one advance into the index, where `is_measured` then makes it permanent.
                let inherited = self.measured.carry(from - 1);
                let (_, next) = self.measure_leaf((from - 1) as u32, inherited)?;
                next
            };
            for index in from..=leaf {
                let (height, next) = self.measure_leaf(index as u32, carried)?;
                self.measured.set(index, height, carried);
                carried = next;
            }
            return Ok(());
        }

        // Long jump into unmeasured space (such as `Ctrl+End` on a 30M-word document): anchor a
        // bounded viewport-sized suffix ending at `leaf` (`O(viewport)` leaves, never `O(N)`
        // whole-document shaping). `HeightModel::leaf_at` skips zero-height unmeasured leaves.
        let avail = leaf - from + 1;
        let max_span = MAX_TAIL_FILL_LEAVES.min(avail);
        let mut span = 2usize.min(max_span);
        loop {
            let anchor = leaf + 1 - span;
            let mut carried = if anchor == from && from > 0 {
                let inherited = self.measured.carry(from - 1);
                self.measure_leaf((from - 1) as u32, inherited)?.1
            } else {
                Carry::default()
            };
            let mut tail_height = Fixed::ZERO;
            for index in anchor..=leaf {
                let (height, next) = self.measure_leaf(index as u32, carried)?;
                self.measured.set(index, height, carried);
                tail_height += height;
                carried = next;
            }
            if tail_height >= self.viewport || span >= max_span {
                break;
            }
            span = (span * 2).min(max_span);
        }
        Ok(())
    }

    /// The carry `leaf` ended at: the state the leaf after it is measured from.
    ///
    /// Measured from the leaf's own carry and its text, because the index stores where a leaf
    /// *begins*, not where it ends — and a reveal on an unmeasured tail leaf needs the latter
    /// (D-57). The answer is this leaf's own carry when the text is empty (nothing here moved the
    /// line), and a fresh line when the text broke one (a break always starts the next).
    fn carry_after(&mut self, leaf: usize) -> Result<Carry, ShellError> {
        let Some((start, end)) = self.leaf_bounds(leaf) else {
            return Ok(Carry::default());
        };
        let carried = self.measured.carry(leaf);
        let read = self.read(start, end)?;
        let (text, from) = leaf_text(read.text(), start, carried);
        if text.is_empty() {
            return Ok(Carry {
                x: carried.x,
                after_cr: false,
                cluster: carried.cluster,
                paragraph: carried.paragraph,
                skip: 0,
            });
        }
        let runs = self.styled_runs_for(from, text.len());
        let layout = layout_styled_in_paragraph(
            StyledText::new(text, &runs),
            start,
            carried.x,
            carried.cluster,
            carried.paragraph,
            self.width,
            &self.shaper,
        );
        let broken = text.ends_with('\n') || text.ends_with('\r');
        Ok(Carry {
            x: match layout.lines().last() {
                Some(line) if !broken => line.carry_x(),
                _ => Fixed::ZERO,
            },
            after_cr: text.ends_with('\r'),
            cluster: layout.carry(),
            paragraph: layout.paragraph_carry(),
            // The tail a leaf places for the next one is the look it took past its own end; a
            // reveal has no such look, so the next leaf trims nothing.
            skip: 0,
        })
    }

    /// The leaf whose bytes contain `at`, or the last leaf when `at` is the document's end.
    ///
    /// Leaves are contiguous and ordered, so this is a binary search over the spine, not a scan:
    /// a reveal on a four-thousand-leaf document must not cost a walk of it.
    fn leaf_of(&self, at: u64) -> Option<usize> {
        let count = self.typing.spine().slab_count();
        if count == 0 {
            return None;
        }
        let draft = self.typing.draft();
        let mut low = 0u32;
        let mut high = count;
        while low < high {
            let mid = low + (high - low) / 2;
            match self.typing.spine().slab_span(mid) {
                // `at` is a **live** offset, and a leaf's live extent is the draft's answer, not
                // the slab's: an open leaf holding more bytes than it registered moves every leaf
                // after it, and one holding fewer pulls them left (D-51). Comparing a live offset
                // with sealed geometry sent a caret in the open leaf to the wrong leaf, so
                // `reveal_caret` looked for it in a line that did not hold it.
                Some(span) => {
                    if draft.live_offset(span.offset() + span.len()) <= at {
                        low = mid + 1;
                    } else {
                        high = mid;
                    }
                }
                None => break,
            }
        }
        Some((low.min(count - 1)) as usize)
    }

    /// Measures every leaf, so the whole document can be scrolled before it has been seen.
    ///
    /// Lazy measurement is enough for the screen and not enough for the scroll bar: a viewport can
    /// only be found in territory whose heights are known, and a document nobody has scrolled has
    /// one measured screen. So opening a document runs this once, and it is the one place in the
    /// loop that touches every leaf.
    ///
    /// It does not read the document. Each leaf is faulted in **alone**, laid out at the current
    /// width, and released — so the resident set never holds more than the leaf being measured plus
    /// whatever the last frame left, and the loop cannot decrypt text it is not shaping.
    ///
    /// The leaves are measured **in order, carrying the line across the boundary**: the x where the
    /// next leaf's first cluster sits, and whether the line it lands on began in an earlier leaf.
    /// That carry is the whole difference between a document's geometry and a pile of leaves:
    /// without it a paragraph split across two leaves breaks where the leaf ends, and the total
    /// grows a line per boundary. With it, a leaf's height is the height of the lines that start
    /// in it, the heights sum to the height of one continuous layout of the document, and a frame
    /// can begin at a line instead of at a leaf (AUDIT D-20).
    ///
    /// # Errors
    ///
    /// A leaf the document could not read, with the same reasons as [`Self::frame`].
    pub fn reflow(&mut self) -> Result<(), ShellError> {
        let leaves = self.typing.spine().slab_count();
        self.measured = Measured::new(leaves as usize);
        self.len_synced = self.typing.spine().len();
        self.tail = None;
        let mut carried = Carry::default();
        for leaf in 0..leaves {
            let (height, next) = self.measure_leaf(leaf, carried)?;
            self.measured.set(leaf as usize, height, carried);
            carried = next;
        }
        // D-58: the bytes in the open buffer are not in any sealed leaf, so a document that fits
        // one buffer would measure nothing at all. The tail is measured here too, which is what
        // makes "the whole document can be scrolled before it has been seen" true of it.
        self.measure_tail()?;
        Ok(())
    }

    /// Measures one leaf, given the carry its predecessor handed it.
    ///
    /// Returns the height of the lines that **start** in the leaf, and the carry to hand to the
    /// next one. This is the whole of the measurement: [`Self::reflow`] calls it for every leaf in
    /// order, and [`Self::bootstrap`] calls it until the screen is full — both hold one faulted
    /// leaf at a time, and neither hands the reader more than that.
    ///
    /// # Errors
    ///
    /// A leaf the document could not read, with the same reasons as [`Self::frame`].
    fn measure_leaf(&mut self, leaf: u32, carried: Carry) -> Result<(Fixed, Carry), ShellError> {
        let Some(span) = self.typing.spine().slab_span(leaf) else {
            return Ok((Fixed::ZERO, carried));
        };
        let (start, end) = (span.offset(), span.offset() + span.len());
        let last = leaf + 1 == self.typing.spine().slab_count();
        let read = self.read(start, end)?;
        let (text, from) = leaf_text(read.text(), start, carried);
        if text.is_empty() {
            // Either every byte of this leaf was the tail of a cluster the leaf before it placed
            // (`!carried.x.is_zero()`), or this leaf held only the `\n` completing a split `\r\n`
            // (`carried.x.is_zero()`): in the latter case, if this is the document's last leaf,
            // nobody follows to claim the trailing empty line after the break.
            let trailing = if last && carried.x.is_zero() {
                self.shaper.line_height(Style::DEFAULT)
            } else {
                Fixed::ZERO
            };
            return Ok((
                trailing,
                Carry {
                    x: carried.x,
                    after_cr: false,
                    cluster: carried.cluster,
                    paragraph: carried.paragraph,
                    skip: 0,
                },
            ));
        }
        // A leaf cut is a byte count, so this leaf can end inside a cluster — and then the
        // cluster's advance would be paid on both sides of the cut. The leaf the cluster
        // *starts* in places it whole: it looks a bounded way past its own end for the tail,
        // lays the tail out with the rest, and tells the next leaf to skip those bytes
        // (AUDIT D-25).
        let tail = self.cluster_tail(text, end, carried.cluster)?;
        let padded;
        let text = if tail.is_empty() {
            text
        } else {
            padded = format!("{text}{tail}");
            padded.as_str()
        };
        let runs = self.styled_runs_for(from, text.len());
        let layout = layout_styled_in_paragraph(
            StyledText::new(text, &runs),
            from,
            carried.x,
            carried.cluster,
            carried.paragraph,
            self.width,
            &self.shaper,
        );
        let lines = layout.lines();
        // The first line is the tail of a line that began in an earlier leaf: it was charged there,
        // and it is not a line of this one.
        let inherited = usize::from(!carried.x.is_zero());
        let mut height = Fixed::ZERO;
        for (index, line) in lines.iter().enumerate() {
            if index < inherited {
                continue;
            }
            // A line starting exactly at the leaf's end is the empty line after a trailing break:
            // it belongs to the next leaf — except at the end of the document, where nobody else
            // can claim it and the total would come up a line short.
            if line.start_byte() < end || (last && line.start_byte() == end) {
                height += line.height();
            }
        }
        let broken = text.ends_with('\n') || text.ends_with('\r');
        let next = Carry {
            x: match lines.last() {
                Some(line) if !broken => line.carry_x(),
                _ => Fixed::ZERO,
            },
            after_cr: text.ends_with('\r'),
            cluster: layout.carry(),
            paragraph: layout.paragraph_carry(),
            skip: tail.len(),
        };
        Ok((height, next))
    }

    /// Builds the frame a window would draw: read the viewport, lay it out, measure it, report it.
    ///
    /// The window **begins at a line**, not at a leaf. The height index finds the leaf a scroll
    /// position falls in, but a line can start inside a leaf — so the leaf is laid out from the
    /// carry its predecessor handed it, and the frame starts at the byte where the position's line
    /// begins. A screen that began at a leaf boundary instead would re-wrap the paragraph from a
    /// point the document never breaks at, and every cluster below it would be drawn somewhere the
    /// document does not put it.
    ///
    /// # Errors
    ///
    /// A window the document could not read — a source the register does not know, a refused
    /// fault-in, or an edge inside a character (OQ-15).
    pub fn frame(&mut self) -> Result<Frame<'_>, ShellError> {
        self.sync_measured();
        self.measured.heights.reset_reads();
        let (start, mut end, leaves, mut provisional) = self.choose_window()?;
        // The open tail is live document. A window that stopped at the sealed spine's end would
        // show nothing of what the user is typing — the bytes are in the draft, one leaf past the
        // last sealed one (AUDIT D-41) — so a window that reaches the sealed end reaches the
        // document's end instead, and the frame is provisional because the leaf holding that tail
        // has no measured height yet.
        let sealed = self.typing.spine().len();
        let document_end = self.typing.document_len();
        if end == sealed && document_end > sealed {
            end = document_end;
            provisional = true;
        }

        let first = if start < document_end {
            self.leaf_of(start).unwrap_or_else(|| leaves.first())
        } else {
            leaves.first()
        };
        let (head_carry, start_cluster, start_paragraph) = self.window_opening(first, start)?;

        // The window ends at a leaf, and a leaf cut is a byte count, so the window can end inside
        // a cluster. A frame draws *and* hit tests, so it has to end where the document has a
        // position: the cluster's tail comes with the window and is painted with it, and the eye
        // is never asked to offer a boundary the document does not have (AUDIT D-26, OQ-19). A
        // cluster longer than the leaf after the cut cannot be finished here; that bound is
        // `legal_caret`'s, and D-25's residual.
        let look = self.leaf_range(end).map_or(end, |(_, next_end)| next_end);
        let read = self.read(start, look)?;
        self.set_window(read);
        let full: &str = self.window.as_ref().map_or("", |text| text.text());
        let cut = usize::try_from(end.saturating_sub(start)).unwrap_or(0);
        let end = end + tail_bytes(full, cut, start_cluster) as u64;
        let len = usize::try_from(end.saturating_sub(start)).unwrap_or(0);
        let runs = self.styled_runs_for(start, len);
        let full: &str = self.window.as_ref().map_or("", |text| text.text());
        let text: &str = full.get(..len).unwrap_or(full);
        let layout = layout_styled_in_paragraph(
            StyledText::new(text, &runs),
            start,
            Fixed::ZERO,
            start_cluster,
            start_paragraph,
            self.width,
            &self.shaper,
        );

        let spans = self
            .typing
            .draft()
            .spans_in(self.typing.spine(), start, end);
        // A window that begins mid-leaf is handed that leaf **clipped**: `spans_in` returns the
        // overlapping slice, so the head span's offset is the window's own start rather than the
        // leaf's. Its carries describe a layout that begins in the middle of the leaf, so they say
        // nothing about the leaf, and writing them back overwrites the carry the leaf was measured
        // with: the next frame then lays the leaf out from x = 0, its first line starts at its own
        // first byte, and the screen's top line moves for a scroll offset that did not (AUDIT
        // D-39). Only a head that begins on the leaf's own first byte is written back; its heights
        // still are, because the lines it holds start inside it wherever the window began.
        let head_whole = self
            .typing
            .draft()
            .locate(self.typing.spine(), start)
            .is_some_and(|hit| hit.within() == 0);
        let tail_whole = end >= document_end
            || self
                .typing
                .draft()
                .locate(self.typing.spine(), end)
                .is_some_and(|hit| hit.within() == 0);
        let bounds = WindowBounds {
            start,
            end,
            document_end,
            head_whole,
            tail_whole,
            head_carry,
            start_cluster,
            start_paragraph,
        };
        let measured = measure_window(&layout, text, &spans, bounds);
        for (index, height, carry) in measured {
            // The index is sized to the **spine** — `sync_measured` re-sizes it whenever
            // `slab_count` moves — so the open tail's leaf has an entry, and what it lacks is a
            // measurement: it is written here by the frame that lays it out. The guard is for the
            // window a frame can shape past the last leaf it measured, which is one short of the
            // spine while the tail is still being typed (AUDIT D-41).
            if first + index >= self.measured.len() {
                continue;
            }
            self.measured.set(first + index, height, carry);
        }

        let reads = self.measured.heights.reads();
        let shaped = layout
            .lines()
            .iter()
            .map(|line| line.clusters().len())
            .sum();
        let caret = layout.paint_point(self.typing.caret());
        let (anchor, focus) = self.selection.normalised();
        let selection = (anchor != focus).then_some((anchor, focus));
        Ok(Frame {
            text,
            origin: start,
            layout,
            leaves,
            reads,
            shaped,
            provisional,
            caret,
            selection,
        })
    }

    /// Keeps the measured geometry the same size as the document's leaf count.
    ///
    /// Three cases, three costs, and the difference is the whole point of the index. A **seal**
    /// replaces one leaf with one leaf, so nothing here runs and typing into a full buffer costs no
    /// geometry at all. A **tail append** — the first byte of a new leaf at the document's end — is
    /// one `push`, O(log n), because every measured height before it is still true. Anything else
    /// (a mid-document split, a cut) moved every offset after it, so the index is emptied: those
    /// heights described a document that no longer exists, and the next frame is provisional.
    fn sync_measured(&mut self) {
        let leaves = self.typing.spine().slab_count() as usize;
        let len = self.typing.spine().len();
        if self.measured.len() == leaves {
            self.len_synced = len;
            return;
        }
        // D-50: an append is only a **tail** append when the new leaf is the document's last one
        // *and* it begins where the document used to end. Counting leaves cannot tell that from a
        // caret moved into sealed text and typed into — both add one leaf — and the index used to
        // take the second for the first: every measured height after the caret stayed on a leaf
        // that had moved, and the odd leaf past the end of the index was never measured at all.
        if leaves == self.measured.len() + 1 {
            let appended_at_tail = self
                .typing
                .spine()
                .slab_span((leaves - 1) as u32)
                .is_some_and(|span| span.offset() == self.len_synced);
            if appended_at_tail {
                self.measured.push();
                self.len_synced = len;
                return;
            }
        }
        self.measured = Measured::new(leaves);
        self.len_synced = len;
    }

    /// The window to shape: its byte range, the leaves the index says are on screen, and whether
    /// the geometry had to be guessed.
    fn choose_window(&mut self) -> Result<(u64, u64, Window, bool), ShellError> {
        if self.measured.is_empty() {
            self.scroll = Fixed::ZERO;
            return Ok((0, 0, Window::empty(), false));
        }
        if self.measured.total() <= Fixed::ZERO {
            return self.bootstrap();
        }
        let Some((leaf, into)) = self.measured.heights.leaf_at(self.scroll) else {
            // Past the end of the document: there is nothing to shape.
            let end = self.typing.document_len();
            return Ok((end, end, Window::empty(), false));
        };
        let mut window = byte_window(
            self.typing.spine(),
            &self.measured.heights,
            self.scroll,
            self.viewport,
        );
        let leaf_count = self.typing.spine().slab_count() as usize;
        let mut first_gap = None;
        for k in window.leaves().leaves() {
            if !self.measured.is_measured(k) {
                first_gap = Some(k);
                break;
            }
        }
        if let Some(gap) = first_gap {
            let mut carried = if gap == 0 {
                Carry::default()
            } else {
                let inherited = self.measured.carry(gap - 1);
                self.measure_leaf((gap - 1) as u32, inherited)?.1
            };
            let gap_top = self.measured.heights.prefix(gap).sixtyfourths();
            let mut covered = Fixed::from_64ths((gap_top - self.scroll.sixtyfourths()).max(0));
            let mut idx = gap;
            while idx < leaf_count && covered < self.viewport {
                let (height, next) = self.measure_leaf(idx as u32, carried)?;
                self.measured.set(idx, height, carried);
                covered += height;
                carried = next;
                idx += 1;
            }
            window = byte_window(
                self.typing.spine(),
                &self.measured.heights,
                self.scroll,
                self.viewport,
            );
        }
        let start = self.line_start(leaf, into)?;
        Ok((start, window.end(), window.leaves(), false))
    }

    /// Nothing measured at all: measure leaves from the top until the screen is full, and shape
    /// what that covered.
    ///
    /// One faulted leaf at a time, with the carry — so the screen it fills is the document's
    /// screen, not a leaf-by-leaf guess — and it writes what it measured back, which is what makes
    /// the *next* frame non-provisional. The `provisional` flag is true because the caller cannot
    /// know, before this runs, how much of the document is on screen.
    fn bootstrap(&mut self) -> Result<(u64, u64, Window, bool), ShellError> {
        let leaves = self.typing.spine().slab_count();
        let mut carried = Carry::default();
        let mut height = Fixed::ZERO;
        let mut leaf = 0u32;
        while leaf < leaves {
            let (measured, next) = self.measure_leaf(leaf, carried)?;
            self.measured.set(leaf as usize, measured, carried);
            height += measured;
            carried = next;
            leaf += 1;
            if height >= self.viewport {
                break;
            }
        }
        if leaf == leaves {
            self.scroll_to(self.scroll);
        }
        let window = ShapedWindow::leaves_of(self.typing.spine(), 0, leaf);
        Ok((window.start(), window.end(), window.leaves(), true))
    }

    /// The bytes past `end` that complete the cluster a leaf cut opened, or empty if it opened
    /// none.
    ///
    /// The answer is bounded twice: the look is one leaf's worth of bytes, and a cluster that does
    /// not end inside them is not completed at all — the geometry it had before the tail was read
    /// (whose advance was paid on both sides of the cut) stands, which is OQ-18's residual.
    ///
    /// # Errors
    ///
    /// A leaf the document refused to read.
    fn cluster_tail(
        &mut self,
        text: &str,
        end: u64,
        context: ClusterContext,
    ) -> Result<String, ShellError> {
        let document = self.typing.document_len();
        if end >= document {
            return Ok(String::new());
        }
        // Where the leaf's own text leaves the segmenter: a cluster is open at the cut exactly when
        // the byte after it would join what is already there.
        let mut clusters = Clusters::continuing(text, context);
        while clusters.next().is_some() {}
        let at_end = clusters.carry();
        // The look is the leaf after this one, whole: a range's edge has to be a character boundary
        // as well as a byte count, and a leaf boundary is the only one that is both — a seal cuts
        // on a character (AUDIT D-25).
        let Some((_, next_end)) = self.leaf_range(end) else {
            return Ok(String::new());
        };
        let look = self.read(end, next_end.min(document))?;
        let Some(first) = look.text().chars().next() else {
            return Ok(String::new());
        };
        if !at_end.joins(first) {
            return Ok(String::new());
        }
        let mut tail = Clusters::continuing(look.text(), at_end);
        match tail.next() {
            // The cluster ends inside the bytes looked at, or at the document's own end, which is a
            // boundary whatever a cut did: those bytes are the leaf's to place.
            Some((_, cluster))
                if cluster.len() < look.text().len()
                    || end + look.text().len() as u64 >= document =>
            {
                Ok(cluster.to_string())
            }
            _ => Ok(String::new()),
        }
    }

    /// The document offset of the line that begins at or before `into` units into `leaf`.
    ///
    /// The height index knows which *leaf* a scroll position falls in; only the leaf's text knows
    /// where its lines begin, because a line can start inside a leaf. So the leaf is laid out from
    /// the carry its predecessor handed it — the same state [`Self::reflow`] carried — and the line
    /// the position falls in is the answer.
    fn line_start(&mut self, leaf: usize, into: Fixed) -> Result<u64, ShellError> {
        let Some(span) = self.typing.spine().slab_span(leaf as u32) else {
            return Ok(0);
        };
        let (start, end) = (span.offset(), span.offset() + span.len());
        let carried = self.carry_of(leaf)?;
        let read = self.read(start, end)?;
        let (text, from) = leaf_text(read.text(), start, carried);
        let runs = self.styled_runs_for(from, text.len());
        let layout = layout_styled_in_paragraph(
            StyledText::new(text, &runs),
            from,
            carried.x,
            carried.cluster,
            carried.paragraph,
            self.width,
            &self.shaper,
        );
        let lines = layout.lines();
        let inherited = usize::from(!carried.x.is_zero());
        let base = if inherited == 1 {
            lines.first().map_or(Fixed::ZERO, |line| line.height())
        } else {
            Fixed::ZERO
        };
        let mut at = from;
        for (index, line) in lines.iter().enumerate() {
            if index < inherited {
                continue;
            }
            if line.top() - base <= into {
                at = line.start_byte();
            } else {
                break;
            }
        }
        Ok(at)
    }

    /// Resolves the head leaf's [`Carry`] alongside the [`ClusterContext`] and [`ParagraphContext`]
    /// at the scrolled window's opening byte `start`, advancing across at most one leaf prefix.
    fn window_opening(
        &mut self,
        first_leaf: usize,
        start: u64,
    ) -> Result<(Carry, ClusterContext, ParagraphContext), ShellError> {
        if start == 0 {
            return Ok((
                Carry::default(),
                ClusterContext::START,
                ParagraphContext::START,
            ));
        }
        let head_carry = if first_leaf < self.measured.len() {
            self.carry_of(first_leaf)?
        } else {
            Carry::default()
        };
        let Some(open_leaf) = self.leaf_of(start) else {
            return Ok((head_carry, ClusterContext::START, ParagraphContext::START));
        };
        let open_carry = if open_leaf == first_leaf {
            head_carry
        } else {
            self.carry_of(open_leaf)?
        };
        let Some((leaf_start, leaf_end)) = self.leaf_bounds(open_leaf) else {
            return Ok((head_carry, open_carry.cluster, open_carry.paragraph));
        };
        if start <= leaf_start {
            return Ok((head_carry, open_carry.cluster, open_carry.paragraph));
        }
        let read = self.read(leaf_start, leaf_end)?;
        let (leaf_body, body_from) = leaf_text(read.text(), leaf_start, open_carry);
        let prefix_len = usize::try_from(start.saturating_sub(body_from))
            .unwrap_or(0)
            .min(leaf_body.len());
        let Some(prefix) = leaf_body.get(..prefix_len) else {
            return Ok((head_carry, open_carry.cluster, open_carry.paragraph));
        };
        let mut clusters = Clusters::continuing(prefix, open_carry.cluster);
        while clusters.next().is_some() {}
        let start_cluster = clusters.carry();
        let start_paragraph = open_carry.paragraph.advanced(prefix);
        Ok((head_carry, start_cluster, start_paragraph))
    }

    /// Reads `start..end` out of the session, through the document's own reader.
    fn read(&mut self, start: u64, end: u64) -> Result<WindowText, ShellError> {
        let window = ShapedWindow::unclaimed(start, end);
        window_text(
            &mut self.residency,
            self.typing.spine(),
            self.typing.draft(),
            self.typing.sources(),
            window,
            self.typing.pending(),
        )
        .map_err(ShellError::from)
    }

    /// The live byte range of the leaf containing `at`.
    fn leaf_range(&self, at: u64) -> Option<(u64, u64)> {
        let hit = self.typing.draft().locate(self.typing.spine(), at)?;
        let span = hit.span();
        Some((span.offset(), span.offset() + span.len()))
    }

    /// The **live** byte range of leaf `index`, or `None` past the end of the spine.
    ///
    /// Both ends are the live document's, not the spine's. The spine's offsets are sealed and do
    /// not move while a leaf is open, while every leaf after the open one *does* move by the
    /// difference between its live length and its registered one (D-51). A caller that asked this
    /// for "where does leaf 7 start" used to get a sealed offset and hand it to a live lookup,
    /// which is the same mixed arithmetic that put a revealing caret on the wrong line.
    fn leaf_bounds(&self, index: usize) -> Option<(u64, u64)> {
        let span = self.typing.spine().slab_span(index as u32)?;
        let draft = self.typing.draft();
        let start = draft.live_offset(span.offset());
        let end = match self.typing.spine().slab_span(index as u32 + 1) {
            Some(next) => draft.live_offset(next.offset()),
            // The last leaf runs to the document's end, which is where the open leaf's bytes are.
            None => self.typing.document_len(),
        };
        Some((start, end))
    }

    /// Where the cluster before `at` begins, or `None` at the document's start.
    fn cluster_before(&mut self, at: u64) -> Result<Option<u64>, ShellError> {
        if at == 0 {
            return Ok(None);
        }
        let Some(mut leaf) = self.leaf_of(at - 1) else {
            return Ok(None);
        };
        // A leaf is cut on a byte count, not on a cluster boundary: a mark or a joiner can be the
        // first byte of the leaf holding the caret, with its base at the last byte of the one
        // before, and a run of marks can straddle several leaves. The grapheme a backspace removes
        // starts where its *cluster* starts, so the walk steps back over every leaf whose geometry
        // begins at or after the caret — those bytes were placed by the leaf before, and the
        // cluster the caret is in is that leaf's to name (AUDIT D-22, D-25).
        let mut hops = 0;
        loop {
            let Some((leaf_start, _)) = self.leaf_bounds(leaf) else {
                return Ok(None);
            };
            let carried = self.carry_of(leaf)?;
            let from = leaf_start + carried.skip as u64;
            if from >= at {
                if leaf == 0 || hops >= CLUSTER_LEAF_LIMIT {
                    return Ok(None);
                }
                leaf -= 1;
                hops += 1;
                continue;
            }
            let read = self.read(from, at)?;
            let text = read.text();
            let clusters = Clusters::continuing(text, carried.cluster);
            let Some((offset, _)) = clusters.last() else {
                return Ok(None);
            };
            let opens_inside = offset == 0
                && (carried.skip > 0
                    || text
                        .chars()
                        .next()
                        .is_some_and(|first| carried.cluster.joins(first)));
            if opens_inside && leaf > 0 && hops < CLUSTER_LEAF_LIMIT {
                leaf -= 1;
                hops += 1;
                continue;
            }
            return Ok(Some(from + offset as u64));
        }
    }

    /// Where the cluster after `at` ends, or `None` at the document's end.
    fn cluster_after(&mut self, at: u64) -> Result<Option<u64>, ShellError> {
        let document = self.typing.document_len();
        if at >= document {
            return Ok(None);
        }
        let Some(mut leaf) = self.leaf_of(at) else {
            return Ok(None);
        };
        // Walk forward from `at` across at most `CLUSTER_LEAF_LIMIT` leaf boundaries, continuing
        // only while the next leaf's leading code point actually joins the open UAX #29 state
        // (`ctx.joins(first)`). Without that `joins` check, any cluster ending cleanly on a leaf
        // boundary would absorb the first cluster of the following leaf as well.
        let mut cursor = at;
        let mut ctx = ClusterContext::START;
        let mut started = false;
        for _ in 0..=CLUSTER_LEAF_LIMIT {
            let Some((_, leaf_end)) = self.leaf_bounds(leaf) else {
                break;
            };
            let end = leaf_end.min(document);
            if cursor < end {
                let read = self.read(cursor, end)?;
                let slice = read.text();
                if started {
                    let Some(first) = slice.chars().next() else {
                        break;
                    };
                    if !ctx.joins(first) {
                        return Ok(Some(cursor));
                    }
                }
                let mut clusters = Clusters::continuing(slice, ctx);
                let Some((_, cluster)) = clusters.next() else {
                    return Ok((cursor > at).then_some(cursor));
                };
                let next_end = cursor + cluster.len() as u64;
                if next_end < end || end >= document {
                    return Ok(Some(next_end));
                }
                ctx = clusters.carry();
                cursor = next_end;
                started = true;
            }
            if end >= document {
                return Ok((cursor > at).then_some(cursor));
            }
            leaf += 1;
        }
        Ok((cursor > at).then_some(cursor))
    }

    /// Moves the caret, sealing whatever was open — the session does that itself.
    fn move_caret(&mut self, at: u64) -> Result<(), ShellError> {
        let at = at.min(self.typing.document_len());
        self.typing.insert_at(at, b"")?;
        Ok(())
    }

    /// The caret nearest to a device point, through the frame's own layout.
    ///
    /// One boundary a frame offers can be a position the document does not have: the frame ends
    /// where the window ends, the window ends at a leaf, and a leaf cut is a byte count — so the
    /// cut can fall inside a cluster, and the eye, which only ever sees the frame's text, has no
    /// way to know what comes after it (AUDIT D-22, OQ-19). Every *other* boundary is a cluster
    /// start of the frame's own text, and that text begins at a line start, so the end is the only
    /// one that needs asking about — and the answer comes from the document, which is this
    /// editor's to ask.
    fn hit_test(&mut self, point: Point) -> Result<Option<Caret>, ShellError> {
        // The view is read before the frame is built: a frame borrows the editor for as long as it
        // lives, and the transform is a plain value.
        let view = self.view;
        let (caret, end) = {
            let frame = self.frame()?;
            let Some(caret) = view.hit_test(frame.layout(), point) else {
                return Ok(None);
            };
            (caret, frame.origin() + frame.text().len() as u64)
        };
        if caret.byte != end {
            return Ok(Some(caret));
        }
        let at = self.legal_caret(end)?;
        if at == end {
            return Ok(Some(caret));
        }
        // Re-placed in the frame that drew it, so the box a click reports is the box paint draws.
        let frame = self.frame()?;
        Ok(view.paint_point(frame.layout(), at))
    }

    /// `at` if the document has a caret there, or where the cluster containing it begins.
    ///
    /// Only the frame's end needs this (see [`Self::hit_test`]): the window's last cluster can be
    /// cut in two by the leaf the window stops at. The frame normally reaches past the cut and
    /// ends on the cluster (AUDIT D-26), so this guards what it cannot finish — a cluster longer
    /// than the leaf after the cut, which is D-25's residual. The position the document does have
    /// is the one before that cluster, which is on the same line, painted, and a boundary a click
    /// could have landed on had the cut fallen one byte earlier.
    ///
    /// # Errors
    ///
    /// A leaf the document refused to read.
    fn legal_caret(&mut self, at: u64) -> Result<u64, ShellError> {
        if at == 0 || at >= self.typing.document_len() {
            // The document's own start and end are boundaries of it, whatever a leaf did.
            return Ok(at);
        }
        let Some(start) = self.cluster_before(at)? else {
            return Ok(at);
        };
        match self.cluster_after(start)? {
            // The cluster that contains `at - 1` also contains `at`: the cut is inside a grapheme.
            Some(cluster_end) if cluster_end > at => Ok(start),
            _ => Ok(at),
        }
    }
}

impl<S, R: SegmentSource, H> Editor<S, R, H> {
    fn set_window(&mut self, read: WindowText) {
        self.unarm_window();
        self.window = Some(read);
        self.arm_window();
    }

    fn arm_window(&mut self) {
        self.unarm_window();
        let Some(reg) = &self.wipe_registry else {
            return;
        };
        let Some(win) = &mut self.window else {
            return;
        };
        let (ptr, cap) = win.allocation_range();
        if cap > 0 {
            // SAFETY: the window is unregistered before it is replaced or dropped.
            self.window_slot = unsafe { reg.register(ptr, cap) };
        }
    }

    fn unarm_window(&mut self) {
        if let (Some(reg), Some(slot)) = (&self.wipe_registry, self.window_slot.take()) {
            reg.unregister(slot);
        }
    }
}

impl<S, R: SegmentSource, H> Drop for Editor<S, R, H> {
    fn drop(&mut self) {
        self.unarm_window();
    }
}

/// What one leaf hands the next when the document is measured leaf by leaf.
///
/// A leaf cut is a byte count, not a line or a cluster boundary, so a leaf's layout is only
/// meaningful together with this: where its predecessor's last line had got to, whether that line
/// ended on a bare carriage return, the segmentation state where its own geometry begins, and how
/// many of its first bytes the predecessor already placed.
#[derive(Debug, Clone, Copy, Default)]
struct Carry {
    /// How wide the predecessor's last line was when it ended; zero means the leaf begins a line.
    x: Fixed,
    /// The predecessor's last byte is a CR, so a LF at the first byte of this leaf is the second
    /// half of **one** break rather than a line of its own.
    after_cr: bool,
    /// The UAX #29 state where this leaf's geometry begins — after `skip` bytes, so a leaf that
    /// begins inside a cluster is told the state the document had there (AUDIT OQ-17, D-25).
    cluster: ClusterContext,
    /// The UAX #9 paragraph base-direction state (`P2–P3`) where this leaf's geometry begins,
    /// carried across leaves so scrolled continuations of a multi-leaf paragraph preserve its
    /// RTL/LTR base direction (AUDIT OQ-11).
    paragraph: ParagraphContext,
    /// Bytes at the leaf's start the predecessor already placed, because they were the tail of a
    /// cluster that began there. One cluster, one advance, at the leaf that starts it (AUDIT D-25).
    skip: usize,
}

/// The measured geometry of the document: one height per leaf, and the carry each leaf was measured
/// with.
///
/// The two travel together because they are invalidated by the same things — an edit or a width
/// change makes both describe a document that no longer exists — and because a leaf is measured
/// with both at once. The height is the height of the **lines that start** in the leaf; the carry
/// is what lets a leaf be laid out as the continuation of the line before it, which is what makes a
/// frame begin at a line rather than at a leaf (AUDIT D-20).
#[derive(Debug)]
struct Measured {
    heights: HeightModel,
    /// The carry each leaf was **measured with**, or `None` while it has not been measured.
    ///
    /// Presence is the record, not the height: a leaf whose bytes its predecessor all placed
    /// measures zero height and is still measured, and telling the two apart is what D-57 needs.
    carries: Vec<Option<Carry>>,
}

impl Measured {
    fn new(leaves: usize) -> Self {
        Self {
            heights: HeightModel::new(leaves),
            carries: vec![None; leaves],
        }
    }

    fn len(&self) -> usize {
        self.heights.len()
    }

    fn is_empty(&self) -> bool {
        self.heights.is_empty()
    }

    fn total(&self) -> Fixed {
        self.heights.total()
    }

    /// The carry `leaf` was measured with; the document's own start for an unmeasured leaf.
    fn carry(&self, leaf: usize) -> Carry {
        self.carries
            .get(leaf)
            .copied()
            .flatten()
            .unwrap_or_default()
    }

    /// Whether `leaf` has been measured — which a pushed tail leaf has not, until `frame` draws
    /// it.
    ///
    /// A caller that lays such a leaf out before then — a reveal asked for between the keystroke
    /// and the frame — would otherwise begin it at the line start `Carry::default()` describes,
    /// and scroll to a line the caret is not on (D-57).
    fn is_measured(&self, leaf: usize) -> bool {
        matches!(self.carries.get(leaf), Some(Some(_)))
    }

    /// Records what one leaf measured.
    fn set(&mut self, leaf: usize, height: Fixed, carry: Carry) {
        let Some(slot) = self.carries.get_mut(leaf) else {
            return;
        };
        *slot = Some(carry);
        self.heights.set(leaf, height);
    }

    /// Appends a leaf nothing has measured, O(log n).
    fn push(&mut self) {
        self.heights.push(Fixed::ZERO);
        self.carries.push(None);
    }
}

/// A leaf's text as its layout must see it, and the document offset that text starts at.
///
/// Two things are trimmed. Bytes the predecessor already placed, because they were the tail of a
/// cluster that started in the leaf before: placing them again is what made one grapheme cost two
/// advances (AUDIT OQ-18, D-25). And a LF at the start of a leaf whose predecessor ended on a CR:
/// the eye treats `\r\n` as one break, and a leaf cut can fall between the two bytes — a cut is on
/// byte counts, not on line boundaries. Laid out on its own the LF starts a line the document does
/// not have, which is a phantom line in the scroll geometry and a blank line on screen.
fn leaf_text(text: &str, start: u64, carry: Carry) -> (&str, u64) {
    let (text, start) = match text.get(carry.skip..) {
        Some(rest) => (rest, start + carry.skip as u64),
        None => (text, start),
    };
    match text.strip_prefix('\n') {
        Some(rest) if carry.after_cr => (rest, start + 1),
        _ => (text, start),
    }
}

/// How many bytes past `at` belong to the cluster that straddles it, or zero when one starts there.
///
/// `at` is a byte offset into `text`, which is segmented from `context`. The answer is bounded by
/// `text`'s own end: a cluster that needs more bytes than the caller read is reported as far as the
/// text goes, which is a bound the caller chose, not a claim that the cluster ended (AUDIT D-26).
fn tail_bytes(text: &str, at: usize, context: ClusterContext) -> usize {
    if at == 0 || at >= text.len() {
        return 0;
    }
    for (start, cluster) in Clusters::continuing(text, context) {
        let end = start + cluster.len();
        if end > at {
            return if start < at { end - at } else { 0 };
        }
    }
    0
}

#[derive(Debug, Clone, Copy)]
struct WindowBounds {
    start: u64,
    end: u64,
    document_end: u64,
    head_whole: bool,
    tail_whole: bool,
    head_carry: Carry,
    start_cluster: ClusterContext,
    start_paragraph: ParagraphContext,
}

/// What one window measured, for the leaves it measured **in full**: their heights and the carry
/// each one hands the next, indexed from the window's first leaf.
///
/// A leaf the window began inside is left out, and its measurement stands: the frame has the lines
/// from the line it started at, not the leaf's. A leaf the window ended inside was charged only the
/// lines it could see, so it is left out too. What remains is exact — except that a line continuing
/// past the window's end is charged the height it has here, which is right while every line is the
/// same height and is the one thing a styled document would have to revisit.
fn measure_window(
    layout: &Layout<'_>,
    text: &str,
    spans: &[LiveSpan],
    bounds: WindowBounds,
) -> Vec<(usize, Fixed, Carry)> {
    if spans.is_empty() {
        return Vec::new();
    }
    let start = bounds.start;
    let end = bounds.end;
    let document_end = bounds.document_end;
    let mut heights = vec![Fixed::ZERO; spans.len()];
    let mut offsets: Vec<Option<Fixed>> = vec![None; spans.len()];
    // The segmentation and paragraph-direction states each leaf hands the next. The window is
    // already text, so this is one pass over it with no read and no shaping: a leaf that begins
    // inside a cluster or a multi-leaf paragraph is recorded with the state that says so, keeping
    // later leaf-by-leaf layout identical to the document's (AUDIT OQ-11, OQ-17).
    let mut context = bounds.start_cluster;
    let mut paragraph = bounds.start_paragraph;
    let mut contexts: Vec<ClusterContext> = Vec::with_capacity(spans.len());
    let mut paragraphs: Vec<ParagraphContext> = Vec::with_capacity(spans.len());
    let mut skips: Vec<usize> = Vec::with_capacity(spans.len());
    for (index, span) in spans.iter().enumerate() {
        let low = usize::try_from(span.offset().saturating_sub(start)).unwrap_or(0);
        let high = usize::try_from((span.offset() + span.len()).saturating_sub(start))
            .unwrap_or(0)
            .min(text.len());
        if index == 0 {
            contexts.push(bounds.head_carry.cluster);
            paragraphs.push(bounds.head_carry.paragraph);
            skips.push(bounds.head_carry.skip);
            if let Some(slice) = text.get(low..high) {
                let mut clusters = Clusters::continuing(slice, context);
                while clusters.next().is_some() {}
                context = clusters.carry();
                paragraph.advance(slice);
            }
            continue;
        }
        // The carry is the one a leaf is **measured with**: the state where its own geometry
        // begins — after any bytes its predecessor placed — and the count of those bytes. A leaf
        // begins inside a cluster only when the cut opened one, and then the leaf before it placed
        // the tail unless the tail was longer than the look it takes (AUDIT D-24, D-25).
        let mut opens = context;
        let mut para_opens = paragraph;
        let mut skip = 0usize;
        if let Some(slice) = text.get(low..high) {
            let mut clusters = Clusters::continuing(slice, context);
            if let Some((at, cluster)) = clusters.next() {
                let joins_before = at == 0
                    && slice
                        .chars()
                        .next()
                        .is_some_and(|first| context.joins(first));
                // The predecessor (`spans[index - 1]`) looked into *this* leaf (`slice`), whole,
                // or to the document's end (AUDIT D-25).
                let look = high - low;
                let reaches_end = span.offset() + span.len() >= document_end;
                if joins_before && (cluster.len() < look || reaches_end) {
                    skip = cluster.len().min(look);
                    opens = clusters.carry();
                    if let Some(skipped) = slice.get(..skip) {
                        para_opens.advance(skipped);
                    }
                }
            }
            while clusters.next().is_some() {}
            context = clusters.carry();
            paragraph.advance(slice);
        }
        contexts.push(opens);
        paragraphs.push(para_opens);
        skips.push(skip);
    }
    for line in layout.lines() {
        let at = line.start_byte();
        let found = spans
            .iter()
            .position(|span| at >= span.offset() && at < span.offset() + span.len())
            .or_else(|| {
                // The empty line after a trailing break starts at the document's end, where no
                // leaf covers a byte: the last leaf the window shows owns it.
                (at == document_end && at == end).then(|| spans.len() - 1)
            });
        if let Some(index) = found {
            heights[index] += line.height();
        }
    }
    // The logical line fill (`start_x`) where each leaf's geometry begins: zero when the byte
    // immediately before `at` is a hard break (`\r` or `\n`), otherwise the logical `end_x` of the
    // last cluster ending before `at`. Accumulating in logical byte order keeps multi-leaf
    // wrapping invariant across soft wraps, leading breaks, and UAX #9 reordering (AUDIT D-25,
    // OQ-11).
    let mut cluster_ends: Vec<(u64, Fixed)> = Vec::new();
    for line in layout.lines() {
        let align_shift = line.end_x() - line.carry_x();
        let base_x = line
            .clusters()
            .first()
            .map_or(line.carry_x(), |cluster| cluster.x - align_shift);
        let mut by_byte: Vec<_> = line.clusters().iter().collect();
        by_byte.sort_unstable_by_key(|cluster| cluster.byte);
        let mut cursor = base_x;
        for cluster in by_byte {
            cursor += cluster.advance;
            cluster_ends.push((cluster.byte, cursor));
        }
    }
    for (index, span) in spans.iter().enumerate() {
        if index == 0 {
            offsets[index] = Some(bounds.head_carry.x);
            continue;
        }
        let at = span.offset() + skips[index] as u64;
        let prev_byte = usize::try_from(at.saturating_sub(start))
            .ok()
            .and_then(|rel| rel.checked_sub(1))
            .and_then(|rel| text.as_bytes().get(rel))
            .copied();
        offsets[index] = if matches!(prev_byte, None | Some(b'\r' | b'\n')) {
            Some(Fixed::ZERO)
        } else {
            let pos = cluster_ends.partition_point(|&(byte, _)| byte < at);
            Some(
                pos.checked_sub(1)
                    .map_or(bounds.head_carry.x, |last| cluster_ends[last].1),
            )
        };
    }
    let last = spans.len() - 1;
    spans
        .iter()
        .enumerate()
        // A span at either edge of the window is clipped by `Draft::spans_in` to `[start, end)`,
        // so `span.offset() >= start` and `span.offset() + span.len() <= end` alone cannot tell a
        // whole sealed leaf from a clipped one: `head_whole` and `tail_whole` ask `Draft::locate`
        // whether `start` and `end` landed on leaf boundaries (AUDIT D-39).
        .filter(|(index, span)| {
            (*index > 0 || bounds.head_whole)
                && (*index < last || bounds.tail_whole)
                && span.offset() >= start
                && span.offset() + span.len() <= end
        })
        .map(|(index, span)| {
            if index == 0 {
                return (0, heights[0], bounds.head_carry);
            }
            // The **predecessor's** last byte, read out of the window the frame already holds: a CR
            // there is what the leaf before this one hands it, so it is the byte before the leaf's
            // start — the window's own start has none, and it is a line start, so it needs none.
            let before = usize::try_from(span.offset().saturating_sub(start))
                .ok()
                .and_then(|at| at.checked_sub(1))
                .and_then(|at| text.as_bytes().get(at));
            (
                index,
                heights[index],
                Carry {
                    x: offsets[index].unwrap_or(Fixed::ZERO),
                    after_cr: before == Some(&b'\r'),
                    cluster: contexts[index],
                    paragraph: paragraphs[index],
                    skip: skips[index],
                },
            )
        })
        .collect()
}
