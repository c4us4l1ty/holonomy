mod network_boundary;

use gpui::prelude::*;
use gpui::{
    App, Application, Bounds, Context, DispatchPhase, ElementInputHandler, Entity,
    EntityInputHandler, FocusHandle, FontWeight, IntoElement, MouseButton, MouseMoveEvent,
    MouseUpEvent, PathPromptOptions, Pixels, PromptButton, PromptLevel, Render, Role, ScrollHandle,
    StyledText, TextLayout, UTF16Selection, Window, WindowOptions, canvas, div, px, rgb,
};
use holonomy_v7_text_window::draft_view::{
    BoundaryBias, DraftView, contents_equal, flatten_for_transfer,
};
use holonomy_v7_text_window::{DraftError, MarkdownDraft};
use holonomy_v7_wavefunction_store::{Lock, Store, StoreError};
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

const CANVAS: u32 = 0x11141b;
const SURFACE: u32 = 0x181c25;
const SURFACE_HIGHLIGHT: u32 = 0x212734;
const LINE: u32 = 0x2a303d;
const TEXT: u32 = 0xe8ebf2;
const MUTED: u32 = 0x929bad;
const ACCENT: u32 = 0x8ac7b4;
const MAX_NATIVE_TEXT_QUERY_BYTES: usize = 4 * 1024;

/// Longest passphrase the entry field accepts, in bytes.
///
/// Two reasons this exists. First, correctness: the passphrase is read through a
/// single bounded window, so a longer one would be silently truncated. Second,
/// sanity: the field previously accepted up to the 10 MiB draft limit one
/// keystroke at a time, and a 10 MiB passphrase is a hazard rather than a
/// feature. 1 KiB is far past any real passphrase and fits one window with room
/// to spare (`MAX_PASSPHRASE_BYTES` is asserted `<=` the window size).
const MAX_PASSPHRASE_BYTES: usize = 1024;
// Keep half of each preview window as overlap so boundary scrolling stays continuous.
const PREVIEW_WINDOW_SCROLL_STEP_BYTES: usize = MAX_NATIVE_TEXT_QUERY_BYTES / 2;
const MAX_MARKDOWN_FILE_BYTES: usize = holonomy_v7_text_window::MAX_MARKDOWN_DRAFT_BYTES;

const SAMPLE_MARKDOWN_DRAFT: &str = "# Your notes\n\nClick here and start typing in Markdown.";
const FILE_PICKER_EXPORT_SMOKE_DRAFT: &str =
    "# Portal export fixture\n\nSaved through the Linux portal.\n";
static EXPORT_TEMP_COUNTER: AtomicUsize = AtomicUsize::new(0);

/// Render a byte cap for a human, in whole MiB when it divides evenly.
///
/// The user-facing limits used to be printed as `bytes / 1024` KiB, which reads
/// as "10240 KiB" now that the draft cap is 10 MiB.
fn format_byte_cap(bytes: usize) -> String {
    const MIB: usize = 1024 * 1024;
    if bytes % MIB == 0 {
        format!("{} MiB", bytes / MIB)
    } else {
        format!("{} KiB", bytes / 1024)
    }
}

#[derive(Debug, Eq, PartialEq)]
enum MarkdownFileError {
    InvalidExtension,
    InvalidFileName,
    InvalidUtf8,
    ExceedsLimit,
    InvalidTarget,
    OverwriteRequired,
    OverwriteTargetChanged,
    Io(std::io::ErrorKind),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ExportTargetState {
    Missing,
    ExistingFile,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ExportWriteOutcome {
    Saved,
    PermissionsNotPreserved,
}

fn markdown_file_error(error: std::io::Error) -> MarkdownFileError {
    MarkdownFileError::Io(error.kind())
}

fn has_markdown_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("md"))
}

fn normalize_export_path(path: &Path) -> Result<PathBuf, MarkdownFileError> {
    match path.extension() {
        Some(extension)
            if extension
                .to_str()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("md")) =>
        {
            Ok(path.to_path_buf())
        }
        Some(_) => Err(MarkdownFileError::InvalidExtension),
        None => {
            let file_name = path.file_name().ok_or(MarkdownFileError::InvalidFileName)?;
            let mut file_name = file_name.to_os_string();
            file_name.push(".md");
            let mut normalized = path.to_path_buf();
            normalized.set_file_name(file_name);
            Ok(normalized)
        }
    }
}

fn safe_markdown_file_name(path: &Path) -> String {
    let Some(file_name) = path.file_name() else {
        return "selected file".into();
    };
    let file_name = file_name.to_string_lossy();
    let mut escaped = String::new();
    for character in file_name.chars().take(64) {
        escaped.extend(character.escape_debug());
    }
    if file_name.chars().count() > 64 {
        escaped.push('…');
    }
    if escaped.is_empty() {
        "selected file".into()
    } else {
        escaped
    }
}

fn read_markdown_file(path: &Path) -> Result<MarkdownDraft, MarkdownFileError> {
    if !has_markdown_extension(path) {
        return Err(MarkdownFileError::InvalidExtension);
    }

    let metadata = fs::metadata(path).map_err(markdown_file_error)?;
    if !metadata.is_file() {
        return Err(MarkdownFileError::InvalidTarget);
    }
    if metadata.len() > MAX_MARKDOWN_FILE_BYTES as u64 {
        return Err(MarkdownFileError::ExceedsLimit);
    }

    let file = File::open(path).map_err(markdown_file_error)?;
    let mut limited = file.take((MAX_MARKDOWN_FILE_BYTES + 1) as u64);
    let mut bytes = Vec::with_capacity(MAX_MARKDOWN_FILE_BYTES + 1);
    limited
        .read_to_end(&mut bytes)
        .map_err(markdown_file_error)?;
    if bytes.len() > MAX_MARKDOWN_FILE_BYTES {
        return Err(MarkdownFileError::ExceedsLimit);
    }

    let source = String::from_utf8(bytes).map_err(|_| MarkdownFileError::InvalidUtf8)?;
    let mut draft =
        MarkdownDraft::from_markdown(&source).map_err(|_| MarkdownFileError::ExceedsLimit)?;
    draft
        .set_selection_utf16(0..0)
        .expect("the start of the imported Markdown file is a valid selection");
    Ok(draft)
}

fn inspect_export_target(path: &Path) -> Result<ExportTargetState, MarkdownFileError> {
    if !has_markdown_extension(path) {
        return Err(MarkdownFileError::InvalidExtension);
    }

    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_file() => Ok(ExportTargetState::ExistingFile),
        Ok(_) => Err(MarkdownFileError::InvalidTarget),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            Ok(ExportTargetState::Missing)
        }
        Err(error) => Err(markdown_file_error(error)),
    }
}

fn existing_export_permissions(path: &Path) -> Result<fs::Permissions, MarkdownFileError> {
    let metadata = fs::symlink_metadata(path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            MarkdownFileError::OverwriteTargetChanged
        } else {
            markdown_file_error(error)
        }
    })?;
    if !metadata.file_type().is_file() {
        return Err(MarkdownFileError::InvalidTarget);
    }
    Ok(metadata.permissions())
}

fn export_parent(path: &Path) -> &Path {
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
}

fn create_export_temp_file(parent: &Path) -> Result<(PathBuf, File), MarkdownFileError> {
    for _ in 0..64 {
        let sequence = EXPORT_TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let mut name = OsString::from(".holonomy-export-");
        name.push(std::process::id().to_string());
        name.push("-");
        name.push(sequence.to_string());
        name.push(".tmp");
        let path = parent.join(name);
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        match options.open(&path) {
            Ok(file) => return Ok((path, file)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(markdown_file_error(error)),
        }
    }
    Err(MarkdownFileError::Io(std::io::ErrorKind::AlreadyExists))
}

struct ExportTempCleanup(PathBuf);

impl Drop for ExportTempCleanup {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn write_markdown_file(
    path: &Path,
    contents: &str,
    allow_overwrite: bool,
) -> Result<ExportWriteOutcome, MarkdownFileError> {
    if !has_markdown_extension(path) {
        return Err(MarkdownFileError::InvalidExtension);
    }
    if contents.len() > MAX_MARKDOWN_FILE_BYTES {
        return Err(MarkdownFileError::ExceedsLimit);
    }

    let target_state = inspect_export_target(path)?;
    match (target_state, allow_overwrite) {
        (ExportTargetState::ExistingFile, false) => {
            return Err(MarkdownFileError::OverwriteRequired);
        }
        (ExportTargetState::Missing, true) => {
            return Err(MarkdownFileError::OverwriteTargetChanged);
        }
        _ => {}
    }
    let existing_permissions = match target_state {
        ExportTargetState::Missing => None,
        ExportTargetState::ExistingFile => Some(existing_export_permissions(path)?),
    };

    let (temp_path, file) = create_export_temp_file(export_parent(path))?;
    let _cleanup = ExportTempCleanup(temp_path.clone());
    let mut temp_file = file;
    temp_file
        .write_all(contents.as_bytes())
        .map_err(markdown_file_error)?;
    temp_file.sync_all().map_err(markdown_file_error)?;

    match target_state {
        ExportTargetState::Missing => {
            if let Err(error) = fs::hard_link(&temp_path, path) {
                if error.kind() == std::io::ErrorKind::AlreadyExists {
                    return Err(MarkdownFileError::OverwriteRequired);
                }
                return Err(markdown_file_error(error));
            }
        }
        ExportTargetState::ExistingFile => {
            fs::rename(&temp_path, path).map_err(markdown_file_error)?;
        }
    }
    let outcome = if let Some(permissions) = existing_permissions {
        if temp_file.set_permissions(permissions).is_err() {
            ExportWriteOutcome::PermissionsNotPreserved
        } else {
            ExportWriteOutcome::Saved
        }
    } else {
        ExportWriteOutcome::Saved
    };
    drop(temp_file);
    Ok(outcome)
}

fn native_text_summary(draft: &MarkdownDraft) -> String {
    let selection = draft.selection_utf16();
    format!(
        "bytes={} utf16={} selection={}..{} marked={:?}",
        draft.len_bytes(),
        draft.len_utf16(),
        selection.start,
        selection.end,
        draft.marked_range_utf16()
    )
}

#[derive(Clone, Copy)]
enum HistoryAction {
    Undo,
    Redo,
}

#[derive(Clone, Copy)]
enum FormatAction {
    Bold,
    Italic,
}

#[derive(Clone, Copy)]
enum FindAction {
    Next,
    Previous,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct PreviewWindow {
    bytes: Range<usize>,
    utf16: Range<usize>,
}

#[derive(Clone, Copy, Debug)]
struct PreviewScrollAnchor {
    local_byte_index: usize,
    target_y: Pixels,
}

#[derive(Default)]
struct PreviewScrollState {
    // A scroll-driven window can temporarily move away from the global selection.
    detached_from_selection: bool,
    pending_anchor: Option<PreviewScrollAnchor>,
    generation: u64,
}

impl Default for PreviewWindow {
    fn default() -> Self {
        Self {
            bytes: 0..0,
            utf16: 0..0,
        }
    }
}

impl PreviewWindow {
    fn from_start(draft: &MarkdownDraft, start_byte: usize) -> Result<Self, DraftError> {
        if start_byte > draft.len_bytes() {
            return Err(DraftError::RangeOutOfBounds);
        }

        let start = draft.nearest_boundary(start_byte, BoundaryBias::Backward);
        let limit = start
            .saturating_add(MAX_NATIVE_TEXT_QUERY_BYTES)
            .min(draft.len_bytes());
        let end = draft.nearest_boundary(limit, BoundaryBias::Backward);
        let bytes = start..end;
        let utf16 = draft.byte_offset_to_utf16(start)?..draft.byte_offset_to_utf16(end)?;
        Ok(Self { bytes, utf16 })
    }

    fn ending_at_draft_tail(draft: &MarkdownDraft) -> Result<Self, DraftError> {
        let start = draft
            .len_bytes()
            .saturating_sub(MAX_NATIVE_TEXT_QUERY_BYTES);
        // Forward bias: the tail window should start inside the final 4 KiB
        // rather than reach back past it.
        Self::from_start(draft, draft.nearest_boundary(start, BoundaryBias::Forward))
    }

    fn for_global_range(
        draft: &MarkdownDraft,
        range_utf16: Range<usize>,
    ) -> Result<Self, DraftError> {
        let range_bytes = draft.utf16_range_to_bytes(range_utf16.clone())?;
        if range_bytes.len() > MAX_NATIVE_TEXT_QUERY_BYTES {
            return Err(DraftError::ExceedsLimit);
        }

        let tail_window = Self::ending_at_draft_tail(draft)?;
        if tail_window.contains_global_range(draft, range_utf16.clone()) {
            return Ok(tail_window);
        }

        let spare_bytes = MAX_NATIVE_TEXT_QUERY_BYTES - range_bytes.len();
        let centered_start = range_bytes.start.saturating_sub(spare_bytes / 2);
        for start in [
            centered_start,
            range_bytes.start,
            range_bytes.end.saturating_sub(MAX_NATIVE_TEXT_QUERY_BYTES),
        ] {
            let window = Self::from_start(draft, start)?;
            if window.contains_global_range(draft, range_utf16.clone()) {
                return Ok(window);
            }
        }
        Err(DraftError::ExceedsLimit)
    }

    /// The window's text, copied out of the document rather than borrowed.
    ///
    /// The borrow is gone on purpose: under the bounded-adapter contract there
    /// is no whole-document `&str` to slice. The copy is bounded by the 4 KiB
    /// query limit, and every caller either needed an owned `String` anyway
    /// (accessibility, native query results) or reads under 4 KiB.
    fn text(&self, draft: &MarkdownDraft) -> String {
        draft
            .window(self.bytes.start, self.bytes.len())
            .expect("preview window is always UTF-8 aligned")
    }

    fn global_utf16_range_to_local_bytes(
        &self,
        draft: &MarkdownDraft,
        range_utf16: Range<usize>,
    ) -> Option<Range<usize>> {
        if range_utf16.start > range_utf16.end
            || range_utf16.start < self.utf16.start
            || range_utf16.end > self.utf16.end
        {
            return None;
        }
        let local_utf16 =
            (range_utf16.start - self.utf16.start)..(range_utf16.end - self.utf16.start);
        let preview = self.text(draft);
        let start = local_utf16_offset_to_byte(&preview, local_utf16.start, false)?;
        let end = local_utf16_offset_to_byte(&preview, local_utf16.end, true)?;
        Some(start..end)
    }

    fn global_utf16_range_to_local_utf16(&self, range_utf16: Range<usize>) -> Option<Range<usize>> {
        if range_utf16.start > range_utf16.end
            || range_utf16.start < self.utf16.start
            || range_utf16.end > self.utf16.end
        {
            return None;
        }
        Some((range_utf16.start - self.utf16.start)..(range_utf16.end - self.utf16.start))
    }

    fn local_byte_range_to_global_utf16(
        &self,
        draft: &MarkdownDraft,
        range_bytes: Range<usize>,
    ) -> Result<Range<usize>, DraftError> {
        if range_bytes.start > range_bytes.end || range_bytes.end > self.bytes.len() {
            return Err(DraftError::RangeOutOfBounds);
        }
        let preview = self.text(draft);
        let selected = preview
            .get(range_bytes.clone())
            .ok_or(DraftError::NotCharBoundary)?;
        let start = self.utf16.start + preview[..range_bytes.start].encode_utf16().count();
        let end = start + selected.encode_utf16().count();
        Ok(start..end)
    }

    fn contains_global_range(&self, draft: &MarkdownDraft, range: Range<usize>) -> bool {
        self.global_utf16_range_to_local_bytes(draft, range)
            .is_some()
    }
}

fn local_utf16_offset_to_byte(text: &str, offset: usize, round_up: bool) -> Option<usize> {
    let mut utf16_offset = 0;
    for (byte, character) in text.char_indices() {
        if offset == utf16_offset {
            return Some(byte);
        }
        let next_utf16_offset = utf16_offset + character.len_utf16();
        if offset < next_utf16_offset {
            return Some(if round_up {
                byte + character.len_utf8()
            } else {
                byte
            });
        }
        utf16_offset = next_utf16_offset;
    }
    (offset == utf16_offset).then_some(text.len())
}

fn history_action(key: &str, modifiers: gpui::Modifiers, cx: &App) -> Option<HistoryAction> {
    if modifiers.alt || modifiers.function || !modifiers.secondary(cx) {
        return None;
    }
    match key {
        "z" if modifiers.shift => Some(HistoryAction::Redo),
        "z" => Some(HistoryAction::Undo),
        "y" if !modifiers.shift => Some(HistoryAction::Redo),
        _ => None,
    }
}

fn format_action(key: &str, modifiers: gpui::Modifiers, cx: &App) -> Option<FormatAction> {
    if modifiers.alt || modifiers.function || modifiers.shift || !modifiers.secondary(cx) {
        return None;
    }
    match key {
        "b" => Some(FormatAction::Bold),
        "i" => Some(FormatAction::Italic),
        _ => None,
    }
}

fn find_action(key: &str, modifiers: gpui::Modifiers, cx: &App) -> Option<FindAction> {
    if modifiers.alt || modifiers.function || !modifiers.secondary(cx) {
        return None;
    }
    match (key, modifiers.shift) {
        ("f", false) => Some(FindAction::Next),
        ("f", true) => Some(FindAction::Previous),
        _ => None,
    }
}

fn apply_find_action(draft: &mut MarkdownDraft, action: FindAction) -> bool {
    match action {
        FindAction::Next => draft.find_next_selected_text(),
        FindAction::Previous => draft.find_previous_selected_text(),
    }
}

fn format_delimiters(action: FormatAction) -> (&'static str, &'static str) {
    match action {
        FormatAction::Bold => ("**", "**"),
        FormatAction::Italic => ("_", "_"),
    }
}

/// Whether `action` would remove existing delimiters rather than add them.
///
/// This drives the toolbar's pressed state. The preview window is consulted for
/// the same reason it is in [`apply_format_action`]: formatting is bounded to the
/// active window, so a selection outside it is not in a state the button can act
/// on and must not be reported as pressed.
fn format_action_active(
    draft: &MarkdownDraft,
    preview_window: &PreviewWindow,
    action: FormatAction,
) -> bool {
    let (prefix, suffix) = format_delimiters(action);
    if !preview_window.contains_global_range(draft, draft.selection_utf16()) {
        return false;
    }
    draft.delimiters_active(prefix, suffix)
}

fn apply_format_action(
    draft: &mut MarkdownDraft,
    preview_window: &PreviewWindow,
    action: FormatAction,
) -> Result<bool, DraftError> {
    let (prefix, suffix) = format_delimiters(action);
    let selection = draft.selection_utf16();
    let selected_bytes = preview_window
        .global_utf16_range_to_local_bytes(draft, selection)
        .ok_or(DraftError::ExceedsLimit)?;
    if selected_bytes.len() > MAX_NATIVE_TEXT_QUERY_BYTES {
        return Err(DraftError::ExceedsLimit);
    }
    // `toggle_delimiters` with a collapsed caret needs no bytes in the window,
    // but an empty pair or the caret's neighbours can sit just outside it. The
    // window check above is on the selection, so an adjacent pair outside the
    // preview is simply not seen as applied and the action wraps instead — the
    // same bounded-window rule formatting already follows.
    draft.toggle_delimiters(prefix, suffix)
}

/// Longest Find query accepted, in UTF-8 bytes.
///
/// The piece table's search rejects anything longer than one 4 KiB window, so a
/// longer query cannot work. This const is the field's *own* limit so the widget
/// refuses the keystroke and says so, instead of accepting text it will never
/// act on.
const MAX_SEARCH_QUERY_BYTES: usize = 4 * 1024;

/// How many matches the Find field counts before it stops and says "at least".
///
/// The count is an O(document) scan. Stopping is what keeps a one-character query
/// in a 10 MiB document from walking the whole file on every keystroke; reporting
/// the stop is what keeps the number honest.
const SEARCH_MATCH_DISPLAY_LIMIT: usize = 1_000;

/// A `.wavefunction` document held by the shell: the store plus the lock that
/// must outlive it (the lock is released when the `Lock` drops, so dropping the
/// store first would silently unlock a still-open document).
struct ProtectedDocument {
    store: Store,
    _lock: Lock,
}

/// A `.wavefunction` open/create waiting on passphrase entry. The passphrase
/// itself lives only in `OfflineShell::passphrase_input` (and, between the two
/// create entries, `OfflineShell::first_passphrase`); neither is ever rendered
/// in cleartext or put in the accessibility tree.
enum PendingProtected {
    Open {
        path: PathBuf,
    },
    Create {
        path: PathBuf,
    },
    /// Both entries required (confirm twice), like `Create`.
    ChangePassphrase,
}

struct OfflineShell {
    draft: MarkdownDraft,
    focus_handle: FocusHandle,
    preview_layout: TextLayout,
    preview_scroll_handle: ScrollHandle,
    preview_window: PreviewWindow,
    preview_scroll_state: PreviewScrollState,
    last_preview_reveal: Option<(usize, Range<usize>, String, (u32, u32))>,
    selection_drag_anchor_utf16: Option<usize>,
    document_status: String,
    file_operation_in_progress: bool,
    /// The open protected document, if any. `Store` is deliberately not
    /// `Clone`/`Debug`; it is held as this single owned value (runbook §6).
    protected: Option<ProtectedDocument>,
    /// Set while the shell waits for passphrase entry for `Open`/`Create`.
    pending_protected: Option<PendingProtected>,
    /// Bounded text-window draft holding the passphrase being typed. Rendered
    /// masked (bullet count only); cleared on submit and on cancel.
    passphrase_input: MarkdownDraft,
    /// First create passphrase, held between the two entries for confirmation.
    first_passphrase: String,
    /// The Find query, shared by Find next/previous and the query field.
    ///
    /// Separate from `draft` on purpose: the draft owns the document, and a
    /// query must survive moving the selection through the document. Capped at
    /// [`MAX_SEARCH_QUERY_BYTES`] because the piece table rejects a longer query
    /// anyway, and a field that silently refuses to search is worse than one
    /// that refuses the keystroke.
    search_input: MarkdownDraft,
    /// Whether the Find field is showing. Held separately from focus so that a
    /// query can be recalled after the field closes.
    search_open: bool,
    /// Focus target for the Find field, distinct from the editor's.
    search_focus_handle: FocusHandle,
    /// Cached `(hits, capped)` for the current query, recomputed when the query
    /// changes and never in a frame. `None` means "not computed".
    search_match_count: Option<(usize, bool)>,
}

#[derive(Clone, Copy)]
enum DocumentAction {
    Import,
    Export,
    ProtectedOpen,
    ProtectedCreate,
    ProtectedSave,
    ProtectedCompact,
    ProtectedRekey,
    ProtectedPassphraseChange,
}

fn document_action(key: &str, modifiers: gpui::Modifiers, cx: &App) -> Option<DocumentAction> {
    if modifiers.alt || modifiers.function || !modifiers.secondary(cx) {
        return None;
    }
    if modifiers.shift {
        // Protected-document actions live on Ctrl/Cmd+Shift so the established
        // Ctrl/Cmd+O/S Markdown import/export meanings are untouched.
        return match key {
            "o" => Some(DocumentAction::ProtectedOpen),
            "s" => Some(DocumentAction::ProtectedSave),
            "p" => Some(DocumentAction::ProtectedPassphraseChange),
            _ => None,
        };
    }
    match key {
        "o" => Some(DocumentAction::Import),
        "s" => Some(DocumentAction::Export),
        _ => None,
    }
}

fn apply_navigation_key(draft: &mut MarkdownDraft, key: &str, extend: bool) -> bool {
    match key {
        "left" => draft.move_selection_by_grapheme(false, extend),
        "right" => draft.move_selection_by_grapheme(true, extend),
        "home" => draft.move_selection_to_line_boundary(false, extend),
        "end" => draft.move_selection_to_line_boundary(true, extend),
        _ => return false,
    }
    true
}

fn delete_native_text(
    draft: &mut MarkdownDraft,
    preview_window: &PreviewWindow,
    backward: bool,
) -> Result<(), DraftError> {
    let deletion_range = draft.grapheme_deletion_range_utf16(backward);
    if deletion_range.is_empty()
        || preview_window
            .global_utf16_range_to_local_bytes(draft, deletion_range.clone())
            .is_none()
    {
        return Ok(());
    }
    draft.replace_utf16_range(deletion_range, "")
}

fn apply_delete_key(
    draft: &mut MarkdownDraft,
    preview_window: &PreviewWindow,
    key: &str,
) -> Result<bool, DraftError> {
    let backward = match key {
        "backspace" => true,
        "delete" => false,
        _ => return Ok(false),
    };
    delete_native_text(draft, preview_window, backward)?;
    Ok(true)
}

fn apply_enter_key(
    draft: &mut MarkdownDraft,
    preview_window: &PreviewWindow,
    key: &str,
) -> Result<(bool, bool), DraftError> {
    if key != "enter" || draft.marked_range_utf16().is_some() {
        return Ok((false, false));
    }

    let selection = draft.selection_utf16();
    let mut text_changed = false;
    if check_preview_edit_size(draft, preview_window, selection.clone(), "\n").is_ok() {
        let selected_bytes = draft.utf16_range_to_bytes(selection.clone())?;
        text_changed = draft
            .window(selected_bytes.start, selected_bytes.len())
            .map_err(|_| DraftError::RangeOutOfBounds)?
            != "\n";
        draft.replace_utf16_range(selection, "\n")?;
    }
    Ok((true, text_changed))
}

fn accessibility_preview_value(draft: &MarkdownDraft, preview_window: &PreviewWindow) -> String {
    preview_window.text(draft)
}

fn utf16_offset_to_character_index(text: &str, offset: usize) -> Option<usize> {
    let mut utf16_offset = 0;
    let mut character_index = 0;
    for character in text.chars() {
        if utf16_offset == offset {
            return Some(character_index);
        }
        utf16_offset += character.len_utf16();
        character_index += 1;
        if utf16_offset > offset {
            return None;
        }
    }
    (utf16_offset == offset).then_some(character_index)
}

fn accessibility_text_selection(
    text: &str,
    range: Range<usize>,
    reversed: bool,
) -> Option<(usize, usize)> {
    let (anchor, focus) = if reversed {
        (range.end, range.start)
    } else {
        (range.start, range.end)
    };
    Some((
        utf16_offset_to_character_index(text, anchor)?,
        utf16_offset_to_character_index(text, focus)?,
    ))
}

fn native_text_for_preview_window_range(
    draft: &MarkdownDraft,
    preview_window: &PreviewWindow,
    range: Range<usize>,
) -> Result<(Range<usize>, String), DraftError> {
    if range.start > range.end
        || range.end < preview_window.utf16.start
        || range.start > preview_window.utf16.end
    {
        return Err(DraftError::RangeOutOfBounds);
    }
    let bounded_range =
        range.start.max(preview_window.utf16.start)..range.end.min(preview_window.utf16.end);
    let local_range = preview_window
        .global_utf16_range_to_local_bytes(draft, bounded_range)
        .ok_or(DraftError::RangeOutOfBounds)?;
    let window_text = preview_window.text(draft);
    let text = window_text
        .get(local_range.clone())
        .ok_or(DraftError::NotCharBoundary)?;
    let actual_range = preview_window.local_byte_range_to_global_utf16(draft, local_range)?;
    if text.len() > MAX_NATIVE_TEXT_QUERY_BYTES {
        return Err(DraftError::ExceedsLimit);
    }
    Ok((actual_range, text.to_owned()))
}

fn check_preview_edit_size(
    draft: &MarkdownDraft,
    preview_window: &PreviewWindow,
    range: Range<usize>,
    replacement: &str,
) -> Result<(), DraftError> {
    if preview_window
        .global_utf16_range_to_local_bytes(draft, range)
        .is_none()
        || replacement.len() > MAX_NATIVE_TEXT_QUERY_BYTES
    {
        return Err(DraftError::ExceedsLimit);
    }
    Ok(())
}

fn native_replacement_range(draft: &MarkdownDraft, range: Option<Range<usize>>) -> Range<usize> {
    range
        .or_else(|| draft.marked_range_utf16())
        .unwrap_or_else(|| draft.selection_utf16())
}

fn replace_native_text(
    draft: &mut MarkdownDraft,
    preview_window: &PreviewWindow,
    range: Option<Range<usize>>,
    text: &str,
) -> Result<(), DraftError> {
    let range = native_replacement_range(draft, range);
    check_preview_edit_size(draft, preview_window, range.clone(), text)?;
    draft.replace_utf16_range(range, text)
}

fn replace_and_mark_native_text(
    draft: &mut MarkdownDraft,
    preview_window: &PreviewWindow,
    range: Option<Range<usize>>,
    text: &str,
    selected_range: Option<Range<usize>>,
) -> Result<(), DraftError> {
    let range = native_replacement_range(draft, range);
    let selected_range =
        selected_range.unwrap_or_else(|| text.encode_utf16().count()..text.encode_utf16().count());
    check_preview_edit_size(draft, preview_window, range.clone(), text)?;
    draft.replace_and_mark_utf16_range(range, text, selected_range)
}

fn line_fragment_bounds(
    start: gpui::Point<Pixels>,
    end: gpui::Point<Pixels>,
    height: Pixels,
) -> Bounds<Pixels> {
    let left = start.x.min(end.x);
    let right = start.x.max(end.x).max(left + px(1.));
    Bounds::from_corners(
        gpui::point(left, start.y),
        gpui::point(right, start.y + height),
    )
}

fn preview_byte_range(
    draft: &MarkdownDraft,
    preview_window: &PreviewWindow,
    layout: &TextLayout,
    range_utf16: Range<usize>,
) -> Option<Range<usize>> {
    let preview = layout.text();
    let range_bytes = preview_window.global_utf16_range_to_local_bytes(draft, range_utf16)?;
    (range_bytes.end <= preview.len()).then_some(range_bytes)
}

/// Whether `character` belongs to a predominantly right-to-left script.
///
/// This is a range test over the blocks that are RTL in Unicode: Hebrew and
/// Arabic (including the Arabic Supplement/Extended and presentation forms),
/// Syriac/Thaana/NKo/Samaritan/Mandaic, the historic RTL scripts, and Adlam.
/// It deliberately does not consult the bidi algorithm — see
/// [`is_pure_rtl_paragraph`] for why the subset matters.
fn is_rtl_alphanumeric(character: char) -> bool {
    matches!(
        character as u32,
        0x0590..=0x08ff
            | 0xfb1d..=0xfdff
            | 0xfe70..=0xfeff
            | 0x10800..=0x10fff
            | 0x1e800..=0x1eeff
    )
}

/// Whether `text` is a "pure RTL" paragraph: at least one alphanumeric
/// character, and every alphanumeric character is RTL.
///
/// The narrowness is the point. GPUI's `x_for_index` returns a position in
/// logical order, which for an RTL run is the *right* edge of the character, so
/// a caret drawn there sits one glyph too far. Mirroring the run —
/// `width - x_for_index` — corrects that, but only when the paragraph is
/// entirely RTL: with any LTR content the bidi algorithm reorders runs and a
/// whole-line mirror produces garbage. Digits and punctuation are ignored
/// rather than treated as LTR, so "١٢٣" or an RTL sentence with a trailing
/// full stop still counts as pure RTL.
fn is_pure_rtl_paragraph(text: &str) -> bool {
    let mut has_alphanumeric = false;
    for character in text.chars().filter(|character| character.is_alphanumeric()) {
        has_alphanumeric = true;
        if !is_rtl_alphanumeric(character) {
            return false;
        }
    }
    has_alphanumeric
}

/// The mirrored x for `byte_index` inside a pure-RTL, unwrapped paragraph.
///
/// Returns `None` when the mirror does not apply, so callers fall back to the
/// unmirrored position: non-RTL text, no alphanumerics, or any wrapping. A
/// wrapped paragraph needs per-row origins, which this helper does not model;
/// leaving it unmirrored is wrong but bounded, whereas mirroring against the
/// whole paragraph width across several rows would scatter fragments.
fn pure_rtl_line_x_for_index(
    paragraph: &gpui::WrappedLineLayout,
    text: &str,
    byte_index: usize,
) -> Option<Pixels> {
    if !is_pure_rtl_paragraph(text) || !paragraph.wrap_boundaries().is_empty() {
        return None;
    }
    Some(paragraph.unwrapped_layout.width - paragraph.unwrapped_layout.x_for_index(byte_index))
}

/// Caret position for `byte_index`, mirrored when the layout is a single
/// pure-RTL paragraph.
fn rtl_caret_position(layout: &TextLayout, byte_index: usize) -> Option<gpui::Point<Pixels>> {
    let paragraphs = layout.line_layouts();
    if paragraphs.len() != 1 {
        return None;
    }
    let paragraph = paragraphs.first()?;
    let text = layout.text();
    let x = pure_rtl_line_x_for_index(paragraph, &text, byte_index)?;
    let mut position = layout.position_for_index(byte_index)?;
    position.x = layout.bounds().origin.x + x;
    Some(position)
}

fn preview_bounds_for_range(
    draft: &MarkdownDraft,
    preview_window: &PreviewWindow,
    layout: &TextLayout,
    range_utf16: Range<usize>,
) -> Option<Vec<Bounds<Pixels>>> {
    let range = preview_byte_range(draft, preview_window, layout, range_utf16)?;
    let text = layout.text();
    let line_height = layout.line_height();
    if text.is_empty() {
        let origin = layout.bounds().origin;
        return Some(vec![line_fragment_bounds(origin, origin, line_height)]);
    }
    if range.is_empty() {
        let position = rtl_caret_position(layout, range.start)
            .or_else(|| layout.position_for_index(range.start))?;
        return Some(vec![line_fragment_bounds(position, position, line_height)]);
    }

    let mut fragments: Vec<Bounds<Pixels>> = Vec::new();
    let mut paragraph_start = 0;
    let mut paragraph_y = layout.bounds().origin.y;
    for paragraph in layout.line_layouts() {
        let paragraph_end = paragraph_start + paragraph.len();
        let mut row_starts = vec![0];
        for boundary in paragraph.wrap_boundaries() {
            let glyph = &paragraph.runs()[boundary.run_ix].glyphs[boundary.glyph_ix];
            if glyph.index > *row_starts.last().unwrap() && glyph.index < paragraph.len() {
                row_starts.push(glyph.index);
            }
        }
        row_starts.push(paragraph.len());
        // One accessor for every x this paragraph contributes, so the mirror is
        // applied consistently to selection edges and the trailing-newline
        // fragment. It falls back to the unmirrored index for anything that is
        // not a pure-RTL unwrapped paragraph.
        let paragraph_text = &text[paragraph_start..paragraph_end];
        let line_x_for_index = |index| {
            pure_rtl_line_x_for_index(&paragraph, paragraph_text, index)
                .unwrap_or_else(|| paragraph.unwrapped_layout.x_for_index(index))
        };

        for (row_index, row) in row_starts.windows(2).enumerate() {
            let row_start = row[0];
            let row_end = row[1];
            let selected_start = range.start.max(paragraph_start + row_start);
            let selected_end = range.end.min(paragraph_start + row_end);
            if selected_start >= selected_end {
                continue;
            }
            let row_origin = gpui::point(
                layout.bounds().origin.x,
                paragraph_y + line_height * row_index,
            );
            let row_start_x = line_x_for_index(row_start);
            let start = gpui::point(
                row_origin.x + line_x_for_index(selected_start - paragraph_start) - row_start_x,
                row_origin.y,
            );
            let end = gpui::point(
                row_origin.x + line_x_for_index(selected_end - paragraph_start) - row_start_x,
                row_origin.y,
            );
            fragments.push(line_fragment_bounds(start, end, line_height));
        }

        let has_newline = paragraph_end < text.len();
        if has_newline && range.start <= paragraph_end && range.end > paragraph_end {
            let row_index = row_starts.len().saturating_sub(2);
            let row_start = *row_starts.get(row_index).unwrap_or(&0);
            let x = layout.bounds().origin.x + line_x_for_index(paragraph.len())
                - line_x_for_index(row_start);
            let y = paragraph_y + line_height * row_index;
            if let Some(fragment) = fragments
                .iter_mut()
                .rev()
                .find(|fragment| fragment.origin.y == y)
            {
                fragment.size.width += px(1.);
            } else {
                let end = gpui::point(x + px(1.), y);
                let start = gpui::point(x, y);
                fragments.push(line_fragment_bounds(start, end, line_height));
            }
        }

        paragraph_y += paragraph.size(line_height).height;
        paragraph_start = paragraph_end + usize::from(has_newline);
    }

    Some(fragments)
}

fn preview_index_for_point(
    draft: &MarkdownDraft,
    preview_window: &PreviewWindow,
    layout: &TextLayout,
    point: gpui::Point<Pixels>,
) -> Option<usize> {
    let preview = layout.text();
    // GPUI treats a wrapped line's bottom edge as belonging to the previous row,
    // and shaped glyph positions can land just before a byte boundary. Bias hit
    // testing by one pixel so caret positions round-trip across rows and glyphs.
    let point = gpui::point(point.x + px(1.), point.y + px(1.));
    let byte_offset = match layout.index_for_position(point) {
        Ok(index) | Err(index) => index.min(preview.len()),
    };
    if !preview.is_char_boundary(byte_offset) {
        return None;
    }
    preview_window
        .local_byte_range_to_global_utf16(draft, byte_offset..byte_offset)
        .ok()
        .map(|range| range.start)
}

fn scroll_preview_caret_into_view(
    layout: &TextLayout,
    scroll_handle: &ScrollHandle,
    byte_index: usize,
) -> bool {
    let Some(position) = layout.position_for_index(byte_index) else {
        return false;
    };
    let viewport = scroll_handle.bounds();
    if viewport.size.height <= px(0.) {
        return false;
    }

    let caret_bottom = position.y + layout.line_height();
    let adjustment = if position.y < viewport.top() {
        viewport.top() - position.y
    } else if caret_bottom > viewport.bottom() {
        viewport.bottom() - caret_bottom
    } else {
        px(0.)
    };
    if adjustment == px(0.) {
        return false;
    }

    let offset = scroll_handle.offset();
    let new_y = (offset.y + adjustment)
        .max(-scroll_handle.max_offset().y)
        .min(px(0.));
    if new_y == offset.y {
        return false;
    }

    scroll_handle.set_offset(gpui::point(offset.x, new_y));
    true
}

fn restore_preview_scroll_anchor(
    layout: &TextLayout,
    scroll_handle: &ScrollHandle,
    anchor: PreviewScrollAnchor,
) -> bool {
    let Some(position) = layout.position_for_index(anchor.local_byte_index) else {
        return false;
    };
    let viewport = scroll_handle.bounds();
    if viewport.size.height <= px(0.) {
        return false;
    }

    let offset = scroll_handle.offset();
    let new_y = (offset.y + anchor.target_y - position.y)
        .max(-scroll_handle.max_offset().y)
        .min(px(0.));
    if new_y == offset.y {
        return false;
    }

    scroll_handle.set_offset(gpui::point(offset.x, new_y));
    true
}

fn clamp_selection_to_preview_bytes(draft: &mut MarkdownDraft) -> Result<(), DraftError> {
    let selection = draft.selection_bytes();
    if selection.len() <= MAX_NATIVE_TEXT_QUERY_BYTES {
        return Ok(());
    }

    let reversed = draft.selection_reversed();
    let (start, end) = if reversed {
        let end = (selection.start + MAX_NATIVE_TEXT_QUERY_BYTES).min(draft.len_bytes());
        (
            selection.start,
            draft.nearest_boundary(end, BoundaryBias::Backward),
        )
    } else {
        let start = selection.end.saturating_sub(MAX_NATIVE_TEXT_QUERY_BYTES);
        (
            draft.nearest_boundary(start, BoundaryBias::Forward),
            selection.end,
        )
    };
    let utf16 = draft.byte_offset_to_utf16(start)?..draft.byte_offset_to_utf16(end)?;
    draft.set_selection_utf16_oriented(utf16, reversed)
}

impl OfflineShell {
    fn refresh_preview_window(&mut self) {
        self.preview_scroll_state.detached_from_selection = false;
        self.preview_scroll_state.pending_anchor = None;
        self.preview_scroll_state.generation = self.preview_scroll_state.generation.wrapping_add(1);

        if let Err(error) = clamp_selection_to_preview_bytes(&mut self.draft) {
            eprintln!("Failed to bound preview selection: {error:?}");
            return;
        }

        let previous = self.preview_window.clone();
        let last_full_window_start = self
            .draft
            .len_bytes()
            .saturating_sub(MAX_NATIVE_TEXT_QUERY_BYTES);
        let start = previous.bytes.start.min(last_full_window_start);
        let mut window = if start >= last_full_window_start {
            PreviewWindow::ending_at_draft_tail(&self.draft)
        } else {
            PreviewWindow::from_start(&self.draft, start)
        }
        .expect("preview window start remains inside the draft");
        let selection = self.draft.selection_utf16();
        let active_range = self
            .draft
            .marked_range_utf16()
            .map(|marked| marked.start.min(selection.start)..marked.end.max(selection.end))
            .unwrap_or(selection);
        if !window.contains_global_range(&self.draft, active_range.clone()) {
            window = PreviewWindow::for_global_range(&self.draft, active_range)
                .expect("bounded selection and composition must fit in a preview window");
        }
        self.preview_window = window;
        if self.preview_window.bytes != previous.bytes {
            self.preview_scroll_handle
                .set_offset(gpui::point(px(0.), px(0.)));
        }
    }

    fn shift_preview_window_at_scroll_boundary(&mut self, delta_y: Pixels) -> bool {
        if delta_y == px(0.) {
            return false;
        }

        // GPUI's bubble-phase scroll listener runs first; an out-of-range offset
        // here is the portion of this event that crossed the viewport boundary.
        let offset_y = self.preview_scroll_handle.offset().y;
        let max_offset_y = self.preview_scroll_handle.max_offset().y;
        let moving_forward = delta_y < px(0.);
        let crossed_boundary = if moving_forward {
            offset_y < -max_offset_y
        } else {
            offset_y > px(0.)
        };
        if !crossed_boundary {
            return false;
        }

        let previous = self.preview_window.clone();
        let last_full_window_start = self
            .draft
            .len_bytes()
            .saturating_sub(MAX_NATIVE_TEXT_QUERY_BYTES);
        if moving_forward && previous.bytes.end == self.draft.len_bytes() {
            return false;
        }
        let start = if moving_forward {
            previous
                .bytes
                .start
                .saturating_add(PREVIEW_WINDOW_SCROLL_STEP_BYTES)
                .min(last_full_window_start)
        } else {
            previous
                .bytes
                .start
                .saturating_sub(PREVIEW_WINDOW_SCROLL_STEP_BYTES)
        };
        if !moving_forward && start == previous.bytes.start {
            return false;
        }

        let next = if moving_forward && start >= last_full_window_start {
            PreviewWindow::ending_at_draft_tail(&self.draft)
        } else {
            PreviewWindow::from_start(&self.draft, start)
        }
        .expect("scroll-window start remains inside the draft");
        if next.bytes.start == previous.bytes.start {
            return false;
        }

        let previous_anchor_byte = if moving_forward {
            previous.bytes.len()
        } else {
            0
        };
        let Some(previous_anchor_position) =
            self.preview_layout.position_for_index(previous_anchor_byte)
        else {
            return false;
        };
        let global_anchor = if moving_forward {
            previous.utf16.end
        } else {
            previous.utf16.start
        };
        let Some(anchor_local_range) =
            next.global_utf16_range_to_local_bytes(&self.draft, global_anchor..global_anchor)
        else {
            return false;
        };

        self.preview_window = next;
        self.preview_scroll_handle
            .set_offset(gpui::point(px(0.), px(0.)));
        self.preview_scroll_state.detached_from_selection = true;
        self.preview_scroll_state.generation = self.preview_scroll_state.generation.wrapping_add(1);
        self.preview_scroll_state.pending_anchor = Some(PreviewScrollAnchor {
            local_byte_index: anchor_local_range.start,
            target_y: previous_anchor_position.y + delta_y,
        });
        true
    }

    fn preview_utf16_range(&self) -> Range<usize> {
        self.preview_window.utf16.clone()
    }

    fn preview_byte_range(&self, range_utf16: Range<usize>) -> Option<Range<usize>> {
        preview_byte_range(
            &self.draft,
            &self.preview_window,
            &self.preview_layout,
            range_utf16,
        )
    }

    fn preview_bounds_for_range(&self, range_utf16: Range<usize>) -> Option<Bounds<Pixels>> {
        preview_bounds_for_range(
            &self.draft,
            &self.preview_window,
            &self.preview_layout,
            range_utf16,
        )?
        .into_iter()
        .next()
    }

    fn preview_selection_bounds_for_range(&self, range_utf16: Range<usize>) -> Vec<Bounds<Pixels>> {
        preview_bounds_for_range(
            &self.draft,
            &self.preview_window,
            &self.preview_layout,
            range_utf16,
        )
        .unwrap_or_default()
    }

    fn preview_index_for_point(&self, point: gpui::Point<Pixels>) -> Option<usize> {
        preview_index_for_point(
            &self.draft,
            &self.preview_window,
            &self.preview_layout,
            point,
        )
    }
}

enum ImportOutcome {
    Cancelled,
    PickerFailed,
    InvalidSelection,
    Failed(MarkdownFileError),
    Imported(MarkdownDraft),
}

fn import_smoke_summary(outcome: &ImportOutcome) -> String {
    match outcome {
        ImportOutcome::Cancelled => "HOLONOMY_FILE_PICKER_IMPORT result=cancelled".into(),
        ImportOutcome::PickerFailed => "HOLONOMY_FILE_PICKER_IMPORT result=picker-failed".into(),
        ImportOutcome::Failed(MarkdownFileError::InvalidExtension) => {
            "HOLONOMY_FILE_PICKER_IMPORT result=invalid-extension".into()
        }
        ImportOutcome::Failed(_) => "HOLONOMY_FILE_PICKER_IMPORT result=failed".into(),
        ImportOutcome::InvalidSelection => {
            "HOLONOMY_FILE_PICKER_IMPORT result=invalid-selection".into()
        }
        ImportOutcome::Imported(draft) => format!(
            "HOLONOMY_FILE_PICKER_IMPORT result=imported bytes={}",
            draft.len_bytes()
        ),
    }
}

fn apply_import_outcome(draft: &mut MarkdownDraft, outcome: ImportOutcome) -> (String, bool) {
    match outcome {
        ImportOutcome::Cancelled => ("Import cancelled. The draft is unchanged.".into(), false),
        ImportOutcome::PickerFailed => (
            "Could not open the file picker. The draft is unchanged.".into(),
            false,
        ),
        ImportOutcome::InvalidSelection => (
            "Choose exactly one .md file. The draft is unchanged.".into(),
            false,
        ),
        ImportOutcome::Failed(error) => (import_error_status(&error), false),
        ImportOutcome::Imported(imported) => {
            let bytes = imported.len_bytes();
            *draft = imported;
            (
                format!("Imported Markdown into the in-memory draft ({bytes} bytes)."),
                true,
            )
        }
    }
}

fn import_error_status(error: &MarkdownFileError) -> String {
    match error {
        MarkdownFileError::InvalidExtension => {
            "Only .md files can be imported. The draft is unchanged.".into()
        }
        MarkdownFileError::InvalidUtf8 => {
            "The selected file is not valid UTF-8. The draft is unchanged.".into()
        }
        MarkdownFileError::ExceedsLimit => format!(
            "The .md file exceeds the prototype's {} limit. The draft is unchanged.",
            format_byte_cap(MAX_MARKDOWN_FILE_BYTES)
        ),
        MarkdownFileError::InvalidTarget => {
            "The selected path is not a regular file. The draft is unchanged.".into()
        }
        MarkdownFileError::Io(kind) => {
            format!("Could not read the .md file ({kind:?}). The draft is unchanged.")
        }
        _ => "Could not import that .md file. The draft is unchanged.".into(),
    }
}

fn begin_import(view: Entity<OfflineShell>, window: &mut Window, app: &mut App) {
    if view.read(app).file_operation_in_progress {
        return;
    }

    let receiver = app.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: Some("Import Markdown".into()),
        extensions: Some(vec!["md".into()]),
    });
    let window_handle = window.window_handle();
    view.update(app, |shell, cx| {
        shell.file_operation_in_progress = true;
        shell.document_status = "Choose one .md file to import.".into();
        cx.notify();

        cx.spawn(async move |weak_view, async_cx| {
            let outcome = match receiver.await {
                Err(_) | Ok(Err(_)) => ImportOutcome::PickerFailed,
                Ok(Ok(None)) => ImportOutcome::Cancelled,
                Ok(Ok(Some(paths))) if paths.len() != 1 => ImportOutcome::InvalidSelection,
                Ok(Ok(Some(mut paths))) => {
                    let path = paths.pop().expect("single selected path was checked");
                    let file_name = safe_markdown_file_name(&path);
                    match async_cx
                        .background_executor()
                        .spawn(async move { read_markdown_file(&path) })
                        .await
                    {
                        Err(error) => ImportOutcome::Failed(error),
                        Ok(imported) => {
                            let needs_confirmation = match weak_view.update(
                                async_cx,
                                |shell, _| {
                                    !shell.draft.is_empty()
                                        && !contents_equal(&shell.draft, &imported)
                                            .expect("both drafts are in-memory and in range")
                                },
                            ) {
                                Ok(needs_confirmation) => needs_confirmation,
                                Err(_) => return,
                            };

                            let confirmed = if needs_confirmation {
                                let detail = format!(
                                    "Importing ‘{file_name}’ will replace the entire in-memory draft. Export the current text first if you want to keep it."
                                );
                                let confirmation = async_cx.update_window(
                                    window_handle,
                                    |_, window, app| {
                                        window.prompt(
                                            PromptLevel::Warning,
                                            "Replace the current draft?",
                                            Some(&detail),
                                            &[
                                                PromptButton::cancel("Keep current draft"),
                                                PromptButton::ok("Replace draft"),
                                            ],
                                            app,
                                        )
                                    },
                                );
                                match confirmation {
                                    Ok(receiver) => matches!(receiver.await, Ok(1)),
                                    Err(_) => false,
                                }
                            } else {
                                true
                            };

                            if confirmed {
                                ImportOutcome::Imported(imported)
                            } else {
                                ImportOutcome::Cancelled
                            }
                        }
                    }
                }
            };

            if std::env::var_os("HOLONOMY_FILE_PICKER_SMOKE").is_some() {
                println!("{}", import_smoke_summary(&outcome));
                let _ = async_cx.update(|cx| cx.quit());
                return;
            }

            let update = weak_view.update(async_cx, |shell, cx| {
                let (status, imported) = apply_import_outcome(&mut shell.draft, outcome);
                shell.file_operation_in_progress = false;
                shell.document_status = status;
                if imported {
                    shell.refresh_preview_window();
                }
                cx.notify();
                (shell.focus_handle.clone(), imported)
            });
            if let Ok((focus_handle, imported)) = update {
                let _ = async_cx.update_window(window_handle, |_, window, app| {
                    window.focus(&focus_handle, app);
                    if imported {
                        window.notify_text_input_changed(&focus_handle);
                        window.notify_text_selection_changed(&focus_handle);
                    }
                });
            }
        })
        .detach();
    });
}

enum ExportOutcome {
    Cancelled,
    PickerFailed,
    Failed(MarkdownFileError),
    Saved(usize),
    SavedPermissionsNotPreserved(usize),
}

fn export_write_outcome(
    bytes: usize,
    result: Result<ExportWriteOutcome, MarkdownFileError>,
) -> ExportOutcome {
    match result {
        Ok(ExportWriteOutcome::Saved) => ExportOutcome::Saved(bytes),
        Ok(ExportWriteOutcome::PermissionsNotPreserved) => {
            ExportOutcome::SavedPermissionsNotPreserved(bytes)
        }
        Err(error) => ExportOutcome::Failed(error),
    }
}

fn export_smoke_summary(outcome: &ExportOutcome) -> String {
    match outcome {
        ExportOutcome::Cancelled => "HOLONOMY_FILE_PICKER_EXPORT result=cancelled".into(),
        ExportOutcome::PickerFailed => "HOLONOMY_FILE_PICKER_EXPORT result=picker-failed".into(),
        ExportOutcome::Failed(_) => "HOLONOMY_FILE_PICKER_EXPORT result=failed".into(),
        ExportOutcome::Saved(bytes) => {
            format!("HOLONOMY_FILE_PICKER_EXPORT result=saved bytes={bytes}")
        }
        ExportOutcome::SavedPermissionsNotPreserved(bytes) => format!(
            "HOLONOMY_FILE_PICKER_EXPORT result=saved-permissions-not-preserved bytes={bytes}"
        ),
    }
}

fn apply_export_outcome(shell: &mut OfflineShell, outcome: ExportOutcome) {
    shell.file_operation_in_progress = false;
    shell.document_status = match outcome {
        ExportOutcome::Cancelled => "Export cancelled. No file was written.".into(),
        ExportOutcome::PickerFailed => {
            "Could not open the save picker. No file was written.".into()
        }
        ExportOutcome::Failed(error) => export_error_status(&error),
        ExportOutcome::Saved(bytes) => format!(
            "Exported a Markdown snapshot ({bytes} bytes). This prototype does not track saved state."
        ),
        ExportOutcome::SavedPermissionsNotPreserved(bytes) => format!(
            "Exported a Markdown snapshot ({bytes} bytes), but could not preserve the existing file permissions."
        ),
    };
}

fn export_error_status(error: &MarkdownFileError) -> String {
    match error {
        MarkdownFileError::InvalidExtension => {
            "Export requires a .md file name. Nothing was written.".into()
        }
        MarkdownFileError::InvalidFileName => "Choose a file name. Nothing was written.".into(),
        MarkdownFileError::ExceedsLimit => format!(
            "The draft exceeds the prototype's {} export limit. Nothing was written.",
            format_byte_cap(MAX_MARKDOWN_FILE_BYTES)
        ),
        MarkdownFileError::InvalidTarget => {
            "The selected destination is not a regular file. Nothing was written.".into()
        }
        MarkdownFileError::OverwriteRequired => {
            "That .md file already exists. Nothing was overwritten; choose it again to confirm."
                .into()
        }
        MarkdownFileError::OverwriteTargetChanged => {
            "The confirmed overwrite target changed. Nothing was written.".into()
        }
        MarkdownFileError::Io(kind) => {
            format!("Local file I/O failed ({kind:?}). Nothing was written.")
        }
        MarkdownFileError::InvalidUtf8 => {
            "The export text is not valid UTF-8. Nothing was written.".into()
        }
    }
}

fn begin_export(view: Entity<OfflineShell>, window: &mut Window, app: &mut App) {
    if view.read(app).file_operation_in_progress {
        return;
    }

    let directory = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let receiver = app.prompt_for_new_path(&directory, Some("Untitled.md"));
    let window_handle = window.window_handle();
    view.update(app, |shell, cx| {
        // Sanctioned transfer point: the whole document, once, to hand to the
        // file. Bounded windows internally; not a paint or edit path.
        let source = flatten_for_transfer(&shell.draft).expect("draft export is in range");
        shell.file_operation_in_progress = true;
        shell.document_status = "Choose a destination for the .md export.".into();
        cx.notify();

        cx.spawn(async move |weak_view, async_cx| {
            let outcome = match receiver.await {
                Err(_) | Ok(Err(_)) => ExportOutcome::PickerFailed,
                Ok(Ok(None)) => ExportOutcome::Cancelled,
                Ok(Ok(Some(selected_path))) => match normalize_export_path(&selected_path) {
                    Err(error) => ExportOutcome::Failed(error),
                    Ok(path) => {
                        let target_path = path.clone();
                        match async_cx
                            .background_executor()
                            .spawn(async move { inspect_export_target(&target_path) })
                            .await
                        {
                            Err(error) => ExportOutcome::Failed(error),
                            Ok(ExportTargetState::Missing) => {
                                let bytes = source.len();
                                let result = async_cx
                                    .background_executor()
                                    .spawn(async move {
                                        write_markdown_file(&path, &source, false)
                                    })
                                    .await;
                                export_write_outcome(bytes, result)
                            }
                            Ok(ExportTargetState::ExistingFile) => {
                                let file_name = safe_markdown_file_name(&path);
                                let detail = format!(
                                    "‘{file_name}’ already exists. Replace its contents with this draft? It will only be overwritten if you choose Overwrite."
                                );
                                let confirmation = async_cx.update_window(
                                    window_handle,
                                    |_, window, app| {
                                        window.prompt(
                                            PromptLevel::Warning,
                                            "Overwrite existing Markdown file?",
                                            Some(&detail),
                                            &[
                                                PromptButton::cancel("Cancel"),
                                                PromptButton::ok("Overwrite"),
                                            ],
                                            app,
                                        )
                                    },
                                );
                                let overwrite = match confirmation {
                                    Ok(receiver) => matches!(receiver.await, Ok(1)),
                                    Err(_) => false,
                                };
                                if !overwrite {
                                    ExportOutcome::Cancelled
                                } else {
                                    let bytes = source.len();
                                    let result = async_cx
                                        .background_executor()
                                        .spawn(async move {
                                            write_markdown_file(&path, &source, true)
                                        })
                                        .await;
                                    export_write_outcome(bytes, result)
                                }
                            }
                        }
                    }
                },
            };

            if std::env::var_os("HOLONOMY_FILE_PICKER_SMOKE").is_some() {
                println!("{}", export_smoke_summary(&outcome));
                let _ = async_cx.update(|cx| cx.quit());
                return;
            }

            if let Ok(focus_handle) = weak_view.update(async_cx, |shell, cx| {
                apply_export_outcome(shell, outcome);
                cx.notify();
                shell.focus_handle.clone()
            }) {
                let _ = async_cx.update_window(window_handle, |_, window, app| {
                    window.focus(&focus_handle, app);
                });
            }
        })
        .detach();
    });
}

fn has_wavefunction_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("wavefunction"))
}

/// Export-style path normalization for protected creation: a selected path
/// with a different extension is refused (not silently rewritten), an
/// extensionless name gains `.wavefunction`.
fn normalize_wavefunction_path(path: &Path) -> Result<PathBuf, MarkdownFileError> {
    match path.extension() {
        Some(extension)
            if extension
                .to_str()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("wavefunction")) =>
        {
            Ok(path.to_path_buf())
        }
        Some(_) => Err(MarkdownFileError::InvalidExtension),
        None => {
            let file_name = path.file_name().ok_or(MarkdownFileError::InvalidFileName)?;
            let mut file_name = file_name.to_os_string();
            file_name.push(".wavefunction");
            let mut normalized = path.to_path_buf();
            normalized.set_file_name(file_name);
            Ok(normalized)
        }
    }
}

fn begin_wavefunction_open(view: Entity<OfflineShell>, window: &mut Window, app: &mut App) {
    if view.read(app).file_operation_in_progress {
        return;
    }
    let receiver = app.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: Some("Open protected document".into()),
        extensions: Some(vec!["wavefunction".into()]),
    });
    view.update(app, |shell, cx| {
        shell.file_operation_in_progress = true;
        shell.document_status = "Choose one .wavefunction file to open.".into();
        cx.notify();
        cx.spawn(async move |weak_view, async_cx| {
            let _ = window;
            let picked = match receiver.await {
                Ok(Ok(Some(mut paths))) if paths.len() == 1 => Some(paths.pop().expect("checked")),
                _ => None,
            };
            let _ = weak_view.update(async_cx, |shell, cx| {
                shell.file_operation_in_progress = false;
                match picked {
                    Some(path) if has_wavefunction_extension(&path) => {
                        shell.begin_passphrase_prompt(PendingProtected::Open { path });
                    }
                    Some(_) => {
                        shell.document_status =
                            "Only .wavefunction files can be opened this way. The draft is unchanged."
                                .into();
                    }
                    None => {
                        shell.document_status =
                            "Open cancelled. The draft is unchanged.".into();
                    }
                }
                cx.notify();
            });
        })
        .detach();
    });
}

fn begin_wavefunction_create(view: Entity<OfflineShell>, window: &mut Window, app: &mut App) {
    if view.read(app).file_operation_in_progress {
        return;
    }
    let _ = window;
    let directory = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let receiver = app.prompt_for_new_path(&directory, Some("Untitled.wavefunction"));
    view.update(app, |shell, cx| {
        shell.file_operation_in_progress = true;
        shell.document_status =
            "Choose a name for the new protected document.".into();
        cx.notify();
        cx.spawn(async move |weak_view, async_cx| {
            let picked = match receiver.await {
                Ok(Ok(Some(path))) => Some(path),
                _ => None,
            };
            let _ = weak_view.update(async_cx, |shell, cx| {
                shell.file_operation_in_progress = false;
                match picked {
                    Some(path) => match normalize_wavefunction_path(&path) {
                        Ok(path) => {
                            shell.begin_passphrase_prompt(PendingProtected::Create { path });
                        }
                        Err(MarkdownFileError::InvalidExtension) => {
                            shell.document_status =
                                "Protected documents must use the .wavefunction extension. Nothing was created."
                                    .into();
                        }
                        Err(_) => {
                            shell.document_status =
                                "Could not use that name for a protected document. Nothing was created."
                                    .into();
                        }
                    },
                    None => {
                        shell.document_status =
                            "Creation cancelled. The draft is unchanged.".into();
                    }
                }
                cx.notify();
            });
        })
        .detach();
    });
}

/// User-visible wording for protected-document outcomes. This table is a claim
/// surface (runbook §6): each sentence is used only in the situation its
/// `StoreError` variant actually represents, and the words "Encrypted",
/// "durable across power loss", and "post-quantum" are never used.
fn store_error_status(error: &StoreError) -> String {
    match error {
        StoreError::Conflict { .. } => "This document changed outside the app.".into(),
        StoreError::NewerVersion { .. } => {
            "This file was written by a newer version — update the app.".into()
        }
        StoreError::Locked { .. } => "Another window has this open.".into(),
        StoreError::UnsavedChanges => {
            "Save your changes first. The protected document on disk is unchanged.".into()
        }
        StoreError::NoDocument => "No protected document is open.".into(),
        StoreError::TooLarge { .. } => {
            "This file is larger than this build can open. It was not modified.".into()
        }
        StoreError::NeedsRecovery { discarded } => {
            format!("Recovered up to your last save; {discarded} bytes were discarded")
        }
        StoreError::Io { .. } | StoreError::Format(_) | StoreError::Publish(_) => {
            "Could not complete that protected-document operation. Your draft is unchanged.".into()
        }
    }
}

impl OfflineShell {
    /// Keep the store's draft view in sync with the editor buffer so
    /// `is_dirty`/`save_compacted` refusal reflect what the user sees.
    fn sync_protected_draft(&mut self) {
        if let Some(protected) = &mut self.protected {
            let current = flatten_for_transfer(&self.draft).expect("draft sync is in range");
            protected.store.set_draft(current);
        }
    }

    /// Open an existing `.wavefunction` under its exclusive lock. The draft is
    /// replaced only after the store has authenticated the file; on any error
    /// the current draft and any previously open document are untouched.
    ///
    /// Cap decision (runbook §6): a `.wavefunction` open does **not** inherit
    /// the `.md` import's extension rule, and the store's own
    /// `StoreError::TooLarge` (64 MiB) governs file size. But this shell's
    /// editor draft is hard-bounded at 10 MiB, so a document whose text does
    /// not fit the draft is refused whole — never truncated into the draft
    /// (silently truncating at the cap would be a data-loss bug).
    fn open_protected(&mut self, path: PathBuf, passphrase: &[u8]) -> String {
        let lock = match Lock::try_exclusive(&path) {
            Ok(lock) => lock,
            Err(error) => return store_error_status(&error),
        };
        let (store, recovered_discarded) = match Store::open(&path, passphrase) {
            Ok(store) => (store, 0usize),
            Err(StoreError::NeedsRecovery { .. }) => {
                match Store::open_recovering(&path, passphrase) {
                    Ok((store, discarded)) => (store, discarded),
                    Err(error) => return store_error_status(&error),
                }
            }
            Err(error) => return store_error_status(&error),
        };
        if store.text().len() > MAX_MARKDOWN_FILE_BYTES {
            return format!(
                "This protected document's text is larger than the {} this prototype editor can display. It was not truncated and the draft is unchanged.",
                format_byte_cap(MAX_MARKDOWN_FILE_BYTES)
            );
        }
        let text = store.text().to_owned();
        self.draft = MarkdownDraft::from_markdown(&text)
            .expect("length checked against the draft limit above");
        self.protected = Some(ProtectedDocument { store, _lock: lock });
        self.refresh_preview_window();
        if recovered_discarded > 0 {
            store_error_status(&StoreError::NeedsRecovery {
                discarded: recovered_discarded,
            })
        } else {
            "Opened the protected document.".into()
        }
    }

    /// Create a new `.wavefunction` at `path` holding the current draft.
    /// `Store::create` refuses to clobber an existing file; that refusal is
    /// surfaced, never overwritten. The lock is taken immediately after
    /// creation and kept with the store.
    fn create_protected(&mut self, path: PathBuf, passphrase: &[u8]) -> String {
        // Sanctioned transfer point: a new protected document needs the whole
        // text. `Store::create_locked` still takes a `String`, so this is the
        // §5 option (b) shape — named, single, and not reachable from paint.
        let text = flatten_for_transfer(&self.draft).expect("draft create is in range");
        // One call claims the path and takes the lock: locking separately
        // after creation left a create-create race window (see
        // `Store::create_locked`).
        let (store, lock) = match Store::create_locked(&path, passphrase, &text) {
            Ok(pair) => pair,
            Err(error) => return store_error_status(&error),
        };
        self.protected = Some(ProtectedDocument { store, _lock: lock });
        "Created and saved the protected document.".into()
    }

    /// Save by appending only the text added after the last saved state.
    /// `Store::save_appended` is append-only by format design, so an edit
    /// *before* the last saved text cannot be represented without rewriting
    /// history; that case is refused honestly (the on-disk document and the
    /// store's saved state are left exactly as they were) rather than silently
    /// dropping the edit or rewriting the file.
    fn save_protected(&mut self) -> String {
        let Some(protected) = &mut self.protected else {
            return store_error_status(&StoreError::NoDocument);
        };
        let current = flatten_for_transfer(&self.draft).expect("draft save is in range");
        let saved = protected.store.saved_text().to_owned();
        let Some(suffix) = current.strip_prefix(&saved) else {
            protected.store.set_draft(current);
            return "This prototype saves a protected document by appending new text only. \
                    Changes made before the last saved text cannot be saved yet; the \
                    protected document on disk is unchanged."
                .into();
        };
        let suffix = suffix.to_owned();
        match protected.store.save_appended(&suffix) {
            // "Saved" only after the save call returns Ok (runbook wording table).
            Ok(()) => "Saved.".into(),
            Err(error) => store_error_status(&error),
        }
    }

    /// Compact (fresh keys/file) the saved text. Refuses — via the store —
    /// while the draft differs from the saved text; that refusal is surfaced.
    fn compact_protected(&mut self) -> String {
        self.sync_protected_draft();
        let Some(protected) = &mut self.protected else {
            return store_error_status(&StoreError::NoDocument);
        };
        match protected.store.save_compacted() {
            Ok(()) => "Compacted into a fresh protected document. Saved.".into(),
            Err(error) => store_error_status(&error),
        }
    }

    /// Change the passphrase (fresh salt; every record re-sealed under the
    /// new header by the store). Distinct from epoch rotation below, which
    /// keeps the same passphrase.
    fn change_protected_passphrase(&mut self, new_passphrase: &[u8]) -> String {
        let Some(protected) = &mut self.protected else {
            return store_error_status(&StoreError::NoDocument);
        };
        match protected.store.save_passphrase_changed(new_passphrase) {
            Ok(()) => "Passphrase changed and saved.".into(),
            Err(error) => store_error_status(&error),
        }
    }

    /// Advance the record-key epoch under the same passphrase (`save_rekeyed`
    /// rotates record keys only; it is not a passphrase change).
    fn rekey_protected(&mut self) -> String {
        let Some(protected) = &mut self.protected else {
            return store_error_status(&StoreError::NoDocument);
        };
        match protected.store.save_rekeyed() {
            Ok(()) => "Record keys rotated and saved.".into(),
            Err(error) => store_error_status(&error),
        }
    }

    /// Apply one keystroke to the passphrase prompt while
    /// `pending_protected` is set. Returns `true` when the key was consumed by
    /// the prompt (the caller then stops propagation and repaints).
    /// `Enter` submits (creation needs the same passphrase twice), `Escape`
    /// cancels and clears the typed passphrase.
    fn apply_passphrase_key(&mut self, key: &str) -> bool {
        if self.pending_protected.is_none() {
            return false;
        }
        match key {
            "escape" => {
                self.pending_protected = None;
                self.passphrase_input = MarkdownDraft::new();
                self.first_passphrase.clear();
                self.document_status = "Passphrase entry cancelled. The draft is unchanged.".into();
                true
            }
            "enter" => {
                self.submit_passphrase();
                true
            }
            "backspace" => {
                let selection = self.passphrase_input.selection_utf16();
                let _ = self.passphrase_input.delete_backward();
                let _ = selection;
                true
            }
            _ if key.chars().count() == 1 => {
                let selection = self.passphrase_input.selection_utf16();
                let replaced_bytes = self
                    .passphrase_input
                    .utf16_range_to_bytes(selection.clone())
                    .map(|range| range.len())
                    .unwrap_or(0);
                let projected = self.passphrase_input.len_bytes() - replaced_bytes + key.len();
                if projected > MAX_PASSPHRASE_BYTES {
                    // Refused, not truncated: silently dropping the tail of a
                    // passphrase would produce a document nobody can reopen.
                    self.document_status = format!(
                        "The passphrase is limited to {MAX_PASSPHRASE_BYTES} bytes. \
                         Nothing was added."
                    );
                    return true;
                }
                let _ = self.passphrase_input.replace_utf16_range(selection, key);
                true
            }
            _ => true,
        }
    }

    fn submit_passphrase(&mut self) {
        let Some(pending) = self.pending_protected.take() else {
            return;
        };
        // Bounded by `MAX_PASSPHRASE_BYTES`, so this is one window rather than a
        // whole-document read that merely happens to be small.
        let entered = self
            .passphrase_input
            .window(0, MAX_NATIVE_TEXT_QUERY_BYTES)
            .expect("the passphrase field is capped below one window");
        self.passphrase_input = MarkdownDraft::new();
        match pending {
            PendingProtected::Open { path } => {
                self.first_passphrase.clear();
                self.document_status = self.open_protected(path, entered.as_bytes());
            }
            PendingProtected::Create { path } => {
                if entered.is_empty() {
                    self.pending_protected = Some(PendingProtected::Create { path });
                    self.document_status =
                        "The passphrase must not be empty. Nothing was created.".into();
                    return;
                }
                if self.first_passphrase.is_empty() {
                    self.first_passphrase = entered;
                    self.pending_protected = Some(PendingProtected::Create { path });
                    self.document_status =
                        "Enter the same passphrase again to create the protected document.".into();
                    return;
                }
                let first = std::mem::take(&mut self.first_passphrase);
                if first != entered {
                    self.document_status =
                        "The two passphrases did not match. Nothing was created.".into();
                    return;
                }
                self.document_status = self.create_protected(path, entered.as_bytes());
            }
            PendingProtected::ChangePassphrase => {
                if entered.is_empty() {
                    self.pending_protected = Some(PendingProtected::ChangePassphrase);
                    self.document_status =
                        "The new passphrase must not be empty. The passphrase is unchanged.".into();
                    return;
                }
                if self.first_passphrase.is_empty() {
                    self.first_passphrase = entered;
                    self.pending_protected = Some(PendingProtected::ChangePassphrase);
                    self.document_status =
                        "Enter the same new passphrase again to change it.".into();
                    return;
                }
                let first = std::mem::take(&mut self.first_passphrase);
                if first != entered {
                    self.document_status =
                        "The two new passphrases did not match. The passphrase is unchanged."
                            .into();
                    return;
                }
                self.document_status = self.change_protected_passphrase(entered.as_bytes());
            }
        }
    }

    fn begin_passphrase_prompt(&mut self, pending: PendingProtected) {
        self.pending_protected = Some(pending);
        self.passphrase_input = MarkdownDraft::new();
        self.first_passphrase.clear();
        self.document_status =
            "Enter the passphrase, then press Enter. Esc cancels; nothing is opened or created until the passphrase is confirmed."
                .into();
    }
}

impl OfflineShell {
    /// Open the Find field with focus, seeding it from a non-empty selection.
    ///
    /// Seeding is what keeps the old selection-driven flow working: select a
    /// phrase, press Ctrl+F, and the field starts with that phrase. A dragged
    /// selection longer than the query limit is not seeded — it would be refused
    /// by the field on the first keystroke anyway.
    fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.search_open {
            let selection = self.draft.selection_bytes();
            if !selection.is_empty()
                && selection.len() <= MAX_SEARCH_QUERY_BYTES
                && let Ok(text) = self.draft.window(selection.start, selection.len())
            {
                self.search_input = MarkdownDraft::new();
                let _ = self.search_input.replace_range(0..0, &text);
            }
            self.search_open = true;
        }
        // Opening is the other moment the query can change (seeding from the
        // selection), so the count is refreshed here too rather than in render.
        self.refresh_search_match_count();
        window.focus(&self.search_focus_handle, cx);
        cx.notify();
    }

    /// Recompute the cached match count from the current query.
    ///
    /// The only two callers are the ones that can change the query: opening the
    /// field and pressing a key in it. Nothing on the paint path calls this.
    fn refresh_search_match_count(&mut self) {
        let query = self.search_query();
        self.search_match_count = if self.search_open && !query.is_empty() {
            Some(self.draft.count_matches(&query, SEARCH_MATCH_DISPLAY_LIMIT))
        } else {
            None
        };
    }

    /// Close the field and hand the keyboard back to the editor.
    ///
    /// The query is kept so reopening recalls it; the match count is dropped
    /// because it belongs to a field that is no longer visible.
    fn close_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search_open = false;
        self.search_match_count = None;
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn search_query(&self) -> String {
        self.search_input
            .window(0, MAX_NATIVE_TEXT_QUERY_BYTES)
            .unwrap_or_default()
    }

    /// The count to show beside the field. A pure cache read.
    ///
    /// This is called from `render`, so it must not scan. The scan is O(document)
    /// and runs in [`Self::apply_search_key`] on the keystroke that changed the
    /// query — `SEARCH_MATCH_DISPLAY_LIMIT` caps it so a query of "e" in a 10 MiB
    /// document does not walk the whole file on every keypress. An earlier
    /// version filled this cache lazily from here, which meant the scan really did
    /// happen inside `render`; the transfer-boundary guard is what caught the
    /// discrepancy between the comment and the code.
    fn search_match_status(&self) -> String {
        if !self.search_open {
            return String::new();
        }
        let query = self.search_query();
        if query.is_empty() {
            return String::new();
        }
        let (hits, capped) = self.search_match_count.unwrap_or((0, false));
        if hits == 0 {
            return "No matches".into();
        }
        if capped {
            // A capped scan knows a lower bound, not a total. Saying "at least"
            // is the difference between a helpful indicator and a wrong one.
            format!("At least {hits} matches")
        } else {
            format!("{hits} matches")
        }
    }

    /// Find the next/previous match for the current query, or the selection's
    /// text when the query field has never been used.
    fn find_with_query(&mut self, previous: bool) -> bool {
        let query = self.search_query();
        let found = if query.is_empty() {
            if previous {
                self.draft.find_previous_selected_text()
            } else {
                self.draft.find_next_selected_text()
            }
        } else {
            self.draft.find_query(&query, previous)
        };
        if found {
            self.refresh_preview_window();
        }
        found
    }

    /// Apply one keystroke to the Find field. Returns `true` when consumed.
    ///
    /// `Enter` steps to the next match and `Shift+Enter` to the previous one;
    /// `Escape` closes the field. Both keep the query so the user can keep
    /// pressing Enter.
    fn apply_search_key(
        &mut self,
        key: &str,
        shift: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let query_before = self.search_query();
        let consumed = self.apply_search_key_inner(key, shift, window, cx);
        // Recount here and only here. Doing it lazily from `render` would put the
        // scan on the paint path, which is the one thing this field must not do.
        if consumed && self.search_open && self.search_query() != query_before {
            self.refresh_search_match_count();
        }
        consumed
    }

    fn apply_search_key_inner(
        &mut self,
        key: &str,
        shift: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.search_open {
            return false;
        }
        match key {
            "escape" => {
                self.close_search(window, cx);
                true
            }
            "enter" => {
                let changed = self.find_with_query(shift);
                if changed {
                    window.notify_text_selection_changed(&self.focus_handle);
                }
                cx.notify();
                true
            }
            "backspace" => {
                let _ = self.search_input.delete_backward();
                cx.notify();
                true
            }
            "delete" => {
                let _ = self.search_input.delete_forward();
                cx.notify();
                true
            }
            "left" => {
                self.search_input.move_selection_by_grapheme(false, shift);
                cx.notify();
                true
            }
            "right" => {
                self.search_input.move_selection_by_grapheme(true, shift);
                cx.notify();
                true
            }
            "home" => {
                self.search_input
                    .move_selection_to_line_boundary(false, shift);
                cx.notify();
                true
            }
            "end" => {
                self.search_input
                    .move_selection_to_line_boundary(true, shift);
                cx.notify();
                true
            }
            _ if key.chars().count() == 1 => {
                let selection = self.search_input.selection_utf16();
                let replaced_bytes = self
                    .search_input
                    .utf16_range_to_bytes(selection.clone())
                    .map(|range| range.len())
                    .unwrap_or(0);
                let projected = self.search_input.len_bytes() - replaced_bytes + key.len();
                if projected > MAX_SEARCH_QUERY_BYTES {
                    // Refused, not truncated: a silently shortened query would
                    // search for something the user did not type.
                    self.document_status = format!(
                        "The Find query is limited to {MAX_SEARCH_QUERY_BYTES} bytes. \
                         Nothing was added."
                    );
                    return true;
                }
                let _ = self.search_input.replace_utf16_range(selection, key);
                cx.notify();
                true
            }
            _ => true,
        }
    }
}

impl EntityInputHandler for OfflineShell {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let (actual, text) =
            native_text_for_preview_window_range(&self.draft, &self.preview_window, range).ok()?;
        *adjusted_range = Some(actual);
        Some(text)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let range = self.draft.selection_utf16();
        self.preview_byte_range(range.clone())?;
        Some(UTF16Selection {
            range,
            reversed: self.draft.selection_reversed(),
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.draft
            .marked_range_utf16()
            .filter(|range| self.preview_byte_range(range.clone()).is_some())
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.draft.unmark_text();
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = native_replacement_range(&self.draft, range);
        if std::env::var_os("HOLONOMY_NATIVE_ACCESSIBILITY_LIMIT_SMOKE").is_some() {
            println!("HOLONOMY_BOUNDARY_INPUT_CALLBACK");
        }
        if self.preview_byte_range(range.clone()).is_some()
            && replace_native_text(&mut self.draft, &self.preview_window, Some(range), text).is_ok()
        {
            self.refresh_preview_window();
            if std::env::var_os("HOLONOMY_NATIVE_INPUT_SMOKE").is_some() {
                // Smoke diagnostics expose lengths/ranges only, never Markdown source.
                println!("HOLONOMY_NATIVE_TEXT {}", native_text_summary(&self.draft));
                if text.contains('\n') {
                    println!(
                        "HOLONOMY_NATIVE_NEWLINE {}",
                        native_text_summary(&self.draft)
                    );
                }
            }
            window.notify_text_input_changed(&self.focus_handle);
            window.notify_text_selection_changed(&self.focus_handle);
            cx.notify();
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        new_text: &str,
        new_selected_range: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = native_replacement_range(&self.draft, range);
        if std::env::var_os("HOLONOMY_NATIVE_ACCESSIBILITY_LIMIT_SMOKE").is_some() {
            println!("HOLONOMY_BOUNDARY_INPUT_CALLBACK");
        }
        if self.preview_byte_range(range.clone()).is_some()
            && replace_and_mark_native_text(
                &mut self.draft,
                &self.preview_window,
                Some(range),
                new_text,
                new_selected_range,
            )
            .is_ok()
        {
            self.refresh_preview_window();
            if std::env::var_os("HOLONOMY_NATIVE_INPUT_SMOKE").is_some() {
                println!(
                    "HOLONOMY_NATIVE_MARKED {}",
                    native_text_summary(&self.draft)
                );
            }
            window.notify_text_input_changed(&self.focus_handle);
            window.notify_text_selection_changed(&self.focus_handle);
            cx.notify();
        }
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        _element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let bounds = self.preview_bounds_for_range(range_utf16.clone());
        if std::env::var_os("HOLONOMY_NATIVE_XIM_SMOKE").is_some() {
            if let Some(bounds) = bounds.as_ref() {
                println!(
                    "HOLONOMY_NATIVE_IME_BOUNDS range={}..{} x={} y={} width={} height={}",
                    range_utf16.start,
                    range_utf16.end,
                    u32::from(bounds.origin.x),
                    u32::from(bounds.origin.y),
                    u32::from(bounds.size.width),
                    u32::from(bounds.size.height)
                );
            }
        }
        bounds
    }

    fn selection_bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        _element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Vec<Bounds<Pixels>> {
        self.preview_selection_bounds_for_range(range_utf16)
    }

    fn character_index_for_point(
        &mut self,
        point: gpui::Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        self.preview_index_for_point(point)
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let next_window = if self
            .preview_window
            .contains_global_range(&self.draft, range_utf16.clone())
        {
            Some(self.preview_window.clone())
        } else {
            PreviewWindow::for_global_range(&self.draft, range_utf16.clone()).ok()
        };
        if let Some(next_window) = next_window {
            if next_window.bytes != self.preview_window.bytes {
                self.preview_scroll_handle
                    .set_offset(gpui::point(px(0.), px(0.)));
            }
            self.preview_window = next_window;
            if self.draft.set_selection_utf16(range_utf16).is_ok() {
                self.refresh_preview_window();
                window.notify_text_selection_changed(&self.focus_handle);
                cx.notify();
            }
        }
    }

    fn text_length_utf16(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.draft.len_utf16())
    }

    fn text_input_editable_range(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        Some(self.preview_utf16_range())
    }
}

impl Render for OfflineShell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.preview_scroll_state.detached_from_selection {
            self.refresh_preview_window();
        }
        let view = cx.entity();
        let focus_handle = self.focus_handle.clone();
        let preview_scroll_handle = self.preview_scroll_handle.clone();
        let source = accessibility_preview_value(&self.draft, &self.preview_window);
        // The toolbar's pressed state is computed from the same snapshot the rest
        // of this render pass reads; `self` is not available inside the element
        // closures below.
        let bold_active =
            format_action_active(&self.draft, &self.preview_window, FormatAction::Bold);
        let italic_active =
            format_action_active(&self.draft, &self.preview_window, FormatAction::Italic);
        // The Find field's visible state, snapshotted for the same reason: the
        // element closures cannot borrow `self`. The match count is *read* from
        // the cache here and never computed here — it is recomputed only when
        // the query changes.
        let search_open = self.search_open;
        let search_query = if search_open {
            self.search_query()
        } else {
            String::new()
        };
        let search_caret = self.search_input.selection_head_utf16();
        let search_selection = if search_open {
            self.search_input.selection_utf16()
        } else {
            0..0
        };
        let search_match_status = self.search_match_status();
        let global_selection = self.draft.selection_utf16();
        let selection = self
            .preview_window
            .global_utf16_range_to_local_utf16(global_selection);
        let selection_reversed = self.draft.selection_reversed();
        let document_status = if self.pending_protected.is_some() {
            // Masked passphrase indicator: bullet count only, never the passphrase
            // itself, and never via an accessibility value.
            format!(
                "{}  Passphrase: {}",
                self.document_status,
                "●".repeat(
                    self.passphrase_input
                        .window(0, MAX_NATIVE_TEXT_QUERY_BYTES)
                        .expect("the passphrase field is capped below one window")
                        .chars()
                        .count(),
                )
            )
        } else {
            self.document_status.clone()
        };
        let file_operation_in_progress = self.file_operation_in_progress;
        let caret_head = self.draft.selection_head_utf16();
        // A resize can reflow the caret or shrink the viewport without changing
        // source or selection, so include the window size in the reveal key.
        let window_bounds = window.bounds();
        let reveal_key = (
            caret_head,
            self.preview_window.bytes.clone(),
            source.clone(),
            (
                u32::from(window_bounds.size.width),
                u32::from(window_bounds.size.height),
            ),
        );
        let reveal_caret = !self.preview_scroll_state.detached_from_selection
            && self.last_preview_reveal.as_ref() != Some(&reveal_key);
        self.last_preview_reveal = Some(reveal_key.clone());
        let local_caret_byte = self
            .preview_window
            .global_utf16_range_to_local_bytes(&self.draft, caret_head..caret_head)
            .map(|range| range.start);
        let rendered_source = StyledText::new(source.clone());
        let preview_layout = rendered_source.layout().clone();
        self.preview_layout = preview_layout.clone();

        if let Some(anchor) = self.preview_scroll_state.pending_anchor.take() {
            let layout = preview_layout.clone();
            let scroll_handle = preview_scroll_handle.clone();
            let scroll_view = view.clone();
            let generation = self.preview_scroll_state.generation;
            let window_bytes = self.preview_window.bytes.clone();
            window.on_next_frame(move |window, cx| {
                let is_current = {
                    let shell = scroll_view.read(cx);
                    shell.preview_scroll_state.generation == generation
                        && shell.preview_window.bytes.start == window_bytes.start
                        && shell.preview_window.bytes.end == window_bytes.end
                };
                if is_current && restore_preview_scroll_anchor(&layout, &scroll_handle, anchor) {
                    window.refresh();
                }
            });
        }

        if reveal_caret && let Some(local_caret_byte) = local_caret_byte {
            let layout = preview_layout.clone();
            let scroll_handle = preview_scroll_handle.clone();
            let reveal_view = view.clone();
            window.on_next_frame(move |window, cx| {
                let is_current =
                    reveal_view.read(cx).last_preview_reveal.as_ref() == Some(&reveal_key);
                if is_current
                    && scroll_preview_caret_into_view(&layout, &scroll_handle, local_caret_byte)
                {
                    window.refresh();
                }
            });
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(CANVAS))
            .text_color(rgb(TEXT))
            .child(title_bar())
            .child(div().flex_1().flex().child(sidebar()).child(workspace(
                view,
                focus_handle,
                preview_scroll_handle,
                source,
                rendered_source,
                selection,
                selection_reversed,
                document_status,
                file_operation_in_progress,
                bold_active,
                italic_active,
                search_open,
                search_query,
                search_match_status,
                search_caret,
                search_selection,
                self.search_focus_handle.clone(),
            )))
            .child(status_bar())
    }
}

fn title_bar() -> impl IntoElement {
    div()
        .h(px(56.))
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .px_5()
        .bg(rgb(SURFACE))
        .border_b_1()
        .border_color(rgb(LINE))
        .child(
            div()
                .flex()
                .items_center()
                .child(
                    div()
                        .w(px(28.))
                        .h(px(28.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(rgb(ACCENT))
                        .text_color(rgb(CANVAS))
                        .font_weight(FontWeight(700.))
                        .child("H"),
                )
                .child(div().w(px(10.)))
                .child(div().font_weight(FontWeight(600.)).child("Holonomy"))
                .child(div().w(px(12.)))
                .child(div().text_color(rgb(MUTED)).child("/"))
                .child(div().w(px(12.)))
                .child(div().text_color(rgb(MUTED)).child("Workspace")),
        )
        .child(
            div()
                .flex()
                .items_center()
                .child(div().text_color(rgb(ACCENT)).child("●"))
                .child(div().w(px(8.)))
                .child(
                    div()
                        .text_color(rgb(MUTED))
                        .text_size(px(12.))
                        .child("Offline shell preview"),
                ),
        )
}

fn sidebar() -> impl IntoElement {
    div()
        .w(px(224.))
        .h_full()
        .flex()
        .flex_col()
        .justify_between()
        .p_4()
        .bg(rgb(SURFACE))
        .border_r_1()
        .border_color(rgb(LINE))
        .child(
            div()
                .flex()
                .flex_col()
                .child(
                    div()
                        .px_2()
                        .py_2()
                        .text_size(px(10.))
                        .font_weight(FontWeight(700.))
                        .text_color(rgb(MUTED))
                        .child("LIBRARY"),
                )
                .child(nav_item("▤", "All documents", true))
                .child(nav_item("◷", "Recently opened", false))
                .child(div().h(px(26.)))
                .child(
                    div()
                        .px_2()
                        .py_2()
                        .text_size(px(10.))
                        .font_weight(FontWeight(700.))
                        .text_color(rgb(MUTED))
                        .child("WORKSPACE"),
                )
                .child(
                    div()
                        .px_2()
                        .py_2()
                        .text_size(px(12.))
                        .text_color(rgb(MUTED))
                        .child("No folders yet"),
                ),
        )
        .child(
            div()
                .p_3()
                .bg(rgb(SURFACE_HIGHLIGHT))
                .child(
                    div()
                        .text_size(px(11.))
                        .font_weight(FontWeight(600.))
                        .child("LOCAL WORKSPACE"),
                )
                .child(div().h(px(5.)))
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(rgb(MUTED))
                        .child("Single-file .md import/export only."),
                ),
        )
}

fn nav_item(glyph: &'static str, label: &'static str, selected: bool) -> impl IntoElement {
    let background = if selected { SURFACE_HIGHLIGHT } else { SURFACE };
    let foreground = if selected { TEXT } else { MUTED };
    div()
        .w_full()
        .flex()
        .items_center()
        .px_2()
        .py_2()
        .bg(rgb(background))
        .text_color(rgb(foreground))
        .child(div().w(px(22.)).child(glyph))
        .child(div().text_size(px(12.)).child(label))
}

fn formatting_action_button(
    id: &'static str,
    label: &'static str,
    accessible_name: &'static str,
    shortcuts: &'static str,
    action: FormatAction,
    active: bool,
    view: Entity<OfflineShell>,
    focus_handle: FocusHandle,
) -> impl IntoElement {
    div()
        .id(id)
        .role(Role::Button)
        .accessibility_id(id)
        .aria_label(accessible_name)
        .aria_keyshortcuts(shortcuts)
        // The action is a toggle now: pressing it on already-formatted source
        // removes the markers. Publishing the state is what makes that legible
        // to a screen reader instead of a surprise on activation.
        .aria_toggled(if active {
            gpui::accesskit::Toggled::True
        } else {
            gpui::accesskit::Toggled::False
        })
        .cursor_pointer()
        .on_click(move |_, window, cx| {
            let changed = view.update(cx, |shell, cx| {
                match apply_format_action(&mut shell.draft, &shell.preview_window, action) {
                    Ok(changed) => {
                        if changed {
                            shell.refresh_preview_window();
                            cx.notify();
                        }
                        changed
                    }
                    Err(error) => {
                        eprintln!("Failed to apply Markdown formatting: {error:?}");
                        false
                    }
                }
            });
            window.focus(&focus_handle, cx);
            if changed {
                window.notify_text_input_changed(&focus_handle);
                window.notify_text_selection_changed(&focus_handle);
            }
        })
        .px_3()
        .py_1()
        .bg(rgb(if active { ACCENT } else { SURFACE_HIGHLIGHT }))
        .border_1()
        .border_color(rgb(LINE))
        .text_color(rgb(TEXT))
        .font_weight(FontWeight(700.))
        .child(label)
}

fn find_action_button(
    id: &'static str,
    label: &'static str,
    accessible_name: &'static str,
    shortcuts: &'static str,
    action: FindAction,
    view: Entity<OfflineShell>,
    focus_handle: FocusHandle,
) -> impl IntoElement {
    div()
        .id(id)
        .role(Role::Button)
        .accessibility_id(id)
        .aria_label(accessible_name)
        .aria_keyshortcuts(shortcuts)
        .cursor_pointer()
        .on_click(move |_, window, cx| {
            // The query, when present, wins over the selection: a search field
            // that gets ignored as soon as the document has a selection would
            // be worse than no field.
            let changed = view.update(cx, |shell, cx| {
                let changed = match action {
                    FindAction::Next => shell.find_with_query(false),
                    FindAction::Previous => shell.find_with_query(true),
                };
                if changed {
                    cx.notify();
                }
                changed
            });
            window.focus(&focus_handle, cx);
            if changed {
                window.notify_text_selection_changed(&focus_handle);
            }
        })
        .px_2()
        .py_1()
        .bg(rgb(SURFACE_HIGHLIGHT))
        .border_1()
        .border_color(rgb(LINE))
        .text_color(rgb(TEXT))
        .text_size(px(11.))
        .child(label)
}

fn document_action_button(
    id: &'static str,
    label: &'static str,
    accessible_name: &'static str,
    shortcuts: &'static str,
    action: DocumentAction,
    busy: bool,
    view: Entity<OfflineShell>,
) -> impl IntoElement {
    div()
        .id(id)
        .role(Role::Button)
        .accessibility_id(id)
        .aria_label(accessible_name)
        .aria_keyshortcuts(shortcuts)
        .cursor_pointer()
        .on_click(move |_, window, cx| match action {
            DocumentAction::Import => begin_import(view.clone(), window, cx),
            DocumentAction::Export => begin_export(view.clone(), window, cx),
            DocumentAction::ProtectedOpen => begin_wavefunction_open(view.clone(), window, cx),
            DocumentAction::ProtectedCreate => begin_wavefunction_create(view.clone(), window, cx),
            DocumentAction::ProtectedPassphraseChange => {
                view.update(cx, |shell, cx| {
                    if shell.protected.is_none() {
                        shell.document_status = store_error_status(&StoreError::NoDocument);
                    } else {
                        shell.begin_passphrase_prompt(PendingProtected::ChangePassphrase);
                    }
                    cx.notify();
                });
            }
            DocumentAction::ProtectedSave
            | DocumentAction::ProtectedCompact
            | DocumentAction::ProtectedRekey => {
                view.update(cx, |shell, cx| {
                    shell.document_status = match action {
                        DocumentAction::ProtectedSave => shell.save_protected(),
                        DocumentAction::ProtectedCompact => shell.compact_protected(),
                        _ => shell.rekey_protected(),
                    };
                    shell.refresh_preview_window();
                    cx.notify();
                });
            }
        })
        .px_3()
        .py_1()
        .bg(rgb(SURFACE_HIGHLIGHT))
        .border_1()
        .border_color(rgb(LINE))
        .text_color(rgb(TEXT))
        .opacity(if busy { 0.55 } else { 1. })
        .font_weight(FontWeight(600.))
        .child(label)
}

/// Opens (or re-focuses) the Find query field.
fn search_field_button(view: Entity<OfflineShell>, search_open: bool) -> impl IntoElement {
    div()
        .id("markdown-search-field-action")
        .role(Role::Button)
        .accessibility_id("markdown-search-field-action")
        .aria_label("Find in document")
        .aria_keyshortcuts("Control+F Meta+F")
        .aria_toggled(if search_open {
            gpui::accesskit::Toggled::True
        } else {
            gpui::accesskit::Toggled::False
        })
        .cursor_pointer()
        .on_click(move |_, window, cx| {
            // `open_search` already focuses the Find field. Focusing the editor
            // afterwards, as an earlier version did, reopened the field and then
            // handed the keyboard straight back to the document.
            view.update(cx, |shell, cx| shell.open_search(window, cx));
        })
        .px_2()
        .py_1()
        .bg(rgb(if search_open {
            ACCENT
        } else {
            SURFACE_HIGHLIGHT
        }))
        .border_1()
        .border_color(rgb(LINE))
        .text_color(rgb(TEXT))
        .font_weight(FontWeight(700.))
        .child("Find…")
}

/// The Find query field.
///
/// It is a real focusable text surface, not a label: without its own
/// `track_focus` and input handler the keystrokes go to the document and typing a
/// query would edit the file. The editor's `on_key_down` also checks
/// `search_open` before doing anything, so focus is not the only guard.
fn search_field(
    view: Entity<OfflineShell>,
    focus_handle: FocusHandle,
    query: &str,
    match_status: String,
    caret: usize,
    selection: Range<usize>,
) -> impl IntoElement {
    let query = query.to_owned();
    let value = query.clone();
    // The synthetic TextRun closure below takes ownership of the query, so the
    // visible text gets its own copy rather than borrowing across a move.
    let visible = query.clone();
    let selection_reversed = selection.start > selection.end;
    let (anchor, focus) = if selection_reversed {
        (selection.end, selection.start)
    } else {
        (selection.start, selection.end)
    };
    div()
        .flex()
        .items_center()
        .child(
            div()
                .id("markdown-search-field")
                .role(Role::TextInput)
                .accessibility_id("markdown-search-field")
                .aria_label("Find in document")
                .aria_description(
                    "Exact, case-sensitive search over Markdown source. Enter finds the \
                     next match, Shift+Enter the previous, Escape returns to the editor.",
                )
                .aria_value(value)
                .a11y_synthetic_children(move |builder| {
                    let mut block = gpui::accesskit::Node::new(Role::TextRun);
                    block.set_value(query.clone());
                    let run_id = builder.synthetic_node_id("markdown-search-field");
                    if builder.push_child(run_id, block) {
                        builder
                            .parent_node()
                            .set_text_selection(gpui::accesskit::TextSelection {
                                anchor: gpui::accesskit::TextPosition {
                                    node: run_id,
                                    character_index: anchor,
                                },
                                focus: gpui::accesskit::TextPosition {
                                    node: run_id,
                                    character_index: focus,
                                },
                            });
                    }
                })
                .track_focus(&focus_handle)
                .on_key_down({
                    let key_view = view.clone();
                    let key_focus = focus_handle.clone();
                    move |event, window, cx| {
                        let key = event.keystroke.key.as_str();
                        let shift = event.keystroke.modifiers.shift;
                        // Modifier combinations belong to the shortcuts, not to
                        // the query text; only plain and shifted keys type here.
                        if event.keystroke.modifiers.control
                            || event.keystroke.modifiers.alt
                            || event.keystroke.modifiers.platform
                            || event.keystroke.modifiers.function
                        {
                            return;
                        }
                        let consumed = key_view.update(cx, |shell, cx| {
                            shell.apply_search_key(key, shift, window, cx)
                        });
                        if consumed {
                            window.notify_text_input_changed(&key_focus);
                            cx.stop_propagation();
                        }
                    }
                })
                .px_2()
                .py_1()
                .min_w(px(180.))
                .bg(rgb(CANVAS))
                .border_1()
                .border_color(rgb(LINE))
                .text_color(rgb(TEXT))
                .text_size(px(12.))
                .child(if visible.is_empty() {
                    div()
                        .text_color(rgb(MUTED))
                        .child("Find…")
                        .into_any_element()
                } else {
                    div().child(visible).into_any_element()
                }),
        )
        .child(div().w(px(6.)))
        .child(
            div()
                .text_color(rgb(MUTED))
                .text_size(px(10.))
                .child(match_status),
        )
        .child(div().w(px(4.)))
        .child(div().w(px(1.)).h(px(16.)).bg(rgb(LINE)))
        .child(div().w(px(6.)))
        .child(formatting_note(caret))
}

/// Caret position, shown so the field has a visible cursor without a full text
/// layout. Bounded to the field's own 4 KiB query.
fn formatting_note(caret: usize) -> impl IntoElement {
    div()
        .text_color(rgb(MUTED))
        .text_size(px(10.))
        .child(format!("cursor {caret}"))
}

fn formatting_toolbar(
    view: Entity<OfflineShell>,
    focus_handle: FocusHandle,
    bold_active: bool,
    italic_active: bool,
    search_open: bool,
) -> impl IntoElement {
    div()
        .w_full()
        .flex()
        .items_center()
        .child(formatting_action_button(
            "markdown-bold-action",
            "B",
            "Bold Markdown source",
            "Control+B Meta+B",
            FormatAction::Bold,
            bold_active,
            view.clone(),
            focus_handle.clone(),
        ))
        .child(div().w(px(6.)))
        .child(formatting_action_button(
            "markdown-italic-action",
            "I",
            "Italic Markdown source",
            "Control+I Meta+I",
            FormatAction::Italic,
            italic_active,
            view.clone(),
            focus_handle.clone(),
        ))
        .child(div().w(px(10.)))
        .child(find_action_button(
            "markdown-find-next-action",
            "Find next",
            "Find next occurrence of selected text",
            "Control+F Meta+F",
            FindAction::Next,
            view.clone(),
            focus_handle.clone(),
        ))
        .child(div().w(px(5.)))
        .child(find_action_button(
            "markdown-find-previous-action",
            "Find previous",
            "Find previous occurrence of selected text",
            "Control+Shift+F Meta+Shift+F",
            FindAction::Previous,
            view.clone(),
            focus_handle.clone(),
        ))
        .child(div().w(px(5.)))
        .child(search_field_button(view, search_open))
        .child(div().w(px(8.)))
        .child(
            div()
                .text_color(rgb(MUTED))
                .text_size(px(10.))
                .child("Select a phrase to find its next or previous source match"),
        )
}

fn workspace(
    view: Entity<OfflineShell>,
    focus_handle: FocusHandle,
    preview_scroll_handle: ScrollHandle,
    source: String,
    rendered_source: StyledText,
    selection: Option<Range<usize>>,
    selection_reversed: bool,
    document_status: String,
    file_operation_in_progress: bool,
    bold_active: bool,
    italic_active: bool,
    search_open: bool,
    search_query: String,
    search_match_status: String,
    search_caret: usize,
    search_selection: Range<usize>,
    search_focus_handle: FocusHandle,
) -> impl IntoElement {
    let file_action_label = if file_operation_in_progress {
        "Working…"
    } else {
        "Import .md"
    };
    let export_action_label = if file_operation_in_progress {
        "Working…"
    } else {
        "Export .md"
    };

    div()
        .flex_1()
        .h_full()
        .flex()
        .items_center()
        .justify_center()
        .p_6()
        .child(
            div()
                .w(px(560.))
                .flex()
                .flex_col()
                .child(
                    div()
                        .font_weight(FontWeight(600.))
                        .text_size(px(24.))
                        .child("A calmer place for your notes"),
                )
                .child(div().h(px(12.)))
                .child(
                    div()
                        .text_color(rgb(MUTED))
                        .text_size(px(14.))
                        .child("A small, local Markdown draft. Click the source area to edit."),
                )
                .child(div().h(px(22.)))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .child(document_action_button(
                            "markdown-import-action",
                            file_action_label,
                            "Import a Markdown .md file",
                            "Control+O Meta+O",
                            DocumentAction::Import,
                            file_operation_in_progress,
                            view.clone(),
                        ))
                        .child(div().w(px(8.)))
                        .child(document_action_button(
                            "markdown-export-action",
                            export_action_label,
                            "Export the current draft as a Markdown .md file",
                            "Control+S Meta+S",
                            DocumentAction::Export,
                            file_operation_in_progress,
                            view.clone(),
                        )),
                )
                .child(div().h(px(8.)))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .child(document_action_button(
                            "protected-open-action",
                            "Open protected",
                            "Open a protected .wavefunction document",
                            "Control+Shift+O Meta+Shift+O",
                            DocumentAction::ProtectedOpen,
                            file_operation_in_progress,
                            view.clone(),
                        ))
                        .child(div().w(px(8.)))
                        .child(document_action_button(
                            "protected-create-action",
                            "New protected",
                            "Create a new protected .wavefunction document from this draft",
                            "",
                            DocumentAction::ProtectedCreate,
                            file_operation_in_progress,
                            view.clone(),
                        ))
                        .child(div().w(px(8.)))
                        .child(document_action_button(
                            "protected-save-action",
                            "Save protected",
                            "Append new text to the open protected document and save",
                            "Control+Shift+S Meta+Shift+S",
                            DocumentAction::ProtectedSave,
                            file_operation_in_progress,
                            view.clone(),
                        ))
                        .child(div().w(px(8.)))
                        .child(document_action_button(
                            "protected-compact-action",
                            "Compact",
                            "Compact the protected document into fresh keys",
                            "",
                            DocumentAction::ProtectedCompact,
                            file_operation_in_progress,
                            view.clone(),
                        ))
                        .child(div().w(px(8.)))
                        .child(document_action_button(
                            "protected-rekey-action",
                            "Rotate keys",
                            "Advance the protected document record-key epoch",
                            "",
                            DocumentAction::ProtectedRekey,
                            file_operation_in_progress,
                            view.clone(),
                        ))
                        .child(div().w(px(8.)))
                        .child(document_action_button(
                            "protected-passphrase-change-action",
                            "Change passphrase",
                            "Change the protected document passphrase",
                            "Control+Shift+P Meta+Shift+P",
                            DocumentAction::ProtectedPassphraseChange,
                            file_operation_in_progress,
                            view.clone(),
                        )),
                )
                .child(div().h(px(5.)))
                .child(
                    div()
                        .w_full()
                        .text_color(rgb(MUTED))
                        .text_size(px(10.))
                        .child(document_status),
                )
                .child(div().h(px(8.)))
                .child(if search_open {
                    div()
                        .w_full()
                        .pb_2()
                        .child(search_field(
                            view.clone(),
                            search_focus_handle.clone(),
                            &search_query,
                            search_match_status.clone(),
                            search_caret,
                            search_selection.clone(),
                        ))
                        .into_any_element()
                } else {
                    div().into_any_element()
                })
                .child(formatting_toolbar(
                    view.clone(),
                    focus_handle.clone(),
                    bold_active,
                    italic_active,
                    search_open,
                ))
                .child(div().h(px(8.)))
                .child(
                    div()
                        .id("markdown-source-editor")
                        .role(Role::TextInput)
                        .accessibility_id("markdown-source-editor")
                        .aria_label("Markdown source editor")
                        .aria_description(
                            "Edits the visible 4 KiB window through the bounded Markdown draft.",
                        )
                        .aria_value(source.clone())
                        .a11y_synthetic_children({
                            let text = source.clone();
                            move |builder| {
                                let mut text_run = gpui::accesskit::Node::new(Role::TextRun);
                                text_run.set_value(text.clone());
                                text_run.set_character_lengths(
                                    text.chars()
                                        .map(|character| character.len_utf8() as u8)
                                        .collect::<Vec<u8>>(),
                                );
                                let run_id = builder.synthetic_node_id("markdown-preview");
                                if builder.push_child(run_id, text_run) {
                                    if let Some(selection) = selection.as_ref()
                                        && let Some((anchor, focus)) = accessibility_text_selection(
                                            &text,
                                            selection.clone(),
                                            selection_reversed,
                                        )
                                    {
                                        builder.parent_node().set_text_selection(
                                            gpui::accesskit::TextSelection {
                                                anchor: gpui::accesskit::TextPosition {
                                                    node: run_id,
                                                    character_index: anchor,
                                                },
                                                focus: gpui::accesskit::TextPosition {
                                                    node: run_id,
                                                    character_index: focus,
                                                },
                                            },
                                        );
                                    }
                                }
                            }
                        })
                        .relative()
                        .track_focus(&focus_handle)
                        .on_key_down({
                            let keyboard_view = view.clone();
                            let keyboard_focus = focus_handle.clone();
                            move |event, window, cx| {
                                let stroke = &event.keystroke;
                                let modifiers = stroke.modifiers;
                                let key = stroke.key.as_str();
                                // The isolated boundary smoke uses End as a synchronization
                                // point. Log only metadata, before navigation changes the
                                // caret, so the driver can observe the actual draft.
                                if std::env::var_os("HOLONOMY_NATIVE_ACCESSIBILITY_LIMIT_SMOKE")
                                    .is_some()
                                {
                                    let shell = keyboard_view.read(cx);
                                    if key == "end" {
                                        println!(
                                            "HOLONOMY_BOUNDARY_SNAPSHOT {}",
                                            native_text_summary(&shell.draft)
                                        );
                                    } else if key == "z" {
                                        println!("HOLONOMY_BOUNDARY_KEY_DELIVERED");
                                    }
                                }
                                // A pending passphrase prompt owns the keyboard:
                                // nothing reaches the editor (or file actions)
                                // until it is submitted or cancelled.
                                let passphrase_pending = keyboard_view
                                    .read(cx)
                                    .pending_protected
                                    .is_some();
                                // An open Find field owns ordinary keystrokes; only
                                // the Find shortcuts (handled below) still reach
                                // this handler. Without this the query would be
                                // typed into the document.
                                if keyboard_view.read(cx).search_open
                                    && !modifiers.control
                                    && !modifiers.platform
                                    && !modifiers.alt
                                    && !modifiers.function
                                {
                                    return;
                                }
                                if passphrase_pending {
                                    let consumed = keyboard_view.update(cx, |shell, cx| {
                                        let handled = shell.apply_passphrase_key(key);
                                        if handled {
                                            shell.refresh_preview_window();
                                            cx.notify();
                                        }
                                        handled
                                    });
                                    if consumed {
                                        cx.stop_propagation();
                                        return;
                                    }
                                }
                                if let Some(action) = document_action(key, modifiers, cx) {
                                    match action {
                                        DocumentAction::Import => {
                                            begin_import(keyboard_view.clone(), window, cx)
                                        }
                                        DocumentAction::Export => {
                                            begin_export(keyboard_view.clone(), window, cx)
                                        }
                                        DocumentAction::ProtectedOpen => {
                                            begin_wavefunction_open(
                                                keyboard_view.clone(),
                                                window,
                                                cx,
                                            )
                                        }
                                        DocumentAction::ProtectedCreate => {
                                            begin_wavefunction_create(
                                                keyboard_view.clone(),
                                                window,
                                                cx,
                                            )
                                        }
                                        DocumentAction::ProtectedPassphraseChange => {
                                            keyboard_view.update(cx, |shell, cx| {
                                                if shell.protected.is_none() {
                                                    shell.document_status =
                                                        store_error_status(&StoreError::NoDocument);
                                                } else {
                                                    shell.begin_passphrase_prompt(
                                                        PendingProtected::ChangePassphrase,
                                                    );
                                                }
                                                cx.notify();
                                            });
                                        }
                                        DocumentAction::ProtectedSave
                                        | DocumentAction::ProtectedCompact
                                        | DocumentAction::ProtectedRekey => {
                                            keyboard_view.update(cx, |shell, cx| {
                                                shell.document_status = match action {
                                                    DocumentAction::ProtectedSave => {
                                                        shell.save_protected()
                                                    }
                                                    DocumentAction::ProtectedCompact => {
                                                        shell.compact_protected()
                                                    }
                                                    _ => shell.rekey_protected(),
                                                };
                                                shell.refresh_preview_window();
                                                cx.notify();
                                            });
                                        }
                                    }
                                    cx.stop_propagation();
                                    return;
                                }
                                if let Some(action) = history_action(key, modifiers, cx) {
                                    let text_changed = keyboard_view.update(cx, |shell, cx| {
                                        let changed = match action {
                                            HistoryAction::Undo => shell.draft.undo(),
                                            HistoryAction::Redo => shell.draft.redo(),
                                        };
                                        if changed {
                                            shell.refresh_preview_window();
                                            cx.notify();
                                        }
                                        changed
                                    });
                                    if text_changed {
                                        window.notify_text_input_changed(&keyboard_focus);
                                        window.notify_text_selection_changed(&keyboard_focus);
                                    }
                                    cx.stop_propagation();
                                    return;
                                }
                                if let Some(action) = find_action(key, modifiers, cx) {
                                    // Ctrl/Cmd+F with the field closed opens it;
                                    // with it open, the shortcut steps to the next
                                    // match like Enter does.
                                    let opened = keyboard_view.update(cx, |shell, cx| {
                                        if shell.search_open {
                                            return false;
                                        }
                                        shell.open_search(window, cx);
                                        true
                                    });
                                    if opened {
                                        cx.stop_propagation();
                                        return;
                                    }
                                    let changed = keyboard_view.update(cx, |shell, cx| {
                                        let changed = match action {
                                            FindAction::Next => shell.find_with_query(false),
                                            FindAction::Previous => shell.find_with_query(true),
                                        };
                                        if changed {
                                            cx.notify();
                                        }
                                        changed
                                    });
                                    if changed {
                                        window.notify_text_selection_changed(&keyboard_focus);
                                    }
                                    cx.stop_propagation();
                                    return;
                                }
                                if let Some(action) = format_action(key, modifiers, cx) {
                                    let text_changed = keyboard_view.update(cx, |shell, cx| {
                                        match apply_format_action(
                                            &mut shell.draft,
                                            &shell.preview_window,
                                            action,
                                        ) {
                                            Ok(changed) => {
                                                if changed {
                                                    shell.refresh_preview_window();
                                                    cx.notify();
                                                }
                                                changed
                                            }
                                            Err(error) => {
                                                eprintln!(
                                                    "Failed to apply Markdown formatting: {error:?}"
                                                );
                                                false
                                            }
                                        }
                                    });
                                    if text_changed {
                                        window.notify_text_input_changed(&keyboard_focus);
                                        window.notify_text_selection_changed(&keyboard_focus);
                                    }
                                    cx.stop_propagation();
                                    return;
                                }
                                if modifiers.control
                                    || modifiers.alt
                                    || modifiers.platform
                                    || modifiers.function
                                {
                                    return;
                                }
                                let (handled, text_changed) = keyboard_view.update(cx, |shell, cx| {
                                    let previous_length = shell.draft.len_bytes();
                                    let mut text_changed = false;
                                    let mut handled = apply_navigation_key(
                                        &mut shell.draft,
                                        key,
                                        modifiers.shift,
                                    );
                                    if !handled {
                                        handled = apply_delete_key(
                                            &mut shell.draft,
                                            &shell.preview_window,
                                            key,
                                        )
                                            .unwrap_or_else(|error| {
                                                eprintln!(
                                                    "Failed to apply native text deletion: {error:?}"
                                                );
                                                false
                                            });
                                        text_changed = shell.draft.len_bytes() != previous_length;
                                    }
                                    if !handled {
                                        match apply_enter_key(
                                            &mut shell.draft,
                                            &shell.preview_window,
                                            key,
                                        ) {
                                            Ok((enter_handled, enter_changed)) => {
                                                handled = enter_handled;
                                                text_changed = enter_changed;
                                            }
                                            Err(error) => {
                                                eprintln!(
                                                    "Failed to insert native newline: {error:?}"
                                                );
                                                handled = true;
                                            }
                                        }
                                    }
                                    if handled {
                                        shell.refresh_preview_window();
                                        cx.notify();
                                    }
                                    (handled, text_changed)
                                });
                                if handled {
                                    if std::env::var_os("HOLONOMY_NATIVE_INPUT_SMOKE").is_some() {
                                        let shell = keyboard_view.read(cx);
                                        let selection = shell.draft.selection_utf16();
                                        let reversed = shell.draft.selection_reversed();
                                        let bounds = shell
                                            .preview_selection_bounds_for_range(selection.clone());
                                        let head = shell.draft.selection_head_utf16();
                                        let (head_x, head_y) = shell
                                            .preview_bounds_for_range(head..head)
                                            .map(|bounds| {
                                                (
                                                    u32::from(bounds.origin.x + px(1.)),
                                                    u32::from(bounds.origin.y + px(1.)),
                                                )
                                            })
                                            .unwrap_or((0, 0));
                                        println!(
                                            "HOLONOMY_NATIVE_SELECTION={}..{} reversed={} bounds={} head_x={} head_y={}",
                                            selection.start,
                                            selection.end,
                                            reversed,
                                            bounds.len(),
                                            head_x,
                                            head_y
                                        );
                                    }
                                    if text_changed
                                        && key == "enter"
                                        && std::env::var_os("HOLONOMY_NATIVE_INPUT_SMOKE")
                                            .is_some()
                                    {
                                        let shell = keyboard_view.read(cx);
                                        println!(
                                            "HOLONOMY_NATIVE_NEWLINE {}",
                                            native_text_summary(&shell.draft)
                                        );
                                    }
                                    if text_changed {
                                        window.notify_text_input_changed(&keyboard_focus);
                                    }
                                    window.notify_text_selection_changed(&keyboard_focus);
                                    cx.stop_propagation();
                                }
                            }
                        })
                        .on_mouse_down(MouseButton::Left, {
                            let focus_handle = focus_handle.clone();
                            let click_view = view.clone();
                            move |event, window, cx| {
                                window.focus(&focus_handle, cx);
                                let caret = click_view
                                    .read(cx)
                                    .preview_index_for_point(event.position)
                                    .unwrap_or(0);
                                click_view.update(cx, |shell, cx| {
                                    match shell.draft.set_selection_utf16(caret..caret) {
                                        Ok(()) => {
                                            shell.selection_drag_anchor_utf16 = Some(caret);
                                            shell.refresh_preview_window();
                                            cx.notify();
                                        }
                                        Err(error) => {
                                            eprintln!(
                                                "Failed to place mouse selection caret: {error:?}"
                                            );
                                        }
                                    }
                                });
                                window.request_virtual_keyboard();
                                window.notify_text_selection_changed(&focus_handle);
                            }
                        })
                        .w_full()
                        .min_h(px(220.))
                        .max_h(px(360.))
                        .p_4()
                        .bg(rgb(SURFACE))
                        .border_1()
                        .border_color(rgb(LINE))
                        .text_size(px(14.))
                        .text_color(rgb(TEXT))
                        .child(
                            div()
                                .id("markdown-source-preview-scroll")
                                .w_full()
                                .min_h(px(188.))
                                .max_h(px(328.))
                                .overflow_y_scroll()
                                .track_scroll(&preview_scroll_handle)
                                .on_scroll({
                                    let scroll_view = view.clone();
                                    let scroll_focus = focus_handle.clone();
                                    move |event, window, cx| {
                                        let delta_y =
                                            event.delta.pixel_delta(window.line_height()).y;
                                        let shifted = scroll_view.update(cx, |shell, cx| {
                                            let shifted =
                                                shell.shift_preview_window_at_scroll_boundary(delta_y);
                                            if shifted {
                                                cx.notify();
                                                if std::env::var_os("HOLONOMY_NATIVE_SCROLL_SMOKE")
                                                    .is_some()
                                                {
                                                    let selection = shell.draft.selection_utf16();
                                                    println!(
                                                        "HOLONOMY_NATIVE_SCROLL_SHIFT direction={} bytes={}..{} draft_bytes={} selection={}..{} reversed={}",
                                                        if delta_y < px(0.) {
                                                            "forward"
                                                        } else {
                                                            "backward"
                                                        },
                                                        shell.preview_window.bytes.start,
                                                        shell.preview_window.bytes.end,
                                                        shell.draft.len_bytes(),
                                                        selection.start,
                                                        selection.end,
                                                        shell.draft.selection_reversed()
                                                    );
                                                }
                                            }
                                            shifted
                                        });
                                        if shifted {
                                            window.notify_text_input_changed(&scroll_focus);
                                        }
                                    }
                                })
                                .child(rendered_source),
                        )
                        .child(div().absolute().inset_0().child(canvas(
                            |_, _, _| {},
                            move |bounds, _, window, cx| {
                                window.handle_input(
                                    &focus_handle,
                                    ElementInputHandler::new(bounds, view.clone()),
                                    cx,
                                );

                                let drag_view = view.clone();
                                let drag_focus = focus_handle.clone();
                                window.on_mouse_event(
                                    move |event: &MouseMoveEvent, phase, window, cx| {
                                        if phase != DispatchPhase::Bubble || !event.dragging() {
                                            return;
                                        }
                                        let Some(head) = drag_view
                                            .read(cx)
                                            .preview_index_for_point(event.position)
                                        else {
                                            return;
                                        };
                                        let changed = drag_view.update(cx, |shell, cx| {
                                            let Some(anchor) = shell.selection_drag_anchor_utf16
                                            else {
                                                return false;
                                            };
                                            let range = anchor.min(head)..anchor.max(head);
                                            let reversed = head < anchor;
                                            if shell.draft.selection_utf16() == range
                                                && shell.draft.selection_reversed() == reversed
                                            {
                                                return false;
                                            }
                                            match shell
                                                .draft
                                                .set_selection_utf16_oriented(range, reversed)
                                            {
                                                Ok(()) => {
                                                    shell.refresh_preview_window();
                                                    cx.notify();
                                                    true
                                                }
                                                Err(error) => {
                                                    eprintln!(
                                                        "Failed to update mouse text selection: {error:?}"
                                                    );
                                                    false
                                                }
                                            }
                                        });
                                        if changed {
                                            window.notify_text_selection_changed(&drag_focus);
                                            if std::env::var_os("HOLONOMY_NATIVE_INPUT_SMOKE")
                                                .is_some()
                                            {
                                                let shell = drag_view.read(cx);
                                                let selection = shell.draft.selection_utf16();
                                                let reversed = shell.draft.selection_reversed();
                                                let bounds = shell
                                                    .preview_selection_bounds_for_range(
                                                        selection.clone(),
                                                    );
                                                println!(
                                                    "HOLONOMY_NATIVE_POINTER_SELECTION={}..{} reversed={} bounds={}",
                                                    selection.start,
                                                    selection.end,
                                                    reversed,
                                                    bounds.len()
                                                );
                                            }
                                        }
                                    },
                                );

                                let drag_view = view.clone();
                                window.on_mouse_event(
                                    move |event: &MouseUpEvent, phase, _, cx| {
                                        if phase == DispatchPhase::Bubble
                                            && event.button == MouseButton::Left
                                        {
                                            drag_view.update(cx, |shell, _| {
                                                shell.selection_drag_anchor_utf16 = None;
                                            });
                                        }
                                    },
                                );
                            },
                        ))),
                )
                .child(div().h(px(10.)))
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(rgb(MUTED))
                        .child("Source preview: moving 4 KiB window · draft cap: 10 MiB · no file I/O"),
                ),
        )
}

fn status_bar() -> impl IntoElement {
    div()
        .h(px(30.))
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .px_4()
        .bg(rgb(SURFACE))
        .border_t_1()
        .border_color(rgb(LINE))
        .text_size(px(10.))
        .text_color(rgb(MUTED))
        .child(div().child("Holonomy v7 · Linux shell"))
        .child(div().child("Preview build"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{TestAppContext, VisualTestContext, point, size};

    fn laid_out_text(cx: &mut TestAppContext, text: String, width: Pixels) -> TextLayout {
        let cx = cx.add_empty_window();
        let styled_text = StyledText::new(text);
        let layout = styled_text.layout().clone();
        cx.draw(point(px(0.), px(0.)), size(width, px(400.)), |_, _| {
            div().w(width).text_size(px(14.)).child(styled_text)
        });
        layout
    }

    fn first_preview_window(draft: &MarkdownDraft) -> PreviewWindow {
        PreviewWindow::from_start(draft, 0).expect("the first preview window is in bounds")
    }

    struct TestDirectory(PathBuf);

    impl TestDirectory {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "holonomy-v7-file-test-{}-{}",
                std::process::id(),
                EXPORT_TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).expect("create isolated file-test directory");
            Self(path)
        }

        fn path(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }
    }

    impl Drop for TestDirectory {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn test_shell(draft: MarkdownDraft, focus_handle: FocusHandle) -> OfflineShell {
        let focus_handle_for_search = focus_handle.clone();
        OfflineShell {
            draft,
            focus_handle,
            preview_layout: TextLayout::default(),
            preview_scroll_handle: ScrollHandle::new(),
            preview_window: PreviewWindow::default(),
            preview_scroll_state: PreviewScrollState::default(),
            last_preview_reveal: None,
            selection_drag_anchor_utf16: None,
            document_status: "In-memory draft · .md import/export · 10 MiB editor limit.".into(),
            file_operation_in_progress: false,
            protected: None,
            pending_protected: None,
            passphrase_input: MarkdownDraft::new(),
            first_passphrase: String::new(),
            search_input: MarkdownDraft::new(),
            search_open: false,
            // No `cx` here, so the Find field reuses the editor's focus handle.
            // These tests drive model methods directly and never open the field,
            // so sharing the handle is not observable; the TestPlatform tests
            // that do open it build the shell with a real second handle.
            search_focus_handle: focus_handle_for_search,
            search_match_count: None,
        }
    }

    // ---- Task E: protected (.wavefunction) wiring -------------------------
    // These tests drive the real Store through the shell's own methods (the
    // same code paths the buttons/keys call), in the style of the file-action
    // TestPlatform tests above.

    fn with_shell<T>(
        app: &mut TestAppContext,
        text: &str,
        f: impl FnOnce(&mut OfflineShell) -> T,
    ) -> T {
        let draft = MarkdownDraft::from_markdown(text).unwrap();
        let (view, cx) = app.add_window_view(move |_, cx| test_shell(draft, cx.focus_handle()));
        cx.update(|_, app| view.update(app, |shell, _| f(shell)))
    }

    #[test]
    fn protected_create_type_save_reopen_round_trips() {
        let directory = TestDirectory::new();
        let path = directory.path("round-trip.wavefunction");
        let mut app = TestAppContext::single();
        let (view, cx) = app.add_window_view(|_, cx| {
            test_shell(
                MarkdownDraft::from_markdown("first").unwrap(),
                cx.focus_handle(),
            )
        });
        // Create, close (releasing the lock), reopen, append in the draft,
        // save, close, and reopen once more: text must round-trip exactly.
        let status = cx.update(|_, app| {
            view.update(app, |shell, _| shell.create_protected(path.clone(), b"pw"))
        });
        assert_eq!(status, "Created and saved the protected document.");
        assert!(path.exists());
        cx.update(|_, app| {
            view.update(app, |shell, _| {
                shell.protected = None;
                assert_eq!(
                    shell.open_protected(path.clone(), b"pw"),
                    "Opened the protected document."
                );
                shell.draft = MarkdownDraft::from_markdown("first second").unwrap();
                assert_eq!(shell.save_protected(), "Saved.");
                shell.protected = None;
                assert_eq!(
                    shell.open_protected(path.clone(), b"pw"),
                    "Opened the protected document."
                );
                shell.draft.full_text()
            })
        });
        let text = cx.update(|_, app| view.read(app).draft.full_text());
        assert_eq!(text, "first second");
    }

    #[test]
    fn protected_open_wrong_passphrase_and_missing_file_leave_draft_unchanged() {
        let directory = TestDirectory::new();
        let path = directory.path("guarded.wavefunction");
        let mut app = TestAppContext::single();
        let (view, cx) = app.add_window_view(|_, cx| {
            test_shell(
                MarkdownDraft::from_markdown("secret body").unwrap(),
                cx.focus_handle(),
            )
        });
        cx.update(|_, app| {
            view.update(app, |shell, _| {
                assert_eq!(
                    shell.create_protected(path.clone(), b"right"),
                    "Created and saved the protected document."
                );
                shell.protected = None;
                shell.draft = MarkdownDraft::from_markdown("keep me").unwrap();
                let status = shell.open_protected(path.clone(), b"wrong");
                assert!(
                    status.contains("Could not complete"),
                    "wrong passphrase must be a generic honest failure, got: {status}"
                );
                assert_eq!(shell.draft.full_text(), "keep me");
                assert!(shell.protected.is_none());
                let missing = shell.open_protected(directory.path("missing.wavefunction"), b"pw");
                assert!(missing.contains("Could not complete"), "got: {missing}");
            })
        });
    }

    #[test]
    fn protected_second_open_reports_locked() {
        let directory = TestDirectory::new();
        let path = directory.path("locked.wavefunction");
        Store::create(&path, b"pw", "held").unwrap();
        // Hold the document lock as another window would.
        let _lock = Lock::try_exclusive(&path).unwrap();
        let mut app = TestAppContext::single();
        let status = with_shell(&mut app, "other draft", |shell| {
            shell.open_protected(path.clone(), b"pw")
        });
        assert_eq!(status, "Another window has this open.");
    }

    #[test]
    fn protected_external_change_is_refused_on_save() {
        let directory = TestDirectory::new();
        let path = directory.path("conflict.wavefunction");
        let mut app = TestAppContext::single();
        let (view, cx) = app.add_window_view(|_, cx| {
            test_shell(
                MarkdownDraft::from_markdown("mine").unwrap(),
                cx.focus_handle(),
            )
        });
        cx.update(|_, app| {
            view.update(app, |shell, _| {
                assert_eq!(
                    shell.create_protected(path.clone(), b"pw"),
                    "Created and saved the protected document."
                );
            })
        });
        // Another process (unlocked Store::open) appends behind our back.
        {
            let mut other = Store::open(&path, b"pw").unwrap();
            other.save_appended(" external").unwrap();
        }
        let status = cx.update(|_, app| {
            view.update(app, |shell, _| {
                shell.draft = MarkdownDraft::from_markdown("mine and more").unwrap();
                shell.save_protected()
            })
        });
        assert_eq!(status, "This document changed outside the app.");
        // The external writer's text survived; ours was not published.
        assert_eq!(Store::open(&path, b"pw").unwrap().text(), "mine external");
    }

    #[test]
    fn protected_newer_version_says_update_and_leaves_file_untouched() {
        let directory = TestDirectory::new();
        let path = directory.path("future.wavefunction");
        Store::create(&path, b"pw", "from the future").unwrap();
        let mut bytes = fs::read(&path).unwrap();
        bytes[6..8].copy_from_slice(&2u16.to_le_bytes());
        fs::write(&path, &bytes).unwrap();
        let damaged = fs::read(&path).unwrap();

        let mut app = TestAppContext::single();
        let (status, draft_after) = with_shell(&mut app, "unchanged draft", |shell| {
            let status = shell.open_protected(path.clone(), b"pw");
            (status, shell.draft.full_text())
        });
        assert_eq!(
            status,
            "This file was written by a newer version — update the app."
        );
        assert_eq!(draft_after, "unchanged draft");
        assert_eq!(
            fs::read(&path).unwrap(),
            damaged,
            "newer file must be untouched"
        );
    }

    #[test]
    fn protected_open_recovers_and_reports_discarded_bytes() {
        let directory = TestDirectory::new();
        let path = directory.path("tail.wavefunction");
        let mut app = TestAppContext::single();
        with_shell(&mut app, "committed", |shell| {
            shell.create_protected(path.clone(), b"pw");
            assert_eq!(shell.save_protected(), "Saved.");
            // Explicitly close the live document before simulating a process
            // restart and recovery in a second application context.
            shell.protected = None;
        });
        let mut damaged = fs::read(&path).unwrap();
        damaged.extend_from_slice(b"\x00\x00\x00\x00not-a-record");
        fs::write(&path, &damaged).unwrap();

        let mut app2 = TestAppContext::single();
        let (status, text) = with_shell(&mut app2, "placeholder", |shell| {
            let status = shell.open_protected(path.clone(), b"pw");
            (status, shell.draft.full_text())
        });
        assert!(
            status.starts_with("Recovered up to your last save;"),
            "got: {status}"
        );
        assert!(status.contains("bytes were discarded"), "got: {status}");
        assert_eq!(text, "committed");
    }

    /// A protected document one byte past the editor cap must be refused whole,
    /// not truncated, and the open draft must survive untouched.
    ///
    /// Note the sizes: the draft cap is 10 MiB and the store's open bound is
    /// 64 MiB, so "one byte past the cap" is comfortably openable. (At the old
    /// 64 KiB cap this test used 64 KiB + 1; the store bound has not moved, but
    /// the ratio between the two has.)
    #[test]
    fn protected_document_larger_than_the_draft_is_refused_not_truncated() {
        let directory = TestDirectory::new();
        let path = directory.path("oversized.wavefunction");
        let big = "x".repeat(MAX_MARKDOWN_FILE_BYTES + 1);
        let store = Store::create(&path, b"pw", &big).unwrap();
        assert_eq!(store.text().len(), MAX_MARKDOWN_FILE_BYTES + 1);
        assert!(
            (big.len() as u64) < holonomy_v7_wavefunction_store::MAX_OPEN_BYTES,
            "the fixture must be openable, or this test proves the wrong thing"
        );
        drop(store);

        let mut app = TestAppContext::single();
        let (status, draft_after) = with_shell(&mut app, "small draft", |shell| {
            let status = shell.open_protected(path.clone(), b"pw");
            (status, shell.draft.full_text())
        });
        assert!(
            status.contains("not truncated"),
            "oversized protected text must be refused whole, got: {status}"
        );
        assert_eq!(draft_after, "small draft");
    }

    #[test]
    fn protected_compact_refuses_unsaved_then_succeeds_after_save() {
        let directory = TestDirectory::new();
        let path = directory.path("compact.wavefunction");
        let mut app = TestAppContext::single();
        let (status, reopened) = with_shell(&mut app, "body", |shell| {
            shell.create_protected(path.clone(), b"pw");
            shell.draft = MarkdownDraft::from_markdown("body edited").unwrap();
            let refused = shell.compact_protected();
            assert!(
                refused.contains("Save your changes first"),
                "compact must refuse unsaved edits, got: {refused}"
            );
            assert_eq!(shell.save_protected(), "Saved.");
            let compacted = shell.compact_protected();
            (
                compacted,
                Store::open(&path, b"pw").unwrap().text().to_owned(),
            )
        });
        assert!(status.contains("Compacted"), "got: {status}");
        assert_eq!(reopened, "body edited");
    }

    #[test]
    fn protected_save_without_document_and_mid_text_edit_are_refused_honestly() {
        let mut app = TestAppContext::single();
        let status = with_shell(&mut app, "no document", |shell| shell.save_protected());
        assert_eq!(status, "No protected document is open.");

        let directory = TestDirectory::new();
        let path = directory.path("mid-edit.wavefunction");
        let mut app2 = TestAppContext::single();
        let status = with_shell(&mut app2, "abc", |shell| {
            shell.create_protected(path.clone(), b"pw");
            shell.draft = MarkdownDraft::from_markdown("aXc").unwrap();
            shell.save_protected()
        });
        assert!(
            status.contains("appending new text only"),
            "mid-text edits must be refused explicitly, got: {status}"
        );
        assert_eq!(Store::open(&path, b"pw").unwrap().text(), "abc");
    }

    #[test]
    fn protected_rekey_rotates_epoch_and_reopens() {
        let directory = TestDirectory::new();
        let path = directory.path("rekey.wavefunction");
        let mut app = TestAppContext::single();
        let status = with_shell(&mut app, "epoch body", |shell| {
            shell.create_protected(path.clone(), b"pw");
            shell.rekey_protected()
        });
        assert_eq!(status, "Record keys rotated and saved.");
        assert_eq!(Store::open(&path, b"pw").unwrap().text(), "epoch body");
    }

    #[test]
    fn passphrase_prompt_change_requires_matching_twice_and_switches() {
        let directory = TestDirectory::new();
        let path = directory.path("change-pw.wavefunction");
        let mut app = TestAppContext::single();
        let (view, cx) = app.add_window_view(|_, cx| {
            test_shell(
                MarkdownDraft::from_markdown("change body").unwrap(),
                cx.focus_handle(),
            )
        });
        cx.update(|_, app| {
            view.update(app, |shell, _| {
                assert_eq!(
                    shell.create_protected(path.clone(), b"old pw"),
                    "Created and saved the protected document."
                );
                // Mismatched new passphrases: refused, old passphrase intact.
                shell.begin_passphrase_prompt(PendingProtected::ChangePassphrase);
                for ch in ["n", "e", "w", "1"] {
                    assert!(shell.apply_passphrase_key(ch));
                }
                assert!(shell.apply_passphrase_key("enter"));
                for ch in ["n", "e", "w", "2"] {
                    assert!(shell.apply_passphrase_key(ch));
                }
                assert!(shell.apply_passphrase_key("enter"));
                assert!(
                    shell
                        .document_status
                        .contains("did not match. The passphrase is unchanged")
                );
                assert!(Store::open(&path, b"old pw").is_ok());

                // Matching pair: changed, input cleared, new passphrase opens.
                shell.begin_passphrase_prompt(PendingProtected::ChangePassphrase);
                for ch in ["n", "e", "w", "1"] {
                    assert!(shell.apply_passphrase_key(ch));
                }
                assert!(shell.apply_passphrase_key("enter"));
                for ch in ["n", "e", "w", "1"] {
                    assert!(shell.apply_passphrase_key(ch));
                }
                assert!(shell.apply_passphrase_key("enter"));
                assert_eq!(shell.document_status, "Passphrase changed and saved.");
                assert!(shell.passphrase_input.is_empty());
            })
        });
        assert!(Store::open(&path, b"old pw").is_err());
        assert_eq!(Store::open(&path, b"new1").unwrap().text(), "change body");
    }

    #[test]
    fn passphrase_entry_is_capped_so_one_window_always_holds_it() {
        // The read at submit time is a single bounded window, so the cap must be
        // provably inside it. Asserted rather than assumed.
        assert!(
            MAX_PASSPHRASE_BYTES <= MAX_NATIVE_TEXT_QUERY_BYTES,
            "a capped passphrase must fit one query window"
        );

        let mut app = TestAppContext::single();
        let (view, cx) = app.add_window_view(|_, cx| {
            test_shell(
                MarkdownDraft::from_markdown("capped body").unwrap(),
                cx.focus_handle(),
            )
        });
        cx.update(|_, app| {
            view.update(app, |shell, _| {
                shell.begin_passphrase_prompt(PendingProtected::Create {
                    path: PathBuf::from("/nonexistent/capped.wavefunction"),
                });
                for _ in 0..MAX_PASSPHRASE_BYTES {
                    assert!(shell.apply_passphrase_key("x"));
                }
                assert_eq!(shell.passphrase_input.len_bytes(), MAX_PASSPHRASE_BYTES);

                // One more is refused, and says so instead of silently dropping it.
                assert!(shell.apply_passphrase_key("y"));
                assert_eq!(
                    shell.passphrase_input.len_bytes(),
                    MAX_PASSPHRASE_BYTES,
                    "the over-cap keystroke must not be stored"
                );
                assert!(
                    shell.document_status.contains("1024 bytes"),
                    "the refusal must be visible: {}",
                    shell.document_status
                );

                // Deleting frees room again — the cap is on length, not on keystrokes.
                assert!(shell.apply_passphrase_key("backspace"));
                assert!(shell.apply_passphrase_key("z"));
                assert_eq!(shell.passphrase_input.len_bytes(), MAX_PASSPHRASE_BYTES);
            })
        });
    }

    #[test]
    fn passphrase_prompt_create_requires_matching_twice_and_clears_input() {
        let directory = TestDirectory::new();
        let path = directory.path("prompted.wavefunction");
        let mut app = TestAppContext::single();
        let (view, cx) = app.add_window_view(|_, cx| {
            test_shell(
                MarkdownDraft::from_markdown("prompt body").unwrap(),
                cx.focus_handle(),
            )
        });
        // Type a mismatched confirmation first.
        cx.update(|_, app| {
            view.update(app, |shell, _| {
                shell.begin_passphrase_prompt(PendingProtected::Create { path: path.clone() });
                for ch in ["p", "w", "1"] {
                    assert!(shell.apply_passphrase_key(ch));
                }
                assert!(shell.apply_passphrase_key("enter"));
                // Second entry differs.
                for ch in ["p", "w", "2"] {
                    assert!(shell.apply_passphrase_key(ch));
                }
                assert!(shell.apply_passphrase_key("enter"));
            })
        });
        let status = cx.update(|_, app| view.read(app).document_status.clone());
        assert!(status.contains("did not match"), "got: {status}");
        assert!(!path.exists(), "mismatched create must create nothing");

        // Retry through the prompt machinery with matching entries.
        cx.update(|_, app| {
            view.update(app, |shell, _| {
                shell.begin_passphrase_prompt(PendingProtected::Create { path: path.clone() });
                for ch in ["p", "w", "1"] {
                    assert!(shell.apply_passphrase_key(ch));
                }
                assert!(shell.apply_passphrase_key("enter"));
                for ch in ["p", "w", "1"] {
                    assert!(shell.apply_passphrase_key(ch));
                }
                assert!(shell.apply_passphrase_key("enter"));
            })
        });
        let (status, input_empty, has_protected) = cx.update(|_, app| {
            let shell = view.read(app);
            (
                shell.document_status.clone(),
                shell.passphrase_input.is_empty(),
                shell.protected.is_some(),
            )
        });
        assert_eq!(status, "Created and saved the protected document.");
        assert!(input_empty, "passphrase input must be cleared after submit");
        assert!(has_protected);
        assert_eq!(Store::open(&path, b"pw1").unwrap().text(), "prompt body");
    }

    #[test]
    fn store_error_status_wording_matches_the_runbook_table() {
        assert_eq!(
            store_error_status(&StoreError::Conflict {
                expected: None,
                found: None
            }),
            "This document changed outside the app."
        );
        assert_eq!(
            store_error_status(&StoreError::NewerVersion {
                version: 2,
                supported: 1
            }),
            "This file was written by a newer version — update the app."
        );
        assert!(
            store_error_status(&StoreError::Locked {
                path: PathBuf::from("x.wavefunction")
            })
            .contains("Another window has this open")
        );
        assert!(store_error_status(&StoreError::UnsavedChanges).contains("Save your changes"));
        assert_eq!(
            store_error_status(&StoreError::NoDocument),
            "No protected document is open."
        );
        assert!(
            store_error_status(&StoreError::TooLarge { size: 9, limit: 8 })
                .contains("larger than this build can open")
        );
        assert_eq!(
            store_error_status(&StoreError::NeedsRecovery { discarded: 7 }),
            "Recovered up to your last save; 7 bytes were discarded"
        );
        // The forbidden upgrade words must never appear in any status.
        for status in [
            store_error_status(&StoreError::NoDocument),
            store_error_status(&StoreError::UnsavedChanges),
        ] {
            assert!(!status.contains("Encrypted"));
            assert!(!status.contains("durable"));
            assert!(!status.contains("Post-quantum"));
        }
    }

    #[test]
    fn wavefunction_path_policy_requires_extension_for_create() {
        assert!(has_wavefunction_extension(Path::new("a.wavefunction")));
        assert!(!has_wavefunction_extension(Path::new("a.md")));
        assert_eq!(
            normalize_wavefunction_path(Path::new("notes.wavefunction")).unwrap(),
            PathBuf::from("notes.wavefunction")
        );
        assert_eq!(
            normalize_wavefunction_path(Path::new("notes")).unwrap(),
            PathBuf::from("notes.wavefunction")
        );
        assert_eq!(
            normalize_wavefunction_path(Path::new("notes.md")).unwrap_err(),
            MarkdownFileError::InvalidExtension
        );
    }

    #[test]
    fn markdown_path_policy_requires_md_and_adds_it_to_extensionless_exports() {
        assert!(has_markdown_extension(Path::new("notes.md")));
        assert!(has_markdown_extension(Path::new("notes.MD")));
        assert!(!has_markdown_extension(Path::new("notes.txt")));

        let directory = TestDirectory::new();
        assert_eq!(
            normalize_export_path(&directory.path("notes")),
            Ok(directory.path("notes.md"))
        );
        assert_eq!(
            normalize_export_path(&directory.path("notes.txt")),
            Err(MarkdownFileError::InvalidExtension)
        );
        assert_eq!(
            normalize_export_path(Path::new("/")),
            Err(MarkdownFileError::InvalidFileName)
        );
    }

    #[test]
    fn markdown_import_enforces_utf8_size_and_keeps_the_current_draft_on_failure() {
        let directory = TestDirectory::new();
        let valid_path = directory.path("incoming.md");
        let invalid_utf8_path = directory.path("invalid.md");
        let oversized_path = directory.path("oversized.md");
        let wrong_extension_path = directory.path("notes.txt");
        let non_file_path = directory.path("not-a-file.md");
        let missing_path = directory.path("missing.md");
        fs::write(&valid_path, "Imported 🙂\nline two").unwrap();
        fs::write(&invalid_utf8_path, [0xff, 0xfe, 0xfd]).unwrap();
        fs::write(&oversized_path, vec![b'x'; MAX_MARKDOWN_FILE_BYTES + 1]).unwrap();
        fs::write(&wrong_extension_path, "not imported").unwrap();
        fs::create_dir(&non_file_path).unwrap();

        let mut current = MarkdownDraft::from_markdown("keep this draft").unwrap();
        let imported = read_markdown_file(&valid_path).unwrap();
        let (status, changed) =
            apply_import_outcome(&mut current, ImportOutcome::Imported(imported));
        assert!(changed);
        assert!(status.contains("Imported Markdown"));
        assert_eq!(current.full_text(), "Imported 🙂\nline two");
        assert_eq!(current.selection_utf16(), 0..0);

        for (path, expected_error) in [
            (&invalid_utf8_path, MarkdownFileError::InvalidUtf8),
            (&oversized_path, MarkdownFileError::ExceedsLimit),
            (&wrong_extension_path, MarkdownFileError::InvalidExtension),
            (&non_file_path, MarkdownFileError::InvalidTarget),
        ] {
            let before = current.full_text();
            let error = read_markdown_file(path).unwrap_err();
            assert_eq!(error, expected_error);
            let (_, changed) = apply_import_outcome(&mut current, ImportOutcome::Failed(error));
            assert!(!changed);
            assert_eq!(current.full_text(), before);
        }

        let before = current.full_text();
        let missing = read_markdown_file(&missing_path).unwrap_err();
        assert!(matches!(
            missing,
            MarkdownFileError::Io(std::io::ErrorKind::NotFound)
        ));
        let (_, changed) = apply_import_outcome(&mut current, ImportOutcome::Failed(missing));
        assert!(!changed);
        assert_eq!(current.full_text(), before);

        let (_, changed) = apply_import_outcome(&mut current, ImportOutcome::Cancelled);
        assert!(!changed);
        assert_eq!(current.full_text(), before);

        let exact_limit_path = directory.path("exact-limit.md");
        fs::write(&exact_limit_path, vec![b'x'; MAX_MARKDOWN_FILE_BYTES]).unwrap();
        assert_eq!(
            read_markdown_file(&exact_limit_path).unwrap().len_bytes(),
            MAX_MARKDOWN_FILE_BYTES
        );
    }

    #[test]
    fn markdown_export_requires_confirmation_and_leaves_existing_files_on_failure() {
        let directory = TestDirectory::new();
        let output_path = directory.path("export.md");
        let exact_limit = "x".repeat(MAX_MARKDOWN_FILE_BYTES);
        let next_content = "replacement 🙂";

        write_markdown_file(&output_path, "first version", false).unwrap();
        assert_eq!(fs::read_to_string(&output_path).unwrap(), "first version");
        assert_eq!(
            write_markdown_file(&output_path, next_content, false),
            Err(MarkdownFileError::OverwriteRequired)
        );
        assert_eq!(
            fs::read_to_string(&output_path).unwrap(),
            "first version",
            "a destination must not be overwritten without confirmation"
        );
        write_markdown_file(&output_path, next_content, true).unwrap();
        assert_eq!(fs::read_to_string(&output_path).unwrap(), next_content);

        let extensionless = directory.path("extensionless");
        let normalized = normalize_export_path(&extensionless).unwrap();
        write_markdown_file(&normalized, &exact_limit, false).unwrap();
        assert_eq!(normalized, directory.path("extensionless.md"));
        assert_eq!(
            fs::read(&normalized).unwrap().len(),
            MAX_MARKDOWN_FILE_BYTES
        );

        assert_eq!(
            write_markdown_file(&output_path, &format!("{exact_limit}x"), true),
            Err(MarkdownFileError::ExceedsLimit)
        );
        assert_eq!(fs::read_to_string(&output_path).unwrap(), next_content);
        assert_eq!(
            write_markdown_file(&directory.path("wrong.txt"), "text", false),
            Err(MarkdownFileError::InvalidExtension)
        );
        let vanished_target = directory.path("vanished.md");
        assert_eq!(
            write_markdown_file(&vanished_target, "text", true),
            Err(MarkdownFileError::OverwriteTargetChanged),
            "a confirmed target that disappears is not silently recreated"
        );
        assert!(!vanished_target.exists());

        let directory_target = directory.path("folder.md");
        fs::create_dir(&directory_target).unwrap();
        assert_eq!(
            inspect_export_target(&directory_target),
            Err(MarkdownFileError::InvalidTarget)
        );
        assert_eq!(
            fs::read_dir(&directory.0)
                .unwrap()
                .filter_map(Result::ok)
                .filter(|entry| entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".holonomy-export-"))
                .count(),
            0,
            "temporary export files are cleaned up after success and failure"
        );
    }

    #[cfg(unix)]
    #[test]
    fn markdown_export_uses_private_staging_and_preserves_existing_mode_bits() {
        use std::os::unix::fs::PermissionsExt;

        let directory = TestDirectory::new();
        let existing_path = directory.path("existing.md");
        fs::write(&existing_path, "old content").unwrap();
        fs::set_permissions(&existing_path, fs::Permissions::from_mode(0o640)).unwrap();

        let (temporary_path, temporary_file) = create_export_temp_file(&directory.0).unwrap();
        assert_eq!(
            temporary_file.metadata().unwrap().permissions().mode() & 0o077,
            0,
            "the staging file must not grant group or other access"
        );
        drop(temporary_file);
        fs::remove_file(temporary_path).unwrap();

        assert_eq!(
            write_markdown_file(&existing_path, "replacement", true),
            Ok(ExportWriteOutcome::Saved)
        );
        assert_eq!(fs::read_to_string(&existing_path).unwrap(), "replacement");
        assert_eq!(
            fs::metadata(&existing_path).unwrap().permissions().mode() & 0o777,
            0o640,
            "an atomic overwrite must preserve the destination's permission bits"
        );

        let new_path = directory.path("new.md");
        assert_eq!(
            write_markdown_file(&new_path, "private note", false),
            Ok(ExportWriteOutcome::Saved)
        );
        assert_eq!(
            fs::metadata(&new_path).unwrap().permissions().mode() & 0o077,
            0,
            "new Markdown exports must not be group- or world-readable"
        );
    }

    #[test]
    fn markdown_file_actions_confirm_replacements_and_preserve_cancellation() {
        let directory = TestDirectory::new();
        let imported_path = directory.path("incoming.md");
        let extensionless_export = directory.path("exported-note");
        let overwrite_path = directory.path("existing.md");
        let imported_source = "Imported from disk 🙂\nsecond line";
        fs::write(&imported_path, imported_source).unwrap();
        fs::write(&overwrite_path, "keep until confirmed").unwrap();

        let mut app = TestAppContext::single();
        let (view, cx) = app.add_window_view(|_, cx| {
            test_shell(
                MarkdownDraft::from_markdown("Keep current draft").unwrap(),
                cx.focus_handle(),
            )
        });
        let focus_handle = cx.update(|window, app| {
            let focus_handle = view.read(app).focus_handle.clone();
            window.focus(&focus_handle, app);
            focus_handle
        });
        assert!(cx.simulate_accessibility_activation().is_some());

        cx.simulate_keystrokes("ctrl-o");
        assert!(cx.did_prompt_for_paths());
        cx.simulate_path_prompt_response(|options| {
            assert!(options.files);
            assert!(!options.directories);
            assert!(!options.multiple);
            assert_eq!(
                options.extensions.as_ref().map(|extensions| extensions
                    .iter()
                    .map(|ext| ext.as_ref())
                    .collect::<Vec<_>>()),
                Some(vec!["md"])
            );
            None
        });
        cx.run_until_parked();
        assert_eq!(
            cx.update(|_, app| view.read(app).draft.full_text()),
            "Keep current draft"
        );

        cx.simulate_keystrokes("ctrl-o");
        let selected_import_path = imported_path.clone();
        cx.simulate_path_prompt_response(move |_| Some(vec![selected_import_path]));
        cx.run_until_parked();
        assert!(cx.has_pending_prompt());
        let (message, detail) = cx.pending_prompt().expect("draft replacement is confirmed");
        assert!(message.contains("Replace the current draft"));
        assert!(detail.contains("replace the entire in-memory draft"));
        cx.simulate_prompt_answer("Keep current draft");
        cx.run_until_parked();
        assert_eq!(
            cx.update(|_, app| view.read(app).draft.full_text()),
            "Keep current draft",
            "cancelling import preserves the existing draft"
        );

        cx.simulate_keystrokes("ctrl-o");
        let selected_import_path = imported_path.clone();
        cx.simulate_path_prompt_response(move |_| Some(vec![selected_import_path]));
        cx.run_until_parked();
        assert!(cx.has_pending_prompt());
        cx.simulate_prompt_answer("Replace draft");
        cx.run_until_parked();
        let (draft_text, busy, status) = cx.update(|_, app| {
            let shell = view.read(app);
            (
                shell.draft.full_text(),
                shell.file_operation_in_progress,
                shell.document_status.clone(),
            )
        });
        assert_eq!(draft_text, imported_source);
        assert!(!busy);
        assert!(status.contains("Imported Markdown"));

        cx.simulate_keystrokes("ctrl-s");
        let selected_export_path = extensionless_export.clone();
        cx.simulate_new_path_selection(move |_| Some(selected_export_path));
        cx.run_until_parked();
        assert_eq!(
            fs::read_to_string(directory.path("exported-note.md")).unwrap(),
            imported_source,
            "an extensionless save selection is exported as .md"
        );

        cx.simulate_keystrokes("ctrl-s");
        let selected_overwrite_path = overwrite_path.clone();
        cx.simulate_new_path_selection(move |_| Some(selected_overwrite_path));
        cx.run_until_parked();
        assert!(cx.has_pending_prompt());
        let (message, detail) = cx
            .pending_prompt()
            .expect("existing file asks before overwrite");
        assert!(message.contains("Overwrite existing Markdown file"));
        assert!(detail.contains("only be overwritten if you choose Overwrite"));
        cx.simulate_prompt_answer("Cancel");
        cx.run_until_parked();
        assert_eq!(
            fs::read_to_string(&overwrite_path).unwrap(),
            "keep until confirmed",
            "cancelling the overwrite prompt leaves the destination untouched"
        );

        cx.simulate_keystrokes("ctrl-s");
        let selected_overwrite_path = overwrite_path.clone();
        cx.simulate_new_path_selection(move |_| Some(selected_overwrite_path));
        cx.run_until_parked();
        assert!(cx.has_pending_prompt());
        cx.simulate_prompt_answer("Overwrite");
        cx.run_until_parked();
        assert_eq!(
            fs::read_to_string(&overwrite_path).unwrap(),
            imported_source
        );
        assert_eq!(
            cx.update(|_, app| view.read(app).focus_handle.clone()),
            focus_handle,
            "file dialogs return focus to the editor"
        );
    }

    #[test]
    fn default_sample_is_valid_multiline_markdown_source() {
        let draft = MarkdownDraft::from_markdown(SAMPLE_MARKDOWN_DRAFT).unwrap();
        assert_eq!(
            draft.full_text(),
            "# Your notes\n\nClick here and start typing in Markdown."
        );
        assert_eq!(SAMPLE_MARKDOWN_DRAFT.lines().count(), 3);
    }

    #[test]
    fn native_smoke_summaries_expose_only_lengths_and_ranges() {
        let mut draft = MarkdownDraft::from_markdown("secret").unwrap();
        let summary = native_text_summary(&draft);
        assert_eq!(summary, "bytes=6 utf16=6 selection=6..6 marked=None");
        assert!(!summary.contains("secret"));

        draft
            .replace_and_mark_utf16_range(6..6, "🙂", 2..2)
            .unwrap();
        assert_eq!(
            native_text_summary(&draft),
            "bytes=10 utf16=8 selection=8..8 marked=Some(6..8)"
        );
    }

    #[test]
    fn layout_geometry_returns_a_fragment_for_each_wrapped_row() {
        let mut cx = TestAppContext::single();
        let text = "alpha beta gamma delta";
        let layout = laid_out_text(&mut cx, text.to_owned(), px(72.));
        let wrapped = layout.line_layouts();
        let row_count = wrapped[0].wrap_boundaries().len() + 1;
        assert!(row_count > 1, "test text must wrap in the GPUI layout");

        let draft = MarkdownDraft::from_markdown(text).unwrap();
        let preview_window = first_preview_window(&draft);
        let bounds = preview_bounds_for_range(
            &draft,
            &preview_window,
            &layout,
            0..text.encode_utf16().count(),
        )
        .unwrap();
        assert_eq!(bounds.len(), row_count);
        assert!(bounds.iter().all(|bound| bound.size.width > px(0.)));
        assert!(
            bounds
                .windows(2)
                .all(|pair| pair[0].origin.y < pair[1].origin.y)
        );
    }

    #[test]
    fn layout_geometry_handles_newlines_empty_text_and_unicode() {
        let mut cx = TestAppContext::single();
        let text = "first\nsecond🙂";
        let layout = laid_out_text(&mut cx, text.to_owned(), px(400.));
        let draft = MarkdownDraft::from_markdown(text).unwrap();
        let preview_window = first_preview_window(&draft);
        let bounds = preview_bounds_for_range(
            &draft,
            &preview_window,
            &layout,
            0..text.encode_utf16().count(),
        )
        .unwrap();
        assert_eq!(bounds.len(), 2);
        assert!(bounds[0].origin.y < bounds[1].origin.y);

        let newline_bounds =
            preview_bounds_for_range(&draft, &preview_window, &layout, 5..6).unwrap();
        assert_eq!(newline_bounds.len(), 1);
        assert!(newline_bounds[0].size.width >= px(1.));

        let unicode = "A🙂e\u{301}Z";
        let unicode_layout = laid_out_text(&mut cx, unicode.to_owned(), px(400.));
        let unicode_draft = MarkdownDraft::from_markdown(unicode).unwrap();
        let unicode_window = first_preview_window(&unicode_draft);
        assert!(
            preview_bounds_for_range(&unicode_draft, &unicode_window, &unicode_layout, 1..3)
                .is_some()
        );
        assert!(
            preview_bounds_for_range(&unicode_draft, &unicode_window, &unicode_layout, 4..5)
                .is_some()
        );
        let after_emoji = unicode_layout.position_for_index("A🙂".len()).unwrap();
        assert_eq!(
            preview_index_for_point(
                &unicode_draft,
                &unicode_window,
                &unicode_layout,
                after_emoji
            ),
            Some(3)
        );

        let empty_layout = laid_out_text(&mut cx, String::new(), px(400.));
        let empty_draft = MarkdownDraft::from_markdown("").unwrap();
        let empty_window = first_preview_window(&empty_draft);
        let empty_bounds =
            preview_bounds_for_range(&empty_draft, &empty_window, &empty_layout, 0..0).unwrap();
        assert_eq!(empty_bounds.len(), 1);
        assert!(empty_bounds[0].size.width >= px(1.));
    }

    /// Caret and selection geometry for right-to-left text.
    ///
    /// `TextLayout::position_for_index` reports a logical position, which for an
    /// RTL run is the right edge of the character; drawing the caret there puts
    /// it one glyph off. The shell mirrors pure-RTL paragraphs so a caret moves
    /// left as the logical offset advances.
    #[test]
    fn layout_geometry_maps_rtl_carets_and_selection_fragments() {
        let mut cx = TestAppContext::single();
        let text = "אבג";
        let layout = laid_out_text(&mut cx, text.to_owned(), px(240.));
        let draft = MarkdownDraft::from_markdown(text).unwrap();
        let window = PreviewWindow::from_start(&draft, 0).unwrap();

        let caret_x = (0..=3)
            .map(|offset| {
                preview_bounds_for_range(&draft, &window, &layout, offset..offset).unwrap()[0]
                    .origin
                    .x
            })
            .collect::<Vec<_>>();
        assert!(
            caret_x.windows(2).all(|pair| pair[0] > pair[1]),
            "logical caret progression in an RTL run must move left: {caret_x:?}"
        );

        for range in [0..1, 1..2, 2..3, 0..3] {
            let fragments = preview_bounds_for_range(&draft, &window, &layout, range).unwrap();
            assert_eq!(fragments.len(), 1);
            assert!(fragments[0].size.width > px(0.));
            assert!(fragments[0].size.height > px(0.));
        }

        // Mixed-direction text must still produce sane fragments. The mirror is
        // not applied here (the paragraph is not pure RTL), so this asserts only
        // that the fallback path stays valid rather than claiming correct bidi
        // visual ordering.
        let mixed = "אבג abc";
        let mixed_layout = laid_out_text(&mut cx, mixed.to_owned(), px(300.));
        let mixed_draft = MarkdownDraft::from_markdown(mixed).unwrap();
        let mixed_window = PreviewWindow::from_start(&mixed_draft, 0).unwrap();
        let mixed_range = 0..mixed.encode_utf16().count();
        let mixed_bounds =
            preview_bounds_for_range(&mixed_draft, &mixed_window, &mixed_layout, mixed_range)
                .unwrap();
        assert!(!mixed_bounds.is_empty());
        assert!(
            mixed_bounds
                .iter()
                .all(|bounds| bounds.size.height > px(0.))
        );
    }

    /// A pure-RTL paragraph that wraps is not mirrored, because the helper has no
    /// per-row origin. Assert the fallback is at least finite and ordered rather
    /// than claiming wrapped RTL geometry is correct.
    #[test]
    fn wrapped_rtl_text_falls_back_without_scattering_fragments() {
        let mut cx = TestAppContext::single();
        let text = "שלום עולם ".repeat(20);
        let layout = laid_out_text(&mut cx, text.clone(), px(120.));
        let draft = MarkdownDraft::from_markdown(&text).unwrap();
        let window = PreviewWindow::from_start(&draft, 0).unwrap();
        assert!(
            !layout
                .line_layouts()
                .first()
                .expect("one paragraph")
                .wrap_boundaries()
                .is_empty(),
            "fixture must wrap, or this test proves nothing"
        );
        let bounds =
            preview_bounds_for_range(&draft, &window, &layout, 0..text.encode_utf16().count())
                .unwrap();
        assert!(!bounds.is_empty());
        assert!(bounds.iter().all(|bounds| bounds.size.height > px(0.)));
    }

    #[test]
    fn layout_geometry_rejects_ranges_beyond_the_shaped_preview() {
        let mut cx = TestAppContext::single();
        let full = format!("{}outside", "x".repeat(MAX_NATIVE_TEXT_QUERY_BYTES));
        let draft = MarkdownDraft::from_markdown(&full).unwrap();
        let (_, preview) = draft
            .text_for_utf16_range(0..full.encode_utf16().count(), MAX_NATIVE_TEXT_QUERY_BYTES)
            .unwrap();
        let preview_window = first_preview_window(&draft);
        let layout = laid_out_text(&mut cx, preview.to_owned(), px(360.));
        let end = preview.encode_utf16().count();
        assert!(preview_byte_range(&draft, &preview_window, &layout, end..end).is_some());
        assert!(preview_byte_range(&draft, &preview_window, &layout, end..end + 1).is_none());
        assert!(preview_bounds_for_range(&draft, &preview_window, &layout, end..end + 1).is_none());
    }

    #[test]
    fn moving_preview_window_maps_global_utf16_geometry_across_the_4k_boundary() {
        let source = format!(
            "{}🙂{}",
            "x".repeat(MAX_NATIVE_TEXT_QUERY_BYTES - 2),
            "z".repeat(5000)
        );
        let draft = MarkdownDraft::from_markdown(&source).unwrap();
        let first = first_preview_window(&draft);
        assert_eq!(first.bytes, 0..MAX_NATIVE_TEXT_QUERY_BYTES - 2);
        assert_eq!(first.utf16.end, MAX_NATIVE_TEXT_QUERY_BYTES - 2);

        let selection = MAX_NATIVE_TEXT_QUERY_BYTES - 2..MAX_NATIVE_TEXT_QUERY_BYTES + 6;
        let window = PreviewWindow::for_global_range(&draft, selection.clone()).unwrap();
        assert!(
            window.bytes.start > 0,
            "the preview must move past byte zero"
        );
        assert!(window.bytes.len() <= MAX_NATIVE_TEXT_QUERY_BYTES);
        assert!(window.contains_global_range(&draft, selection.clone()));
        assert!(
            first
                .global_utf16_range_to_local_bytes(&draft, selection.clone())
                .is_none()
        );

        let local_bytes = window
            .global_utf16_range_to_local_bytes(&draft, selection.clone())
            .unwrap();
        assert_eq!(
            window.local_byte_range_to_global_utf16(&draft, local_bytes.clone()),
            Ok(selection.clone())
        );
        assert_eq!(
            window.global_utf16_range_to_local_utf16(selection.clone()),
            Some((selection.start - window.utf16.start)..(selection.end - window.utf16.start))
        );

        let (actual, text) =
            native_text_for_preview_window_range(&draft, &window, 0..source.encode_utf16().count())
                .unwrap();
        assert_eq!(actual, window.utf16);
        assert_eq!(text, window.text(&draft));
        assert!(text.len() <= MAX_NATIVE_TEXT_QUERY_BYTES);

        let mut cx = TestAppContext::single();
        let layout = laid_out_text(&mut cx, window.text(&draft).to_owned(), px(360.));
        let bounds = preview_bounds_for_range(&draft, &window, &layout, selection.clone())
            .expect("global selection maps into the local preview layout");
        assert!(!bounds.is_empty());

        let after_emoji = MAX_NATIVE_TEXT_QUERY_BYTES..MAX_NATIVE_TEXT_QUERY_BYTES;
        let local_after_emoji = window
            .global_utf16_range_to_local_bytes(&draft, after_emoji.clone())
            .unwrap()
            .start;
        let caret_point = layout.position_for_index(local_after_emoji).unwrap();
        assert_eq!(
            preview_index_for_point(&draft, &window, &layout, caret_point),
            Some(MAX_NATIVE_TEXT_QUERY_BYTES)
        );
    }

    #[test]
    fn preview_window_at_unicode_draft_tail_keeps_the_last_character_and_eof_caret() {
        // Deliberately the same 64 KiB fixture this test has always used, and
        // deliberately *not* sized from MAX_MARKDOWN_DRAFT_BYTES. Its subject is
        // where a 4 KiB window boundary falls inside a multi-byte tail: the
        // assertion below requires `draft_end - 4096` to land mid-character, so
        // the fixture's geometry is load-bearing and must not scale with a
        // constant that has nothing to do with window boundaries.
        let source = format!("{}é", "🙂éx".repeat(9362));
        assert_eq!(
            source.len(),
            64 * 1024,
            "the fixture geometry is load-bearing"
        );
        let draft = MarkdownDraft::from_markdown(&source).unwrap();
        let draft_end = draft.len_bytes();
        let naive_start = draft_end.saturating_sub(MAX_NATIVE_TEXT_QUERY_BYTES);
        let naive_window = PreviewWindow::from_start(&draft, naive_start).unwrap();
        assert!(
            naive_window.bytes.end < draft_end,
            "a fixed byte start can leave the final code point outside the preview"
        );

        let tail_window = PreviewWindow::ending_at_draft_tail(&draft).unwrap();
        assert_eq!(tail_window.bytes.end, draft_end);
        assert!(tail_window.bytes.len() <= MAX_NATIVE_TEXT_QUERY_BYTES);
        assert!(source.is_char_boundary(tail_window.bytes.start));
        assert!(tail_window.text(&draft).ends_with('é'));

        let end_utf16 = source.encode_utf16().count();
        let eof_caret = end_utf16..end_utf16;
        let caret_window = PreviewWindow::for_global_range(&draft, eof_caret.clone()).unwrap();
        assert_eq!(caret_window.bytes.end, draft_end);
        assert!(caret_window.bytes.len() > 0);
        assert!(caret_window.contains_global_range(&draft, eof_caret));
    }

    #[test]
    fn find_selection_moves_the_active_preview_to_matches_outside_the_current_window() {
        let source = format!("needle{}needle", "x".repeat(5000));
        let mut app = TestAppContext::single();
        let (view, cx) = app.add_window_view(|_, cx| {
            let mut draft = MarkdownDraft::from_markdown(&source).unwrap();
            draft.set_selection_utf16(0..6).unwrap();
            OfflineShell {
                draft,
                focus_handle: cx.focus_handle(),
                preview_layout: TextLayout::default(),
                preview_scroll_handle: ScrollHandle::new(),
                preview_window: PreviewWindow::default(),
                preview_scroll_state: PreviewScrollState::default(),
                last_preview_reveal: None,
                selection_drag_anchor_utf16: None,
                document_status: "In-memory draft · .md import/export · 10 MiB editor limit."
                    .into(),
                file_operation_in_progress: false,
                protected: None,
                pending_protected: None,
                passphrase_input: MarkdownDraft::new(),
                first_passphrase: String::new(),
                search_input: MarkdownDraft::new(),
                search_open: false,
                search_focus_handle: cx.focus_handle(),
                search_match_count: None,
            }
        });
        cx.update(|_, app| view.update(app, |shell, _| shell.refresh_preview_window()));
        assert_eq!(
            cx.update(|_, app| view.read(app).preview_window.bytes.start),
            0
        );

        assert!(cx.update(|_, app| {
            view.update(app, |shell, _| {
                apply_find_action(&mut shell.draft, FindAction::Next)
            })
        }));
        cx.update(|_, app| view.update(app, |shell, _| shell.refresh_preview_window()));
        let (selection, contains_match) = cx.update(|_, app| {
            let shell = view.read(app);
            (
                shell.draft.selection_utf16(),
                shell
                    .preview_window
                    .contains_global_range(&shell.draft, 5006..5012),
            )
        });
        assert_eq!(selection, 5006..5012);
        assert!(contains_match);
        assert!(cx.update(|_, app| view.read(app).preview_window.bytes.start > 0));

        assert!(cx.update(|_, app| {
            view.update(app, |shell, _| {
                apply_find_action(&mut shell.draft, FindAction::Previous)
            })
        }));
        cx.update(|_, app| view.update(app, |shell, _| shell.refresh_preview_window()));
        let (selection, contains_match) = cx.update(|_, app| {
            let shell = view.read(app);
            (
                shell.draft.selection_utf16(),
                shell
                    .preview_window
                    .contains_global_range(&shell.draft, 0..6),
            )
        });
        assert_eq!(selection, 0..6);
        assert!(contains_match);
    }

    #[test]
    fn moving_window_routes_selection_ime_deletion_formatting_and_history_across_4k() {
        let prefix = "x".repeat(MAX_NATIVE_TEXT_QUERY_BYTES - 2);
        let tail = "Z".repeat(5000);
        let original = format!("{prefix}🙂{tail}");
        let boundary_selection = MAX_NATIVE_TEXT_QUERY_BYTES - 2..MAX_NATIVE_TEXT_QUERY_BYTES;

        let mut selected = MarkdownDraft::from_markdown(&original).unwrap();
        selected
            .set_selection_utf16_oriented(boundary_selection.clone(), true)
            .unwrap();
        let window =
            PreviewWindow::for_global_range(&selected, boundary_selection.clone()).unwrap();
        assert!(window.bytes.start > 0);
        assert!(window.contains_global_range(&selected, boundary_selection.clone()));
        assert_eq!(selected.selection_utf16(), boundary_selection);
        assert!(selected.selection_reversed());
        assert!(
            window
                .global_utf16_range_to_local_bytes(&selected, boundary_selection.clone())
                .is_some()
        );

        let mut formatted = MarkdownDraft::from_markdown(&original).unwrap();
        formatted
            .set_selection_utf16(boundary_selection.clone())
            .unwrap();
        let window =
            PreviewWindow::for_global_range(&formatted, boundary_selection.clone()).unwrap();
        assert_eq!(
            apply_format_action(&mut formatted, &window, FormatAction::Bold),
            Ok(true)
        );
        let bold = format!("{prefix}**🙂**{tail}");
        assert_eq!(formatted.full_text(), bold);
        assert!(formatted.undo());
        assert_eq!(formatted.full_text(), original);
        assert_eq!(formatted.selection_utf16(), boundary_selection);
        assert!(formatted.redo());
        assert_eq!(formatted.full_text(), bold);

        let mut replaced = MarkdownDraft::from_markdown(&original).unwrap();
        replaced
            .set_selection_utf16(boundary_selection.clone())
            .unwrap();
        let window =
            PreviewWindow::for_global_range(&replaced, boundary_selection.clone()).unwrap();
        replace_native_text(
            &mut replaced,
            &window,
            Some(boundary_selection.clone()),
            "é",
        )
        .unwrap();
        let replacement = format!("{prefix}é{tail}");
        assert_eq!(replaced.full_text(), replacement);
        assert!(replaced.undo());
        assert_eq!(replaced.full_text(), original);
        assert!(replaced.redo());
        assert_eq!(replaced.full_text(), replacement);

        let mut ime = MarkdownDraft::from_markdown(&original).unwrap();
        ime.set_selection_utf16(boundary_selection.clone()).unwrap();
        let window = PreviewWindow::for_global_range(&ime, boundary_selection.clone()).unwrap();
        replace_and_mark_native_text(
            &mut ime,
            &window,
            Some(boundary_selection.clone()),
            "かな🙂",
            Some(2..4),
        )
        .unwrap();
        let composed = format!("{prefix}かな🙂{tail}");
        assert_eq!(ime.full_text(), composed);
        assert_eq!(ime.marked_range_utf16(), Some(4094..4098));
        assert_eq!(ime.selection_utf16(), 4096..4098);
        ime.unmark_text();
        assert!(ime.undo());
        assert_eq!(ime.full_text(), original);
        assert_eq!(ime.selection_utf16(), boundary_selection);
        assert!(ime.redo());
        assert_eq!(ime.full_text(), composed);

        let mut deleted = MarkdownDraft::from_markdown(&original).unwrap();
        let caret = MAX_NATIVE_TEXT_QUERY_BYTES..MAX_NATIVE_TEXT_QUERY_BYTES;
        deleted.set_selection_utf16(caret.clone()).unwrap();
        let window = PreviewWindow::for_global_range(&deleted, caret).unwrap();
        delete_native_text(&mut deleted, &window, true).unwrap();
        let without_emoji = format!("{prefix}{tail}");
        assert_eq!(deleted.full_text(), without_emoji);
        assert!(deleted.undo());
        assert_eq!(deleted.full_text(), original);
        assert!(deleted.redo());
        assert_eq!(deleted.full_text(), without_emoji);
    }

    /// Typing across the 4 KiB preview/native-query boundary must keep working:
    /// the bound is a window, not a wall. Caret starts one byte before the
    /// boundary of a >8 KiB draft; two dispatched `q` keystrokes must insert,
    /// advance the global caret past the boundary, and leave the preview
    /// window containing the caret. This pins the accessibility smoke's
    /// over-limit refusal to the *window* (where the refusal is by design)
    /// rather than to editing in general.
    #[test]
    fn typing_across_the_4k_preview_boundary_inserts_and_advances_the_caret() {
        let mut app = TestAppContext::single();
        let source = "x".repeat(2 * MAX_NATIVE_TEXT_QUERY_BYTES + 16);
        let original_len = source.len();
        let (view, cx) = app.add_window_view(move |_, cx| {
            let mut draft = MarkdownDraft::from_markdown(&source).unwrap();
            draft
                .set_selection_utf16(
                    (MAX_NATIVE_TEXT_QUERY_BYTES - 1)..(MAX_NATIVE_TEXT_QUERY_BYTES - 1),
                )
                .unwrap();
            OfflineShell {
                draft,
                focus_handle: cx.focus_handle(),
                preview_layout: TextLayout::default(),
                preview_scroll_handle: ScrollHandle::new(),
                preview_window: PreviewWindow::default(),
                preview_scroll_state: PreviewScrollState::default(),
                last_preview_reveal: None,
                selection_drag_anchor_utf16: None,
                document_status: "In-memory draft".into(),
                file_operation_in_progress: false,
                protected: None,
                pending_protected: None,
                passphrase_input: MarkdownDraft::new(),
                first_passphrase: String::new(),
                search_input: MarkdownDraft::new(),
                search_open: false,
                search_focus_handle: cx.focus_handle(),
                search_match_count: None,
            }
        });
        let focus_handle = cx.update(|_, app| view.read(app).focus_handle.clone());
        cx.update(|window, app| window.focus(&focus_handle, app));
        assert!(cx.simulate_accessibility_activation().is_some());
        cx.update(|_, app| {
            view.update(app, |shell, cx| {
                shell.refresh_preview_window();
                cx.notify();
            });
        });
        cx.run_until_parked();

        cx.simulate_keystrokes("q");
        cx.run_until_parked();
        cx.simulate_keystrokes("q");
        cx.run_until_parked();

        let (len_bytes, caret, window, at_boundary, window_contains_caret) = cx.update(|_, app| {
            let shell = view.read(app);
            let text = shell.draft.full_text();
            (
                shell.draft.len_bytes(),
                shell.draft.selection_utf16(),
                shell.preview_window.clone(),
                text[MAX_NATIVE_TEXT_QUERY_BYTES - 1..MAX_NATIVE_TEXT_QUERY_BYTES + 1].to_owned(),
                shell
                    .preview_window
                    .contains_global_range(&shell.draft, shell.draft.selection_utf16()),
            )
        });
        assert_eq!(len_bytes, original_len + 2, "both keystrokes must insert");
        assert_eq!(at_boundary, "qq");
        assert_eq!(
            caret,
            (MAX_NATIVE_TEXT_QUERY_BYTES + 1)..(MAX_NATIVE_TEXT_QUERY_BYTES + 1),
            "global caret advances past the boundary"
        );
        assert!(
            window_contains_caret,
            "preview window must contain the caret after crossing"
        );
        assert!(window.bytes.len() <= MAX_NATIVE_TEXT_QUERY_BYTES);

        // Backspace deletes back across the boundary: first to exactly
        // 4096, then below it (one backspace alone only reaches 4096).
        cx.simulate_keystrokes("backspace");
        cx.run_until_parked();
        let (len_after, caret_after) = cx.update(|_, app| {
            let shell = view.read(app);
            (shell.draft.len_bytes(), shell.draft.selection_utf16())
        });
        assert_eq!(len_after, original_len + 1);
        assert_eq!(
            caret_after,
            MAX_NATIVE_TEXT_QUERY_BYTES..MAX_NATIVE_TEXT_QUERY_BYTES
        );
        cx.simulate_keystrokes("backspace");
        cx.run_until_parked();
        let (len_below, caret_below) = cx.update(|_, app| {
            let shell = view.read(app);
            (shell.draft.len_bytes(), shell.draft.selection_utf16())
        });
        assert_eq!(len_below, original_len);
        assert_eq!(
            caret_below,
            (MAX_NATIVE_TEXT_QUERY_BYTES - 1)..(MAX_NATIVE_TEXT_QUERY_BYTES - 1),
            "second backspace crosses below the 4096 boundary"
        );
    }

    /// The accessibility limit smoke's exact scenario, at the dispatched-
    /// keystroke level: a 4,095-byte draft fills one preview window, the
    /// caret sits at its end (== the window's end). Typing `q` reaches
    /// 4,096 bytes; typing `z` next is the keystroke the native smoke
    /// asserts is refused. This test records what the shell actually does
    /// with that keystroke through the same dispatch the previous boundary
    /// test uses, and where the caret/window end up either way.
    #[test]
    fn typing_at_a_full_preview_windows_end_matches_the_smoke_scenario() {
        let mut app = TestAppContext::single();
        let source = "x".repeat(MAX_NATIVE_TEXT_QUERY_BYTES - 1);
        let (view, cx) = app.add_window_view(move |_, cx| {
            let mut draft = MarkdownDraft::from_markdown(&source).unwrap();
            let end = draft.len_bytes();
            draft.set_selection_utf16(end..end).unwrap();
            OfflineShell {
                draft,
                focus_handle: cx.focus_handle(),
                preview_layout: TextLayout::default(),
                preview_scroll_handle: ScrollHandle::new(),
                preview_window: PreviewWindow::default(),
                preview_scroll_state: PreviewScrollState::default(),
                last_preview_reveal: None,
                selection_drag_anchor_utf16: None,
                document_status: "In-memory draft".into(),
                file_operation_in_progress: false,
                protected: None,
                pending_protected: None,
                passphrase_input: MarkdownDraft::new(),
                first_passphrase: String::new(),
                search_input: MarkdownDraft::new(),
                search_open: false,
                search_focus_handle: cx.focus_handle(),
                search_match_count: None,
            }
        });
        let focus_handle = cx.update(|_, app| view.read(app).focus_handle.clone());
        cx.update(|window, app| window.focus(&focus_handle, app));
        assert!(cx.simulate_accessibility_activation().is_some());
        cx.update(|_, app| {
            view.update(app, |shell, cx| {
                shell.refresh_preview_window();
                cx.notify();
            });
        });
        cx.run_until_parked();

        // The window is full: every byte of the window is the whole draft,
        // and the caret is at its end.
        let (window, caret) = cx.update(|_, app| {
            let shell = view.read(app);
            (
                shell.preview_window.bytes.clone(),
                shell.draft.selection_utf16(),
            )
        });
        assert_eq!(window, 0..MAX_NATIVE_TEXT_QUERY_BYTES - 1);
        assert_eq!(
            caret,
            (MAX_NATIVE_TEXT_QUERY_BYTES - 1)..(MAX_NATIVE_TEXT_QUERY_BYTES - 1)
        );

        // Smoke step 1: `q` fills the window exactly.
        cx.simulate_keystrokes("q");
        cx.run_until_parked();
        let (text, caret, window) = cx.update(|_, app| {
            let shell = view.read(app);
            (
                shell.draft.full_text(),
                shell.draft.selection_utf16(),
                shell.preview_window.bytes.clone(),
            )
        });
        assert_eq!(
            text,
            format!("{}q", "x".repeat(MAX_NATIVE_TEXT_QUERY_BYTES - 1))
        );
        assert_eq!(
            caret,
            MAX_NATIVE_TEXT_QUERY_BYTES..MAX_NATIVE_TEXT_QUERY_BYTES
        );
        assert_eq!(
            window.end, MAX_NATIVE_TEXT_QUERY_BYTES,
            "caret at the full window's end"
        );

        // Smoke step 2: `z` at the full window's end. Record the outcome
        // in the assertion message so a behaviour change is diagnosable
        // from CI output alone.
        cx.simulate_keystrokes("z");
        cx.run_until_parked();
        let (text_after, caret_after, window_after, a11y_value) = cx.update(|_, app| {
            let shell = view.read(app);
            (
                shell.draft.full_text(),
                shell.draft.selection_utf16(),
                shell.preview_window.bytes.clone(),
                accessibility_preview_value(&shell.draft, &shell.preview_window),
            )
        });
        assert_eq!(
            text_after,
            format!("{}qz", "x".repeat(MAX_NATIVE_TEXT_QUERY_BYTES - 1)),
            "dispatched keystroke at a full window's end must insert (len={} caret={caret_after:?} window={window_after:?})",
            text_after.len()
        );
        assert_eq!(
            caret_after,
            (MAX_NATIVE_TEXT_QUERY_BYTES + 1)..(MAX_NATIVE_TEXT_QUERY_BYTES + 1)
        );
        assert!(
            window_after.start > 0,
            "window must shift by one so the caret stays inside it: {window_after:?}"
        );
        assert_eq!(window_after.end, MAX_NATIVE_TEXT_QUERY_BYTES + 1);
        assert_eq!(
            a11y_value.len(),
            MAX_NATIVE_TEXT_QUERY_BYTES,
            "accessibility payload stays within the 4 KiB bound (window-local text)"
        );
    }

    #[test]
    fn shell_moves_a_64k_preview_and_keeps_global_accessibility_selection_local() {
        let mut app = TestAppContext::single();
        let source = "x".repeat(holonomy_v7_text_window::MAX_MARKDOWN_DRAFT_BYTES);
        let (view, cx) = app.add_window_view(move |_, cx| {
            let mut draft = MarkdownDraft::from_markdown(&source).unwrap();
            draft.set_selection_utf16(0..0).unwrap();
            OfflineShell {
                draft,
                focus_handle: cx.focus_handle(),
                preview_layout: TextLayout::default(),
                preview_scroll_handle: ScrollHandle::new(),
                preview_window: PreviewWindow::default(),
                preview_scroll_state: PreviewScrollState::default(),
                last_preview_reveal: None,
                selection_drag_anchor_utf16: None,
                document_status: "In-memory draft · .md import/export · 10 MiB editor limit."
                    .into(),
                file_operation_in_progress: false,
                protected: None,
                pending_protected: None,
                passphrase_input: MarkdownDraft::new(),
                first_passphrase: String::new(),
                search_input: MarkdownDraft::new(),
                search_open: false,
                search_focus_handle: cx.focus_handle(),
                search_match_count: None,
            }
        });
        assert!(cx.simulate_accessibility_activation().is_some());
        cx.run_until_parked();
        assert_eq!(
            cx.update(|_, app| view.read(app).preview_window.bytes.clone()),
            0..MAX_NATIVE_TEXT_QUERY_BYTES
        );
        let focus_handle = cx.update(|_, app| view.read(app).focus_handle.clone());
        cx.update(|window, app| window.focus(&focus_handle, app));
        let boundary_caret = MAX_NATIVE_TEXT_QUERY_BYTES..MAX_NATIVE_TEXT_QUERY_BYTES;
        cx.update(|_, app| {
            view.update(app, |shell, cx| {
                shell
                    .draft
                    .set_selection_utf16(boundary_caret.clone())
                    .unwrap();
                shell.refresh_preview_window();
                cx.notify();
            });
        });
        cx.run_until_parked();
        cx.simulate_keystrokes("right");
        cx.run_until_parked();
        let (window_start, selection) = cx.update(|_, app| {
            let shell = view.read(app);
            (
                shell.preview_window.bytes.start,
                shell.draft.selection_utf16(),
            )
        });
        assert!(window_start > 0);
        assert_eq!(
            selection,
            MAX_NATIVE_TEXT_QUERY_BYTES + 1..MAX_NATIVE_TEXT_QUERY_BYTES + 1
        );

        let global_selection = MAX_NATIVE_TEXT_QUERY_BYTES - 1..MAX_NATIVE_TEXT_QUERY_BYTES + 4;
        cx.update(|_, app| {
            view.update(app, |shell, cx| {
                shell
                    .draft
                    .set_selection_utf16_oriented(global_selection.clone(), true)
                    .unwrap();
                shell.refresh_preview_window();
                cx.notify();
            });
        });
        cx.run_until_parked();
        let (window, local_selection, value) = cx.update(|_, app| {
            let shell = view.read(app);
            (
                shell.preview_window.clone(),
                shell
                    .preview_window
                    .global_utf16_range_to_local_utf16(shell.draft.selection_utf16())
                    .unwrap(),
                accessibility_preview_value(&shell.draft, &shell.preview_window),
            )
        });
        assert!(window.bytes.start > 0);
        assert_eq!(
            local_selection.start,
            global_selection.start - window.utf16.start
        );
        assert_eq!(
            local_selection.end,
            global_selection.end - window.utf16.start
        );
        assert_eq!(value.len(), window.bytes.len());
        assert!(value.len() <= MAX_NATIVE_TEXT_QUERY_BYTES);

        let selection_update = cx
            .accessibility_tree_update()
            .expect("moving the window and selection updates the accessible value");
        let input = selection_update
            .nodes
            .iter()
            .find(|(_, node)| node.role() == Role::TextInput)
            .map(|(_, node)| node)
            .expect("the active preview is exposed as a text input");
        assert_eq!(input.value(), Some(value.as_str()));
        let selection = input
            .text_selection()
            .expect("the bounded preview maps the global selection locally");
        assert_eq!(selection.anchor.character_index, local_selection.end);
        assert_eq!(selection.focus.character_index, local_selection.start);

        let far_caret = 60_000..60_000;
        cx.update(|_, app| {
            view.update(app, |shell, cx| {
                shell.draft.set_selection_utf16(far_caret.clone()).unwrap();
                shell.refresh_preview_window();
                cx.notify();
            });
        });
        cx.run_until_parked();
        cx.update(|window, app| {
            window.draw(app).clear(app);
            assert!(window.simulate_next_frame(app) > 0);
            window.draw(app).clear(app);
        });
        cx.run_until_parked();
        let (window_start, contains_caret, preview_len) = cx.update(|_, app| {
            let shell = view.read(app);
            (
                shell.preview_window.bytes.start,
                shell
                    .preview_window
                    .contains_global_range(&shell.draft, far_caret.clone()),
                shell.preview_layout.text().len(),
            )
        });
        assert!(window_start > MAX_NATIVE_TEXT_QUERY_BYTES);
        assert!(contains_caret);
        assert!(preview_len <= MAX_NATIVE_TEXT_QUERY_BYTES);
        let (caret_bounds, viewport, scroll_offset, max_scroll_offset) = cx.update(|_, app| {
            let shell = view.read(app);
            (
                shell.preview_bounds_for_range(far_caret.clone()).unwrap(),
                shell.preview_scroll_handle.bounds(),
                shell.preview_scroll_handle.offset(),
                shell.preview_scroll_handle.max_offset(),
            )
        });
        assert!(caret_bounds.origin.y >= viewport.top());
        assert!(
            caret_bounds.bottom() <= viewport.bottom(),
            "caret bounds {caret_bounds:?} exceed viewport {viewport:?}; offset {scroll_offset:?}, max {max_scroll_offset:?}"
        );

        let previous_reveal_key = cx.update(|_, app| {
            view.read(app)
                .last_preview_reveal
                .clone()
                .expect("the first caret reveal was recorded")
        });
        cx.simulate_resize(size(px(640.), px(420.)));
        cx.run_until_parked();
        let resized_reveal_key = cx.update(|_, app| {
            view.read(app)
                .last_preview_reveal
                .clone()
                .expect("the resized caret reveal was recorded")
        });
        assert_ne!(
            resized_reveal_key, previous_reveal_key,
            "window size changes must schedule a fresh caret reveal"
        );
        cx.update(|window, app| {
            window.draw(app).clear(app);
            assert!(window.simulate_next_frame(app) > 0);
            window.draw(app).clear(app);
        });
        cx.run_until_parked();
        let (resized_caret, resized_viewport, resized_offset, resized_max_offset) =
            cx.update(|_, app| {
                let shell = view.read(app);
                (
                    shell.preview_bounds_for_range(far_caret.clone()).unwrap(),
                    shell.preview_scroll_handle.bounds(),
                    shell.preview_scroll_handle.offset(),
                    shell.preview_scroll_handle.max_offset(),
                )
            });
        assert!(resized_caret.origin.y >= resized_viewport.top());
        assert!(
            resized_caret.bottom() <= resized_viewport.bottom(),
            "resized caret bounds {resized_caret:?} exceed viewport {resized_viewport:?}; offset {resized_offset:?}, max {resized_max_offset:?}"
        );
    }

    #[test]
    fn preview_refills_from_preceding_text_after_deleting_the_tail_window() {
        let mut app = TestAppContext::single();
        let source = "x".repeat(holonomy_v7_text_window::MAX_MARKDOWN_DRAFT_BYTES);
        let source_len = source.len();
        let end = source.encode_utf16().count();
        let (view, cx) = app.add_window_view(move |_, cx| {
            let mut draft = MarkdownDraft::from_markdown(&source).unwrap();
            draft.set_selection_utf16(end..end).unwrap();
            OfflineShell {
                draft,
                focus_handle: cx.focus_handle(),
                preview_layout: TextLayout::default(),
                preview_scroll_handle: ScrollHandle::new(),
                preview_window: PreviewWindow::default(),
                preview_scroll_state: PreviewScrollState::default(),
                last_preview_reveal: None,
                selection_drag_anchor_utf16: None,
                document_status: "In-memory draft · .md import/export · 10 MiB editor limit."
                    .into(),
                file_operation_in_progress: false,
                protected: None,
                pending_protected: None,
                passphrase_input: MarkdownDraft::new(),
                first_passphrase: String::new(),
                search_input: MarkdownDraft::new(),
                search_open: false,
                search_focus_handle: cx.focus_handle(),
                search_match_count: None,
            }
        });
        assert!(cx.simulate_accessibility_activation().is_some());
        cx.run_until_parked();

        let tail_window = cx.update(|_, app| view.read(app).preview_window.clone());
        assert!(tail_window.bytes.start > 0);
        assert_eq!(tail_window.bytes.end, source_len);
        assert!(tail_window.bytes.len() <= MAX_NATIVE_TEXT_QUERY_BYTES);

        cx.update(|_, app| {
            view.update(app, |shell, cx| {
                replace_native_text(
                    &mut shell.draft,
                    &shell.preview_window,
                    Some(tail_window.utf16.clone()),
                    "",
                )
                .unwrap();
                shell.refresh_preview_window();
                cx.notify();
            });
        });
        cx.run_until_parked();

        let (draft_len, preview_window, preview_len) = cx.update(|_, app| {
            let shell = view.read(app);
            (
                shell.draft.len_bytes(),
                shell.preview_window.clone(),
                accessibility_preview_value(&shell.draft, &shell.preview_window).len(),
            )
        });
        assert!(
            draft_len > 0,
            "deleting the tail window must retain prior text"
        );
        assert!(
            preview_window.bytes.start < preview_window.bytes.end,
            "the preview must not become empty when prior draft content remains"
        );
        assert_eq!(preview_window.bytes.end, draft_len);
        assert_eq!(preview_len, preview_window.bytes.len());
        assert!(preview_len <= MAX_NATIVE_TEXT_QUERY_BYTES);
    }

    #[test]
    fn bounded_source_preview_scrolls_and_hit_testing_tracks_scrolled_text() {
        let mut app = TestAppContext::single();
        let source = "line\n".repeat(1000);
        let (view, cx) = app.add_window_view(move |_, cx| {
            let mut draft = MarkdownDraft::from_markdown(&source).unwrap();
            draft.set_selection_utf16(0..0).unwrap();
            OfflineShell {
                draft,
                focus_handle: cx.focus_handle(),
                preview_layout: TextLayout::default(),
                preview_scroll_handle: ScrollHandle::new(),
                preview_window: PreviewWindow::default(),
                preview_scroll_state: PreviewScrollState::default(),
                last_preview_reveal: None,
                selection_drag_anchor_utf16: None,
                document_status: "In-memory draft · .md import/export · 10 MiB editor limit."
                    .into(),
                file_operation_in_progress: false,
                protected: None,
                pending_protected: None,
                passphrase_input: MarkdownDraft::new(),
                first_passphrase: String::new(),
                search_input: MarkdownDraft::new(),
                search_open: false,
                search_focus_handle: cx.focus_handle(),
                search_match_count: None,
            }
        });
        assert!(cx.simulate_accessibility_activation().is_some());
        cx.run_until_parked();

        let (scroll_handle, scroll_bounds) = cx.update(|_, app| {
            let shell = view.read(app);
            (
                shell.preview_scroll_handle.clone(),
                shell.preview_scroll_handle.bounds(),
            )
        });
        assert!(
            scroll_handle.max_offset().y > px(0.),
            "a 4 KiB preview with many lines must have a scrollable viewport"
        );

        let scroll_point = point(
            scroll_bounds.origin.x + px(20.),
            scroll_bounds.origin.y + px(20.),
        );
        cx.simulate_event(gpui::ScrollEvent {
            position: scroll_point,
            delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-160.))),
            modifiers: gpui::Modifiers::none(),
            touch_phase: gpui::TouchPhase::Moved,
            source: gpui::ScrollSource::Pointer,
        });
        cx.run_until_parked();
        assert!(scroll_handle.offset().y < px(0.));

        let click_point = cx.update(|_, app| {
            view.read(app)
                .preview_layout
                .position_for_index(102)
                .expect("the scrolled source index must be laid out")
        });
        let viewport = scroll_handle.bounds();
        assert!(click_point.y >= viewport.top() && click_point.y <= viewport.bottom());
        assert_eq!(
            cx.update(|_, app| view.read(app).preview_index_for_point(click_point)),
            Some(102),
            "point-to-index mapping must include the current scroll offset"
        );

        cx.simulate_mouse_down(click_point, MouseButton::Left, gpui::Modifiers::none());
        cx.simulate_mouse_up(click_point, MouseButton::Left, gpui::Modifiers::none());
        assert_eq!(
            cx.update(|_, app| view.read(app).draft.selection_utf16()),
            102..102,
            "clicking scrolled source must place the native UTF-16 caret"
        );
    }

    #[test]
    fn continuous_preview_scroll_shifts_overlapping_windows_without_moving_global_selection() {
        let mut app = TestAppContext::single();
        // A document several windows long, sized from the window budget rather
        // than from the draft cap. This test walks the active window to the tail
        // one scroll step at a time, re-deriving the window and re-shaping the
        // preview at each step, so its cost is proportional to document size
        // while its subject — overlapping window shifts and a preserved global
        // selection — is not. Sixteen windows is enough to observe the shift,
        // and it keeps the test at the same cost it had at a 64 KiB cap.
        let source = "line\n".repeat(MAX_NATIVE_TEXT_QUERY_BYTES / 5 * 16);
        let original_source = source.clone();
        let (view, cx) = app.add_window_view(move |_, cx| {
            let mut draft = MarkdownDraft::from_markdown(&source).unwrap();
            draft
                .set_selection_utf16_oriented(0..5, true)
                .expect("the reversed selection is inside the first preview window");
            test_shell(draft, cx.focus_handle())
        });
        assert!(cx.simulate_accessibility_activation().is_some());
        cx.run_until_parked();
        cx.update(|window, app| {
            window.draw(app).clear(app);
            window.simulate_next_frame(app);
            window.draw(app).clear(app);
        });
        cx.run_until_parked();
        let _ = cx.accessibility_tree_update();

        let (scroll_handle, scroll_bounds) = cx.update(|_, app| {
            let shell = view.read(app);
            (
                shell.preview_scroll_handle.clone(),
                shell.preview_scroll_handle.bounds(),
            )
        });
        assert!(scroll_handle.max_offset().y > px(0.));
        let scroll_point = point(
            scroll_bounds.origin.x + px(20.),
            scroll_bounds.origin.y + px(20.),
        );
        let scroll = |cx: &mut VisualTestContext, delta_y: Pixels| {
            cx.simulate_event(gpui::ScrollEvent {
                position: scroll_point,
                delta: gpui::ScrollDelta::Pixels(point(px(0.), delta_y)),
                modifiers: gpui::Modifiers::none(),
                touch_phase: gpui::TouchPhase::Moved,
                source: gpui::ScrollSource::Pointer,
            });
            cx.run_until_parked();
            cx.update(|window, app| {
                window.draw(app).clear(app);
                window.simulate_next_frame(app);
                window.draw(app).clear(app);
            });
            cx.run_until_parked();
        };

        let max_offset = scroll_handle.max_offset().y;
        scroll(&mut *cx, -max_offset);
        assert!(
            (scroll_handle.offset().y + max_offset).abs() <= px(1.),
            "the first scroll reaches the active window's lower boundary"
        );
        let (old_end_utf16, old_end_y) = cx.update(|_, app| {
            let shell = view.read(app);
            (
                shell.preview_window.utf16.end,
                shell
                    .preview_layout
                    .position_for_index(shell.preview_window.bytes.len())
                    .expect("the active window end is shaped")
                    .y,
            )
        });

        let continuation_delta = px(-48.);
        let expected_forward_anchor_y = old_end_y + continuation_delta;
        scroll(&mut *cx, continuation_delta);
        let (forward_window, forward_anchor_y, forward_offset, forward_max, forward_selection) = cx
            .update(|_, app| {
                let shell = view.read(app);
                let anchor_byte = shell
                    .preview_window
                    .global_utf16_range_to_local_bytes(&shell.draft, old_end_utf16..old_end_utf16)
                    .expect("the overlapping next window retains the old end anchor")
                    .start;
                (
                    shell.preview_window.clone(),
                    shell
                        .preview_layout
                        .position_for_index(anchor_byte)
                        .expect("the old window end remains shaped")
                        .y,
                    shell.preview_scroll_handle.offset().y,
                    shell.preview_scroll_handle.max_offset().y,
                    shell.draft.selection_utf16(),
                )
            });
        assert_eq!(forward_window.bytes.start, PREVIEW_WINDOW_SCROLL_STEP_BYTES);
        assert_eq!(forward_window.bytes.len(), MAX_NATIVE_TEXT_QUERY_BYTES);
        assert_eq!(forward_selection, 0..5);
        assert!(cx.update(|_, app| view.read(app).draft.selection_reversed()));
        assert!(
            (forward_anchor_y - expected_forward_anchor_y).abs() <= px(1.),
            "the overlap preserves position: actual={forward_anchor_y:?}, expected={expected_forward_anchor_y:?}, offset={forward_offset:?}, max={forward_max:?}"
        );
        assert!(forward_offset <= px(0.) && forward_offset >= -forward_max);
        let (source_unchanged, selection_is_offscreen, accessible_value) = cx.update(|_, app| {
            let shell = view.read(app);
            (
                shell.draft.full_text() == original_source.as_str(),
                shell
                    .preview_window
                    .global_utf16_range_to_local_utf16(shell.draft.selection_utf16())
                    .is_none(),
                accessibility_preview_value(&shell.draft, &shell.preview_window),
            )
        });
        assert!(source_unchanged, "scrolling never edits the Markdown draft");
        assert!(selection_is_offscreen);
        assert!(accessible_value.len() <= MAX_NATIVE_TEXT_QUERY_BYTES);
        let forward_tree = cx
            .accessibility_tree_update()
            .expect("the new bounded preview value is exposed accessibly");
        let forward_input = forward_tree
            .nodes
            .iter()
            .find(|(_, node)| node.role() == Role::TextInput)
            .map(|(_, node)| node)
            .expect("the preview remains an accessible text input");
        assert_eq!(forward_input.value(), Some(accessible_value.as_str()));
        assert!(
            forward_input.text_selection().is_none(),
            "an off-window global selection is not projected to a false local caret"
        );

        let mut reached_tail = false;
        for _ in 0..(original_source.len() / PREVIEW_WINDOW_SCROLL_STEP_BYTES + 2) {
            let (start, end, max_offset, offset, end_utf16, end_y) = cx.update(|_, app| {
                let shell = view.read(app);
                (
                    shell.preview_window.bytes.start,
                    shell.preview_window.bytes.end,
                    shell.preview_scroll_handle.max_offset().y,
                    shell.preview_scroll_handle.offset().y,
                    shell.preview_window.utf16.end,
                    shell
                        .preview_layout
                        .position_for_index(shell.preview_window.bytes.len())
                        .expect("the current window end is shaped")
                        .y,
                )
            });
            if end == original_source.len() {
                reached_tail = true;
                break;
            }
            let delta_y = -max_offset - offset - px(1.);
            let expected_anchor_y = end_y + delta_y;
            scroll(&mut *cx, delta_y);
            let (next_window, anchor_y, selection) = cx.update(|_, app| {
                let shell = view.read(app);
                let anchor_byte = shell
                    .preview_window
                    .global_utf16_range_to_local_bytes(&shell.draft, end_utf16..end_utf16)
                    .expect("overlapping windows retain each crossed end anchor")
                    .start;
                (
                    shell.preview_window.clone(),
                    shell
                        .preview_layout
                        .position_for_index(anchor_byte)
                        .expect("the crossed end anchor remains shaped")
                        .y,
                    shell.draft.selection_utf16(),
                )
            });
            assert!(next_window.bytes.start > start);
            assert!(next_window.bytes.end > end);
            assert!(next_window.bytes.len() <= MAX_NATIVE_TEXT_QUERY_BYTES);
            assert_eq!(selection, 0..5);
            assert!(cx.update(|_, app| view.read(app).draft.selection_reversed()));
            assert!(
                (anchor_y - expected_anchor_y).abs() <= px(1.),
                "each forward overlap preserves the document position"
            );
        }
        assert!(
            reached_tail,
            "scrolling can traverse the full bounded draft"
        );
        let tail_window = cx.update(|_, app| view.read(app).preview_window.clone());
        assert_eq!(tail_window.bytes.end, original_source.len());
        let (tail_start, tail_max, tail_offset) = cx.update(|_, app| {
            let shell = view.read(app);
            (
                shell.preview_window.bytes.start,
                shell.preview_scroll_handle.max_offset().y,
                shell.preview_scroll_handle.offset().y,
            )
        });
        scroll(&mut *cx, -tail_max - tail_offset - px(1.));
        assert_eq!(
            cx.update(|_, app| view.read(app).preview_window.bytes.start),
            tail_start,
            "scrolling beyond the draft tail does not wrap or leave the bounded source"
        );
        assert!(
            cx.update(|_, app| { view.read(app).draft.full_text() == original_source.as_str() })
        );

        let mut returned_to_start = false;
        for _ in 0..(original_source.len() / PREVIEW_WINDOW_SCROLL_STEP_BYTES + 2) {
            let (start, offset) = cx.update(|_, app| {
                let shell = view.read(app);
                (
                    shell.preview_window.bytes.start,
                    shell.preview_scroll_handle.offset().y,
                )
            });
            if start == 0 {
                returned_to_start = true;
                break;
            }
            if offset < px(0.) {
                scroll(&mut *cx, -offset);
            }
            let (start, start_utf16, start_y) = cx.update(|_, app| {
                let shell = view.read(app);
                (
                    shell.preview_window.bytes.start,
                    shell.preview_window.utf16.start,
                    shell
                        .preview_layout
                        .position_for_index(0)
                        .expect("the current window start is shaped")
                        .y,
                )
            });
            let delta_y = px(1.);
            let expected_anchor_y = start_y + delta_y;
            scroll(&mut *cx, delta_y);
            let (previous_window, anchor_y, selection, reversed) = cx.update(|_, app| {
                let shell = view.read(app);
                let anchor_byte = shell
                    .preview_window
                    .global_utf16_range_to_local_bytes(&shell.draft, start_utf16..start_utf16)
                    .expect("overlapping windows retain each crossed start anchor")
                    .start;
                (
                    shell.preview_window.clone(),
                    shell
                        .preview_layout
                        .position_for_index(anchor_byte)
                        .expect("the crossed start anchor remains shaped")
                        .y,
                    shell.draft.selection_utf16(),
                    shell.draft.selection_reversed(),
                )
            });
            assert!(previous_window.bytes.start < start);
            assert!(previous_window.bytes.len() <= MAX_NATIVE_TEXT_QUERY_BYTES);
            assert_eq!(selection, 0..5);
            assert!(reversed, "backward traversal preserves selection direction");
            assert!(
                (anchor_y - expected_anchor_y).abs() <= px(1.),
                "each backward overlap preserves the document position"
            );
        }
        assert!(
            returned_to_start,
            "reverse scrolling returns to the draft start"
        );
        assert!(
            cx.update(|_, app| { view.read(app).draft.full_text() == original_source.as_str() })
        );
        let backward_tree = cx
            .accessibility_tree_update()
            .expect("the selection returns to the accessible preview when it becomes visible");
        let backward_input = backward_tree
            .nodes
            .iter()
            .find(|(_, node)| node.role() == Role::TextInput)
            .map(|(_, node)| node)
            .expect("the preview remains an accessible text input");
        let selection = backward_input
            .text_selection()
            .expect("the global selection is mapped back into the active window");
        assert_eq!(selection.anchor.character_index, 5);
        assert_eq!(selection.focus.character_index, 0);
        let start_offset = scroll_handle.offset().y;
        if start_offset < px(0.) {
            scroll(&mut *cx, -start_offset);
        }
        scroll(&mut *cx, px(1.));
        assert_eq!(
            cx.update(|_, app| view.read(app).preview_window.bytes.start),
            0,
            "scrolling above the draft start does not wrap to the tail"
        );
    }

    #[test]
    fn accessibility_tree_updates_value_focus_and_reversed_text_selection() {
        let mut app = TestAppContext::single();
        let (view, cx) = app.add_window_view(|_, cx| OfflineShell {
            draft: MarkdownDraft::from_markdown("A🙂é").unwrap(),
            focus_handle: cx.focus_handle(),
            preview_layout: TextLayout::default(),
            preview_scroll_handle: ScrollHandle::new(),
            preview_window: PreviewWindow::default(),
            preview_scroll_state: PreviewScrollState::default(),
            last_preview_reveal: None,
            selection_drag_anchor_utf16: None,
            document_status: "In-memory draft · .md import/export · 10 MiB editor limit.".into(),
            file_operation_in_progress: false,
            protected: None,
            pending_protected: None,
            passphrase_input: MarkdownDraft::new(),
            first_passphrase: String::new(),
            search_input: MarkdownDraft::new(),
            search_open: false,
            search_focus_handle: cx.focus_handle(),
            search_match_count: None,
        });
        assert!(cx.simulate_accessibility_activation().is_some());

        let update = cx
            .accessibility_tree_update()
            .expect("active accessibility adapter must receive an initial tree");
        let (input_id, input_node) = update
            .nodes
            .iter()
            .find(|(_, node)| {
                node.role() == Role::TextInput && node.label() == Some("Markdown source editor")
            })
            .expect("tree must contain the labeled Markdown input");
        assert_eq!(input_node.value(), Some("A🙂é"));
        let (run_id, text_run) = update
            .nodes
            .iter()
            .find(|(_, node)| node.role() == Role::TextRun)
            .expect("input tree must contain its bounded text run");
        assert_eq!(text_run.value(), Some("A🙂é"));

        let focus_handle = cx.update(|_, app| view.read(app).focus_handle.clone());
        cx.update(|window, app| window.focus(&focus_handle, app));
        cx.run_until_parked();
        let focused_update = cx
            .accessibility_tree_update()
            .expect("focused frame must emit an accessibility update");
        assert_eq!(focused_update.focus, *input_id);

        cx.update(|_, app| {
            view.update(app, |shell, cx| {
                shell
                    .draft
                    .set_selection_utf16_oriented(1..3, true)
                    .unwrap();
                cx.notify();
            });
        });
        cx.run_until_parked();
        let selection_update = cx
            .accessibility_tree_update()
            .expect("selection change must update the accessibility tree");
        let input_node = selection_update
            .nodes
            .iter()
            .find(|(_, node)| node.role() == Role::TextInput)
            .map(|(_, node)| node)
            .expect("selection update must contain the text input");
        let selection = input_node
            .text_selection()
            .expect("text input must expose its text selection");
        assert_eq!(selection.anchor.node, *run_id);
        assert_eq!(selection.anchor.character_index, 2);
        assert_eq!(selection.focus.node, *run_id);
        assert_eq!(selection.focus.character_index, 1);

        cx.update(|_, app| {
            view.update(app, |shell, cx| {
                shell.draft.replace_range(0..1, "B").unwrap();
                cx.notify();
            });
        });
        cx.run_until_parked();
        let value_update = cx
            .accessibility_tree_update()
            .expect("content edit must update the accessibility tree");
        let input_node = value_update
            .nodes
            .iter()
            .find(|(_, node)| node.role() == Role::TextInput)
            .map(|(_, node)| node)
            .expect("content update must contain the text input");
        assert_eq!(input_node.value(), Some("B🙂é"));
        let text_run = value_update
            .nodes
            .iter()
            .find(|(_, node)| node.role() == Role::TextRun)
            .map(|(_, node)| node)
            .expect("content update must retain the text run");
        assert_eq!(text_run.value(), Some("B🙂é"));

        let oversized_replacement = "x".repeat(MAX_NATIVE_TEXT_QUERY_BYTES + 1);
        let (rejected, source_after_rejection) = cx.update(|_, app| {
            view.update(app, |shell, cx| {
                let rejected = replace_native_text(
                    &mut shell.draft,
                    &shell.preview_window,
                    Some(0..0),
                    &oversized_replacement,
                )
                .is_err();
                let source = shell.draft.full_text();
                cx.notify();
                (rejected, source)
            })
        });
        assert!(rejected, "oversized native edit must be rejected");
        assert_eq!(source_after_rejection, "B🙂é");
        cx.run_until_parked();
        let rejected_update = cx
            .accessibility_tree_update()
            .expect("rejected edit render must retain an accessibility tree");
        let input_value = rejected_update
            .nodes
            .iter()
            .find(|(_, node)| node.role() == Role::TextInput)
            .and_then(|(_, node)| node.value());
        let run_value = rejected_update
            .nodes
            .iter()
            .find(|(_, node)| node.role() == Role::TextRun)
            .and_then(|(_, node)| node.value());
        assert_eq!(input_value, Some("B🙂é"));
        assert_eq!(run_value, Some("B🙂é"));
    }

    #[test]
    fn dispatched_navigation_keys_update_selection_and_accessibility_tree() {
        let mut app = TestAppContext::single();
        let text = "A🙂e\u{301}Z";
        let (view, cx) = app.add_window_view(|_, cx| OfflineShell {
            draft: MarkdownDraft::from_markdown(text).unwrap(),
            focus_handle: cx.focus_handle(),
            preview_layout: TextLayout::default(),
            preview_scroll_handle: ScrollHandle::new(),
            preview_window: PreviewWindow::default(),
            preview_scroll_state: PreviewScrollState::default(),
            last_preview_reveal: None,
            selection_drag_anchor_utf16: None,
            document_status: "In-memory draft · .md import/export · 10 MiB editor limit.".into(),
            file_operation_in_progress: false,
            protected: None,
            pending_protected: None,
            passphrase_input: MarkdownDraft::new(),
            first_passphrase: String::new(),
            search_input: MarkdownDraft::new(),
            search_open: false,
            search_focus_handle: cx.focus_handle(),
            search_match_count: None,
        });
        let focus_handle = cx.update(|_, app| view.read(app).focus_handle.clone());
        cx.update(|window, app| window.focus(&focus_handle, app));
        assert!(cx.simulate_accessibility_activation().is_some());
        cx.update(|_, app| {
            view.update(app, |shell, cx| {
                shell.draft.set_selection_utf16(6..6).unwrap();
                cx.notify();
            });
        });
        cx.run_until_parked();

        cx.simulate_keystrokes("left");
        cx.run_until_parked();
        let selection = cx.update(|_, app| view.read(app).draft.selection_utf16());
        assert_eq!(selection, 5..5, "Left moves by the final grapheme");

        cx.simulate_keystrokes("shift-left");
        cx.run_until_parked();
        let (selection, reversed) = cx.update(|_, app| {
            let shell = view.read(app);
            (
                shell.draft.selection_utf16(),
                shell.draft.selection_reversed(),
            )
        });
        assert_eq!(
            selection,
            3..5,
            "Shift-Left selects the e plus combining mark"
        );
        assert!(reversed, "selection direction follows the active head");
        let update = cx
            .accessibility_tree_update()
            .expect("keyboard selection must update the active accessibility tree");
        let selection = update
            .nodes
            .iter()
            .find(|(_, node)| node.role() == Role::TextInput)
            .and_then(|(_, node)| node.text_selection())
            .expect("focused TextInput must expose the keyboard selection");
        assert_eq!(selection.anchor.character_index, 4);
        assert_eq!(selection.focus.character_index, 2);

        cx.simulate_keystrokes("home");
        cx.run_until_parked();
        let selection = cx.update(|_, app| view.read(app).draft.selection_utf16());
        assert_eq!(selection, 0..0, "Home collapses to the start of the line");
        cx.simulate_keystrokes("shift-end");
        cx.run_until_parked();
        let (selection, reversed) = cx.update(|_, app| {
            let shell = view.read(app);
            (
                shell.draft.selection_utf16(),
                shell.draft.selection_reversed(),
            )
        });
        assert_eq!(selection, 0..6, "Shift-End extends to the line end");
        assert!(!reversed);
        let update = cx
            .accessibility_tree_update()
            .expect("line selection must update the accessibility tree");
        let selection = update
            .nodes
            .iter()
            .find(|(_, node)| node.role() == Role::TextInput)
            .and_then(|(_, node)| node.text_selection())
            .expect("TextInput must expose the extended line selection");
        assert_eq!(selection.anchor.character_index, 0);
        assert_eq!(selection.focus.character_index, 5);
    }

    #[test]
    fn mouse_drag_selects_text_and_updates_accessibility_orientation() {
        let mut app = TestAppContext::single();
        let text = "A🙂e\u{301}Z";
        let (view, cx) = app.add_window_view(|_, cx| OfflineShell {
            draft: MarkdownDraft::from_markdown(text).unwrap(),
            focus_handle: cx.focus_handle(),
            preview_layout: TextLayout::default(),
            preview_scroll_handle: ScrollHandle::new(),
            preview_window: PreviewWindow::default(),
            preview_scroll_state: PreviewScrollState::default(),
            last_preview_reveal: None,
            selection_drag_anchor_utf16: None,
            document_status: "In-memory draft · .md import/export · 10 MiB editor limit.".into(),
            file_operation_in_progress: false,
            protected: None,
            pending_protected: None,
            passphrase_input: MarkdownDraft::new(),
            first_passphrase: String::new(),
            search_input: MarkdownDraft::new(),
            search_open: false,
            search_focus_handle: cx.focus_handle(),
            search_match_count: None,
        });
        assert!(cx.simulate_accessibility_activation().is_some());

        let (after_a, after_e_combining) = cx.update(|_, app| {
            let layout = &view.read(app).preview_layout;
            (
                layout.position_for_index("A".len()).unwrap(),
                layout.position_for_index("A🙂e\u{301}".len()).unwrap(),
            )
        });
        cx.simulate_mouse_down(after_a, MouseButton::Left, gpui::Modifiers::none());
        cx.simulate_mouse_move(
            after_e_combining,
            Some(MouseButton::Left),
            gpui::Modifiers::none(),
        );
        let (selection, reversed) = cx.update(|_, app| {
            let draft = &view.read(app).draft;
            (draft.selection_utf16(), draft.selection_reversed())
        });
        assert_eq!(selection, 1..5);
        assert!(!reversed);
        let forward_update = cx
            .accessibility_tree_update()
            .expect("drag selection must update the accessibility tree");
        let forward_selection = forward_update
            .nodes
            .iter()
            .find(|(_, node)| node.role() == Role::TextInput)
            .and_then(|(_, node)| node.text_selection())
            .expect("TextInput must expose the forward mouse selection");
        assert_eq!(forward_selection.anchor.character_index, 1);
        assert_eq!(forward_selection.focus.character_index, 4);

        cx.simulate_mouse_up(
            after_e_combining,
            MouseButton::Left,
            gpui::Modifiers::none(),
        );
        cx.simulate_mouse_down(
            after_e_combining,
            MouseButton::Left,
            gpui::Modifiers::none(),
        );
        cx.simulate_mouse_move(after_a, Some(MouseButton::Left), gpui::Modifiers::none());
        let (selection, reversed) = cx.update(|_, app| {
            let draft = &view.read(app).draft;
            (draft.selection_utf16(), draft.selection_reversed())
        });
        assert_eq!(selection, 1..5);
        assert!(reversed);
        let reverse_update = cx
            .accessibility_tree_update()
            .expect("reverse drag must update accessibility selection orientation");
        let reverse_selection = reverse_update
            .nodes
            .iter()
            .find(|(_, node)| node.role() == Role::TextInput)
            .and_then(|(_, node)| node.text_selection())
            .expect("TextInput must expose the reversed mouse selection");
        assert_eq!(reverse_selection.anchor.character_index, 4);
        assert_eq!(reverse_selection.focus.character_index, 1);

        cx.simulate_mouse_up(after_a, MouseButton::Left, gpui::Modifiers::none());
        cx.simulate_mouse_move(
            after_e_combining,
            Some(MouseButton::Left),
            gpui::Modifiers::none(),
        );
        assert_eq!(
            cx.update(|_, app| view.read(app).draft.selection_utf16()),
            1..5,
            "a mouse-up ends the drag anchor"
        );
    }

    #[test]
    fn enter_inserts_newlines_and_replaces_the_current_selection() {
        let mut app = TestAppContext::single();
        let (view, cx) = app.add_window_view(|_, cx| OfflineShell {
            draft: MarkdownDraft::from_markdown("A🙂Z").unwrap(),
            focus_handle: cx.focus_handle(),
            preview_layout: TextLayout::default(),
            preview_scroll_handle: ScrollHandle::new(),
            preview_window: PreviewWindow::default(),
            preview_scroll_state: PreviewScrollState::default(),
            last_preview_reveal: None,
            selection_drag_anchor_utf16: None,
            document_status: "In-memory draft · .md import/export · 10 MiB editor limit.".into(),
            file_operation_in_progress: false,
            protected: None,
            pending_protected: None,
            passphrase_input: MarkdownDraft::new(),
            first_passphrase: String::new(),
            search_input: MarkdownDraft::new(),
            search_open: false,
            search_focus_handle: cx.focus_handle(),
            search_match_count: None,
        });
        let focus_handle = cx.update(|_, app| view.read(app).focus_handle.clone());
        cx.update(|window, app| window.focus(&focus_handle, app));
        assert!(cx.simulate_accessibility_activation().is_some());

        cx.update(|_, app| {
            view.update(app, |shell, cx| {
                shell.draft.set_selection_utf16(3..3).unwrap();
                cx.notify();
            });
        });
        cx.run_until_parked();
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();

        let (source, selection, marked) = cx.update(|_, app| {
            let draft = &view.read(app).draft;
            (
                draft.full_text(),
                draft.selection_utf16(),
                draft.marked_range_utf16(),
            )
        });
        assert_eq!(source, "A🙂\nZ");
        assert_eq!(selection, 4..4, "the caret follows the inserted LF");
        assert_eq!(marked, None, "a plain Enter is not IME preedit");
        let update = cx
            .accessibility_tree_update()
            .expect("Enter must update the editor accessibility value");
        let input_value = update
            .nodes
            .iter()
            .find(|(_, node)| node.role() == Role::TextInput)
            .and_then(|(_, node)| node.value());
        assert_eq!(input_value, Some("A🙂\nZ"));

        cx.simulate_keystrokes("ctrl-z");
        cx.run_until_parked();
        let (source, selection) = cx.update(|_, app| {
            let draft = &view.read(app).draft;
            (draft.full_text(), draft.selection_utf16())
        });
        assert_eq!(source, "A🙂Z");
        assert_eq!(selection, 3..3, "undo restores the pre-Enter caret");
        cx.simulate_keystrokes("ctrl-shift-z");
        cx.run_until_parked();
        assert_eq!(
            cx.update(|_, app| view.read(app).draft.full_text()),
            "A🙂\nZ",
            "redo restores the plain Enter edit"
        );

        cx.update(|_, app| {
            view.update(app, |shell, cx| {
                shell.draft = MarkdownDraft::from_markdown("A🙂Z").unwrap();
                shell
                    .draft
                    .set_selection_utf16_oriented(1..3, true)
                    .unwrap();
                cx.notify();
            });
        });
        cx.run_until_parked();
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();

        let (source, selection, reversed) = cx.update(|_, app| {
            let draft = &view.read(app).draft;
            (
                draft.full_text(),
                draft.selection_utf16(),
                draft.selection_reversed(),
            )
        });
        assert_eq!(source, "A\nZ", "Enter replaces the selected emoji");
        assert_eq!(selection, 2..2);
        assert!(!reversed);

        cx.update(|_, app| {
            view.update(app, |shell, cx| {
                shell.draft = MarkdownDraft::from_markdown("AZ").unwrap();
                shell.draft.set_selection_utf16(1..2).unwrap();
                cx.notify();
            });
        });
        cx.run_until_parked();
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        let (source, selection) = cx.update(|_, app| {
            let draft = &view.read(app).draft;
            (draft.full_text(), draft.selection_utf16())
        });
        assert_eq!(source, "A\n", "Enter updates a same-byte-length selection");
        assert_eq!(selection, 2..2);
        let update = cx
            .accessibility_tree_update()
            .expect("same-length text replacement must update accessibility");
        let input_value = update
            .nodes
            .iter()
            .find(|(_, node)| node.role() == Role::TextInput)
            .and_then(|(_, node)| node.value());
        assert_eq!(input_value, Some("A\n"));
    }

    #[test]
    fn dispatched_undo_redo_keys_restore_selection_and_accessibility() {
        let mut app = TestAppContext::single();
        let (view, cx) = app.add_window_view(|_, cx| OfflineShell {
            draft: MarkdownDraft::from_markdown("A🙂Z").unwrap(),
            focus_handle: cx.focus_handle(),
            preview_layout: TextLayout::default(),
            preview_scroll_handle: ScrollHandle::new(),
            preview_window: PreviewWindow::default(),
            preview_scroll_state: PreviewScrollState::default(),
            last_preview_reveal: None,
            selection_drag_anchor_utf16: None,
            document_status: "In-memory draft · .md import/export · 10 MiB editor limit.".into(),
            file_operation_in_progress: false,
            protected: None,
            pending_protected: None,
            passphrase_input: MarkdownDraft::new(),
            first_passphrase: String::new(),
            search_input: MarkdownDraft::new(),
            search_open: false,
            search_focus_handle: cx.focus_handle(),
            search_match_count: None,
        });
        let focus_handle = cx.update(|_, app| view.read(app).focus_handle.clone());
        cx.update(|window, app| window.focus(&focus_handle, app));
        assert!(cx.simulate_accessibility_activation().is_some());
        cx.update(|_, app| {
            view.update(app, |shell, cx| {
                shell
                    .draft
                    .set_selection_utf16_oriented(1..3, true)
                    .unwrap();
                cx.notify();
            });
        });
        cx.run_until_parked();

        cx.simulate_input("q");
        cx.run_until_parked();
        assert_eq!(cx.update(|_, app| view.read(app).draft.full_text()), "AqZ");

        cx.simulate_keystrokes("ctrl-z");
        cx.run_until_parked();
        let (source, selection, reversed) = cx.update(|_, app| {
            let draft = &view.read(app).draft;
            (
                draft.full_text(),
                draft.selection_utf16(),
                draft.selection_reversed(),
            )
        });
        assert_eq!(source, "A🙂Z");
        assert_eq!(selection, 1..3);
        assert!(reversed);
        let update = cx
            .accessibility_tree_update()
            .expect("undo must update accessibility value and selection");
        let text_input = update
            .nodes
            .iter()
            .find(|(_, node)| node.role() == Role::TextInput)
            .map(|(_, node)| node)
            .expect("focused editor should remain a TextInput");
        assert_eq!(text_input.value(), Some("A🙂Z"));
        let selection = text_input
            .text_selection()
            .expect("undo must restore the reversed accessible selection");
        assert_eq!(selection.anchor.character_index, 2);
        assert_eq!(selection.focus.character_index, 1);

        cx.simulate_keystrokes("ctrl-shift-z");
        cx.run_until_parked();
        assert_eq!(
            cx.update(|_, app| view.read(app).draft.full_text()),
            "AqZ",
            "Ctrl-Shift-Z redoes the edit"
        );

        cx.simulate_keystrokes("ctrl-z");
        cx.run_until_parked();
        cx.simulate_input("r");
        cx.run_until_parked();
        assert_eq!(cx.update(|_, app| view.read(app).draft.full_text()), "ArZ");
        cx.simulate_keystrokes("ctrl-shift-z");
        cx.run_until_parked();
        assert_eq!(
            cx.update(|_, app| view.read(app).draft.full_text()),
            "ArZ",
            "a fresh edit invalidates the redo branch"
        );

        cx.simulate_keystrokes("ctrl-z");
        cx.run_until_parked();
        cx.simulate_keystrokes("ctrl-y");
        cx.run_until_parked();
        assert_eq!(
            cx.update(|_, app| view.read(app).draft.full_text()),
            "ArZ",
            "Ctrl-Y is also accepted as redo"
        );
    }

    #[test]
    fn dispatched_markdown_format_shortcuts_update_selection_and_history() {
        let mut app = TestAppContext::single();
        let (view, cx) = app.add_window_view(|_, cx| OfflineShell {
            draft: MarkdownDraft::from_markdown("A🙂Z").unwrap(),
            focus_handle: cx.focus_handle(),
            preview_layout: TextLayout::default(),
            preview_scroll_handle: ScrollHandle::new(),
            preview_window: PreviewWindow::default(),
            preview_scroll_state: PreviewScrollState::default(),
            last_preview_reveal: None,
            selection_drag_anchor_utf16: None,
            document_status: "In-memory draft · .md import/export · 10 MiB editor limit.".into(),
            file_operation_in_progress: false,
            protected: None,
            pending_protected: None,
            passphrase_input: MarkdownDraft::new(),
            first_passphrase: String::new(),
            search_input: MarkdownDraft::new(),
            search_open: false,
            search_focus_handle: cx.focus_handle(),
            search_match_count: None,
        });
        let focus_handle = cx.update(|_, app| view.read(app).focus_handle.clone());
        cx.update(|window, app| window.focus(&focus_handle, app));
        assert!(cx.simulate_accessibility_activation().is_some());
        cx.update(|_, app| {
            view.update(app, |shell, cx| {
                shell
                    .draft
                    .set_selection_utf16_oriented(1..3, true)
                    .unwrap();
                cx.notify();
            });
        });
        cx.run_until_parked();

        cx.simulate_keystrokes("ctrl-b");
        cx.run_until_parked();
        let (source, selection, reversed) = cx.update(|_, app| {
            let draft = &view.read(app).draft;
            (
                draft.full_text(),
                draft.selection_utf16(),
                draft.selection_reversed(),
            )
        });
        assert_eq!(source, "A**🙂**Z");
        assert_eq!(selection, 3..5);
        assert!(reversed);
        let update = cx
            .accessibility_tree_update()
            .expect("bold shortcut must update the accessible source");
        let text_input = update
            .nodes
            .iter()
            .find(|(_, node)| node.role() == Role::TextInput)
            .map(|(_, node)| node)
            .expect("formatted source remains a TextInput");
        assert_eq!(text_input.value(), Some("A**🙂**Z"));
        let accessible_selection = text_input
            .text_selection()
            .expect("formatting keeps the reversed selection accessible");
        assert_eq!(accessible_selection.anchor.character_index, 4);
        assert_eq!(accessible_selection.focus.character_index, 3);

        cx.simulate_keystrokes("ctrl-z");
        cx.run_until_parked();
        let (source, selection, reversed) = cx.update(|_, app| {
            let draft = &view.read(app).draft;
            (
                draft.full_text(),
                draft.selection_utf16(),
                draft.selection_reversed(),
            )
        });
        assert_eq!(source, "A🙂Z");
        assert_eq!(selection, 1..3);
        assert!(reversed);

        cx.simulate_keystrokes("ctrl-shift-z");
        cx.run_until_parked();
        cx.update(|_, app| {
            view.update(app, |shell, cx| {
                shell.draft.set_selection_utf16(0..1).unwrap();
                cx.notify();
            });
        });
        cx.run_until_parked();
        cx.simulate_keystrokes("ctrl-i");
        cx.run_until_parked();
        let (source, selection) = cx.update(|_, app| {
            let draft = &view.read(app).draft;
            (draft.full_text(), draft.selection_utf16())
        });
        assert_eq!(source, "_A_**🙂**Z");
        assert_eq!(selection, 1..2);

        // Pressing the same shortcut again removes the markers instead of
        // stacking a second pair, and the toolbar reports the state.
        let bold_pressed = |cx: &VisualTestContext| {
            let update = cx.accessibility_tree_update()?;
            let (_, node) = update.nodes.iter().find(|(_, node)| {
                node.role() == Role::Button && node.label() == Some("Bold Markdown source")
            })?;
            node.toggled()
        };
        cx.simulate_keystrokes("ctrl-i");
        cx.run_until_parked();
        let (source, selection) = cx.update(|_, app| {
            let draft = &view.read(app).draft;
            (draft.full_text(), draft.selection_utf16())
        });
        assert_eq!(source, "A**🙂**Z");
        // Wrapping moved the selection from `A` to the `A` inside `_A_`; removing
        // the pair puts it back on `A` at 0..1. The round trip is symmetric, and
        // asserting the wrapped offset here would have been asserting a bug.
        assert_eq!(selection, 0..1);

        // In `A**🙂**Z` the emoji is UTF-16 3..5; 1..3 would select the markers
        // themselves, which is a different (and also supported) shape.
        cx.update(|_, app| {
            view.update(app, |shell, cx| {
                shell.draft.set_selection_utf16(3..5).unwrap();
                cx.notify();
            });
        });
        cx.run_until_parked();
        assert_eq!(
            bold_pressed(&cx),
            Some(gpui::accesskit::Toggled::True),
            "selecting text inside ** ** must report Bold as pressed"
        );
        cx.simulate_keystrokes("ctrl-b");
        cx.run_until_parked();
        let (source, selection) = cx.update(|_, app| {
            let draft = &view.read(app).draft;
            (draft.full_text(), draft.selection_utf16())
        });
        assert_eq!(source, "A🙂Z");
        assert_eq!(selection, 1..3);
        assert_eq!(
            bold_pressed(&cx),
            Some(gpui::accesskit::Toggled::False),
            "removing the markers must clear the pressed state"
        );
    }

    #[test]
    fn find_shortcuts_select_next_and_previous_source_match_accessibly() {
        let mut app = TestAppContext::single();
        let (view, cx) = app.add_window_view(|_, cx| OfflineShell {
            draft: MarkdownDraft::from_markdown("one cat two cat").unwrap(),
            focus_handle: cx.focus_handle(),
            preview_layout: TextLayout::default(),
            preview_scroll_handle: ScrollHandle::new(),
            preview_window: PreviewWindow::default(),
            preview_scroll_state: PreviewScrollState::default(),
            last_preview_reveal: None,
            selection_drag_anchor_utf16: None,
            document_status: "In-memory draft · .md import/export · 10 MiB editor limit.".into(),
            file_operation_in_progress: false,
            protected: None,
            pending_protected: None,
            passphrase_input: MarkdownDraft::new(),
            first_passphrase: String::new(),
            search_input: MarkdownDraft::new(),
            search_open: false,
            search_focus_handle: cx.focus_handle(),
            search_match_count: None,
        });
        let focus_handle = cx.update(|_, app| view.read(app).focus_handle.clone());
        cx.update(|window, app| window.focus(&focus_handle, app));
        assert!(cx.simulate_accessibility_activation().is_some());
        cx.update(|_, app| {
            view.update(app, |shell, cx| {
                shell
                    .draft
                    .set_selection_utf16_oriented(4..7, true)
                    .unwrap();
                cx.notify();
            });
        });
        cx.run_until_parked();

        // Ctrl+F now opens the query field, seeded from the selection, instead of
        // jumping straight to the next match. The keyboard then belongs to the
        // field, so the match is stepped to with Enter -- which is the flow a user
        // actually gets, and what this test should pin.
        cx.simulate_keystrokes("ctrl-f");
        cx.run_until_parked();
        let (open, seeded) = cx.update(|_, app| {
            let shell = view.read(app);
            (shell.search_open, shell.search_query())
        });
        assert!(open, "Ctrl+F opens the query field");
        assert_eq!(seeded, "cat", "the selection seeds the query");
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        let (selection, reversed) = cx.update(|_, app| {
            let draft = &view.read(app).draft;
            (draft.selection_utf16(), draft.selection_reversed())
        });
        assert_eq!(selection, 12..15);
        assert!(!reversed);
        let forward_update = cx
            .accessibility_tree_update()
            .expect("Find next must update the accessible selection");
        // Two TextInputs now exist while the field is open, so match on the
        // editor's label rather than taking the first one -- which would be the
        // Find field, whose selection is the query's own caret.
        let forward_selection = forward_update
            .nodes
            .iter()
            .find(|(_, node)| {
                node.role() == Role::TextInput && node.label() == Some("Markdown source editor")
            })
            .and_then(|(_, node)| node.text_selection())
            .expect("focused editor must expose the found range");
        assert_eq!(forward_selection.anchor.character_index, 12);
        assert_eq!(forward_selection.focus.character_index, 15);

        // Shift+Enter in the field walks backwards through the same query.
        cx.simulate_keystrokes("shift-enter");
        cx.run_until_parked();
        let (selection, reversed) = cx.update(|_, app| {
            let draft = &view.read(app).draft;
            (draft.selection_utf16(), draft.selection_reversed())
        });
        assert_eq!(selection, 4..7);
        assert!(!reversed);
        let backward_update = cx
            .accessibility_tree_update()
            .expect("Find previous must update the accessible selection");
        let backward_selection = backward_update
            .nodes
            .iter()
            .find(|(_, node)| {
                node.role() == Role::TextInput && node.label() == Some("Markdown source editor")
            })
            .and_then(|(_, node)| node.text_selection())
            .expect("TextInput must expose the previous found range");
        assert_eq!(backward_selection.anchor.character_index, 4);
        assert_eq!(backward_selection.focus.character_index, 7);
    }

    #[test]
    fn opening_the_find_field_takes_the_keyboard_and_typing_does_not_edit_the_document() {
        let mut app = TestAppContext::single();
        let (view, cx) = app.add_window_view(|_, cx| OfflineShell {
            draft: MarkdownDraft::from_markdown("one cat two cat").unwrap(),
            focus_handle: cx.focus_handle(),
            preview_layout: TextLayout::default(),
            preview_scroll_handle: ScrollHandle::new(),
            preview_window: PreviewWindow::default(),
            preview_scroll_state: PreviewScrollState::default(),
            last_preview_reveal: None,
            selection_drag_anchor_utf16: None,
            document_status: "In-memory draft".into(),
            file_operation_in_progress: false,
            protected: None,
            pending_protected: None,
            passphrase_input: MarkdownDraft::new(),
            first_passphrase: String::new(),
            search_input: MarkdownDraft::new(),
            search_open: false,
            search_focus_handle: cx.focus_handle(),
            search_match_count: None,
        });
        let focus_handle = cx.update(|_, app| view.read(app).focus_handle.clone());
        cx.update(|window, app| window.focus(&focus_handle, app));
        assert!(cx.simulate_accessibility_activation().is_some());
        cx.update(|_, app| {
            view.update(app, |shell, cx| {
                shell.draft.set_selection_utf16(4..7).unwrap();
                cx.notify();
            });
        });
        cx.run_until_parked();

        cx.simulate_keystrokes("ctrl-f");
        cx.run_until_parked();
        let (open, seeded) = cx.update(|_, app| {
            let shell = view.read(app);
            (shell.search_open, shell.search_query())
        });
        assert!(open, "Ctrl+F opens the field");
        assert_eq!(seeded, "cat", "a selection seeds the query");

        // Type into the field. The document must not change.
        cx.simulate_keystrokes("t w o");
        cx.run_until_parked();
        let (query, document) = cx.update(|_, app| {
            let shell = view.read(app);
            (shell.search_query(), shell.draft.full_text())
        });
        assert_eq!(
            query, "cattwo",
            "typed text lands in the query, not the draft"
        );
        assert_eq!(document, "one cat two cat", "the document is untouched");

        let update = cx
            .accessibility_tree_update()
            .expect("the Find field must be in the accessibility tree");
        let field = update
            .nodes
            .iter()
            .find(|(_, node)| {
                node.role() == Role::TextInput && node.label() == Some("Find in document")
            })
            .map(|(_, node)| node)
            .expect("Find field exposes a labelled TextInput");
        assert_eq!(field.value(), Some("cattwo"));

        // Enter finds the next match for the query and keeps the field open.
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        let (open, selection) = cx.update(|_, app| {
            let shell = view.read(app);
            (shell.search_open, shell.draft.selection_utf16())
        });
        assert!(open, "Enter must not close the field");
        assert_eq!(selection, 4..7);

        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        let open = cx.update(|_, app| view.read(app).search_open);
        assert!(!open, "Escape closes the field");
    }

    #[test]
    fn the_find_field_reports_a_capped_count_as_a_lower_bound() {
        let mut app = TestAppContext::single();
        let (view, cx) = app.add_window_view(|_, cx| OfflineShell {
            draft: MarkdownDraft::from_markdown(&"e".repeat(SEARCH_MATCH_DISPLAY_LIMIT + 5))
                .unwrap(),
            focus_handle: cx.focus_handle(),
            preview_layout: TextLayout::default(),
            preview_scroll_handle: ScrollHandle::new(),
            preview_window: PreviewWindow::default(),
            preview_scroll_state: PreviewScrollState::default(),
            last_preview_reveal: None,
            selection_drag_anchor_utf16: None,
            document_status: "In-memory draft".into(),
            file_operation_in_progress: false,
            protected: None,
            pending_protected: None,
            passphrase_input: MarkdownDraft::new(),
            first_passphrase: String::new(),
            search_input: MarkdownDraft::new(),
            search_open: false,
            search_focus_handle: cx.focus_handle(),
            search_match_count: None,
        });
        let focus_handle = cx.update(|_, app| view.read(app).focus_handle.clone());
        cx.update(|window, app| window.focus(&focus_handle, app));
        assert!(cx.simulate_accessibility_activation().is_some());
        cx.run_until_parked();
        cx.simulate_keystrokes("ctrl-f");
        cx.run_until_parked();
        cx.simulate_keystrokes("e");
        cx.run_until_parked();
        let status = cx.update(|_, app| view.read(app).search_match_status());
        assert_eq!(
            status,
            format!("At least {SEARCH_MATCH_DISPLAY_LIMIT} matches")
        );
    }

    #[test]
    fn dispatched_deletion_keys_edit_graphemes_and_update_accessibility() {
        let mut app = TestAppContext::single();
        let text = "A🙂e\u{301}Z";
        let (view, cx) = app.add_window_view(|_, cx| OfflineShell {
            draft: MarkdownDraft::from_markdown(text).unwrap(),
            focus_handle: cx.focus_handle(),
            preview_layout: TextLayout::default(),
            preview_scroll_handle: ScrollHandle::new(),
            preview_window: PreviewWindow::default(),
            preview_scroll_state: PreviewScrollState::default(),
            last_preview_reveal: None,
            selection_drag_anchor_utf16: None,
            document_status: "In-memory draft · .md import/export · 10 MiB editor limit.".into(),
            file_operation_in_progress: false,
            protected: None,
            pending_protected: None,
            passphrase_input: MarkdownDraft::new(),
            first_passphrase: String::new(),
            search_input: MarkdownDraft::new(),
            search_open: false,
            search_focus_handle: cx.focus_handle(),
            search_match_count: None,
        });
        let focus_handle = cx.update(|_, app| view.read(app).focus_handle.clone());
        cx.update(|window, app| window.focus(&focus_handle, app));
        assert!(cx.simulate_accessibility_activation().is_some());
        cx.update(|_, app| {
            view.update(app, |shell, cx| {
                shell.draft.set_selection_utf16(5..5).unwrap();
                cx.notify();
            });
        });
        cx.run_until_parked();

        cx.simulate_keystrokes("backspace");
        cx.run_until_parked();
        let (source, selection) = cx.update(|_, app| {
            let draft = &view.read(app).draft;
            (draft.full_text(), draft.selection_utf16())
        });
        assert_eq!(source, "A🙂Z");
        assert_eq!(selection, 3..3);
        let update = cx
            .accessibility_tree_update()
            .expect("Backspace must emit an updated accessibility tree");
        let input_value = update
            .nodes
            .iter()
            .find(|(_, node)| node.role() == Role::TextInput)
            .and_then(|(_, node)| node.value());
        assert_eq!(input_value, Some("A🙂Z"));

        cx.simulate_keystrokes("delete");
        cx.run_until_parked();
        let source = cx.update(|_, app| view.read(app).draft.full_text());
        assert_eq!(source, "A🙂");

        cx.update(|_, app| {
            view.update(app, |shell, cx| {
                shell
                    .draft
                    .set_selection_utf16_oriented(1..3, true)
                    .unwrap();
                cx.notify();
            });
        });
        cx.run_until_parked();
        cx.simulate_keystrokes("delete");
        cx.run_until_parked();
        let (source, selection, reversed) = cx.update(|_, app| {
            let draft = &view.read(app).draft;
            (
                draft.full_text(),
                draft.selection_utf16(),
                draft.selection_reversed(),
            )
        });
        assert_eq!(source, "A");
        assert_eq!(selection, 1..1);
        assert!(!reversed);
    }

    #[test]
    fn markdown_formatting_edits_long_drafts_and_undo_redo_across_the_old_preview_edge() {
        let visible = "x".repeat(MAX_NATIVE_TEXT_QUERY_BYTES);
        let mut draft = MarkdownDraft::from_markdown(&visible).unwrap();
        let selection = MAX_NATIVE_TEXT_QUERY_BYTES - 1..MAX_NATIVE_TEXT_QUERY_BYTES;
        draft.set_selection_utf16(selection.clone()).unwrap();
        let window = first_preview_window(&draft);
        assert_eq!(
            apply_format_action(&mut draft, &window, FormatAction::Bold),
            Ok(true)
        );
        let formatted = format!("{}**x**", "x".repeat(MAX_NATIVE_TEXT_QUERY_BYTES - 1));
        assert_eq!(draft.full_text(), formatted);
        assert!(draft.len_bytes() > MAX_NATIVE_TEXT_QUERY_BYTES);
        assert!(draft.undo());
        assert_eq!(draft.full_text(), visible);
        assert_eq!(draft.selection_utf16(), selection);
        assert!(draft.redo());
        assert_eq!(draft.full_text(), formatted);

        let tail = "Z".repeat(5000);
        let source = format!("{}🙂{tail}", "x".repeat(MAX_NATIVE_TEXT_QUERY_BYTES - 2));
        let mut draft = MarkdownDraft::from_markdown(&source).unwrap();
        let selection = MAX_NATIVE_TEXT_QUERY_BYTES - 2..MAX_NATIVE_TEXT_QUERY_BYTES;
        draft.set_selection_utf16(selection.clone()).unwrap();
        let window = PreviewWindow::for_global_range(&draft, selection.clone()).unwrap();
        assert!(window.bytes.start > 0);
        assert_eq!(
            apply_format_action(&mut draft, &window, FormatAction::Bold),
            Ok(true)
        );
        assert_eq!(
            draft.full_text(),
            format!(
                "{}**🙂**{tail}",
                "x".repeat(MAX_NATIVE_TEXT_QUERY_BYTES - 2)
            )
        );
        assert!(draft.undo());
        assert_eq!(draft.full_text(), source);
        assert_eq!(draft.selection_utf16(), selection);
        assert!(draft.redo());
        assert!(draft.full_text().contains("**🙂**"));
    }

    #[test]
    fn enter_uses_the_active_window_not_the_document_start_or_end() {
        let visible = "x".repeat(MAX_NATIVE_TEXT_QUERY_BYTES);
        let hidden = format!("{visible}Z");
        let mut draft = MarkdownDraft::from_markdown(&hidden).unwrap();
        draft
            .set_selection_utf16(MAX_NATIVE_TEXT_QUERY_BYTES..MAX_NATIVE_TEXT_QUERY_BYTES)
            .unwrap();
        let window = first_preview_window(&draft);
        assert_eq!(
            apply_enter_key(&mut draft, &window, "enter").unwrap(),
            (true, true)
        );
        assert_eq!(draft.full_text(), format!("{visible}\nZ"));
        assert_eq!(
            draft.selection_utf16(),
            MAX_NATIVE_TEXT_QUERY_BYTES + 1..MAX_NATIVE_TEXT_QUERY_BYTES + 1
        );
        assert!(draft.undo());
        assert_eq!(draft.full_text(), hidden);

        let caret = hidden.len();
        draft.set_selection_utf16(caret..caret).unwrap();
        let window = PreviewWindow::for_global_range(&draft, caret..caret).unwrap();
        assert_eq!(
            apply_enter_key(&mut draft, &window, "enter").unwrap(),
            (true, true)
        );
        assert_eq!(draft.full_text(), format!("{hidden}\n"));
        assert_eq!(draft.selection_utf16(), caret + 1..caret + 1);
    }

    #[test]
    fn native_deletion_stays_inside_the_active_window_and_preserves_graphemes() {
        let hidden = format!("{}Z", "x".repeat(MAX_NATIVE_TEXT_QUERY_BYTES));
        let mut draft = MarkdownDraft::from_markdown(&hidden).unwrap();
        draft
            .set_selection_utf16(MAX_NATIVE_TEXT_QUERY_BYTES..MAX_NATIVE_TEXT_QUERY_BYTES)
            .unwrap();
        let first = first_preview_window(&draft);
        assert!(delete_native_text(&mut draft, &first, false).is_ok());
        assert_eq!(draft.full_text(), hidden);
        assert!(
            !draft.can_undo(),
            "hidden text at the window edge is not editable"
        );

        let split_cluster = format!("{}e\u{301}Z", "x".repeat(MAX_NATIVE_TEXT_QUERY_BYTES - 1));
        let mut draft = MarkdownDraft::from_markdown(&split_cluster).unwrap();
        draft
            .set_selection_utf16(MAX_NATIVE_TEXT_QUERY_BYTES..MAX_NATIVE_TEXT_QUERY_BYTES)
            .unwrap();
        let first = first_preview_window(&draft);
        assert!(delete_native_text(&mut draft, &first, true).is_ok());
        assert_eq!(draft.full_text(), split_cluster);
        assert!(
            !draft.can_undo(),
            "a grapheme crossing the window edge is not editable"
        );
    }

    #[test]
    fn accessibility_selection_maps_utf16_orientation_to_text_run_characters() {
        let text = "A🙂é";
        assert_eq!(
            accessibility_text_selection(text, 1..3, false),
            Some((1, 2))
        );
        assert_eq!(accessibility_text_selection(text, 1..3, true), Some((2, 1)));
        assert_eq!(
            accessibility_text_selection(text, 3..3, false),
            Some((2, 2))
        );
        assert_eq!(
            accessibility_text_selection(text, 1..4, false),
            Some((1, 3))
        );
        assert_eq!(accessibility_text_selection(text, 1..5, false), None);
        assert_eq!(utf16_offset_to_character_index(text, 2), None);
    }

    #[test]
    fn accessibility_value_tracks_edits_and_stays_within_the_rendered_preview() {
        let mut draft = MarkdownDraft::from_markdown("first draft").unwrap();
        let window = first_preview_window(&draft);
        assert_eq!(accessibility_preview_value(&draft, &window), "first draft");
        draft.replace_range(0..5, "updated").unwrap();
        let window = first_preview_window(&draft);
        assert_eq!(
            accessibility_preview_value(&draft, &window),
            "updated draft"
        );

        let long = format!("{}🙂", "x".repeat(MAX_NATIVE_TEXT_QUERY_BYTES - 1));
        let long_draft = MarkdownDraft::from_markdown(&long).unwrap();
        let window = first_preview_window(&long_draft);
        let value = accessibility_preview_value(&long_draft, &window);
        assert_eq!(value.len(), MAX_NATIVE_TEXT_QUERY_BYTES - 1);
        assert!(value.is_char_boundary(value.len()));
    }

    #[test]
    fn native_adapter_caps_text_queries_and_preserves_utf16_adjustment() {
        let full = "x".repeat(holonomy_v7_text_window::MAX_MARKDOWN_DRAFT_BYTES);
        let draft = MarkdownDraft::from_markdown(&full).unwrap();
        let window = PreviewWindow::from_start(&draft, 0).unwrap();
        let (actual, text) = native_text_for_preview_window_range(
            &draft,
            &window,
            0..holonomy_v7_text_window::MAX_MARKDOWN_DRAFT_BYTES,
        )
        .unwrap();
        assert_eq!(text.len(), MAX_NATIVE_TEXT_QUERY_BYTES);
        assert_eq!(actual, 0..MAX_NATIVE_TEXT_QUERY_BYTES);
    }

    #[test]
    fn native_adapter_routes_selection_replacement_and_ime_composition() {
        let mut draft = MarkdownDraft::from_markdown("A🙂Z").unwrap();
        let mut window = first_preview_window(&draft);
        let (actual, text) = native_text_for_preview_window_range(&draft, &window, 1..3).unwrap();
        assert_eq!(actual, 1..3);
        assert_eq!(text, "🙂");

        draft.set_selection_utf16(1..3).unwrap();
        replace_native_text(&mut draft, &window, None, "é").unwrap();
        assert_eq!(draft.full_text(), "AéZ");
        assert_eq!(draft.selection_utf16(), 2..2);
        window = first_preview_window(&draft);

        replace_and_mark_native_text(&mut draft, &window, Some(1..2), "かな🙂", Some(2..4))
            .unwrap();
        assert_eq!(draft.full_text(), "Aかな🙂Z");
        assert_eq!(draft.marked_range_utf16(), Some(1..5));
        assert_eq!(draft.selection_utf16(), 3..5);
        draft.unmark_text();
        assert!(draft.undo());
        assert_eq!(draft.full_text(), "AéZ");
        assert_eq!(draft.marked_range_utf16(), None);
        assert!(draft.undo());
        assert_eq!(draft.full_text(), "A🙂Z");
        assert!(
            !draft.undo(),
            "the replacement and composition are distinct groups"
        );
    }

    #[test]
    fn native_adapter_replaces_marked_text_on_preedit_updates_and_commit() {
        let mut draft = MarkdownDraft::from_markdown("A🙂Z").unwrap();
        draft.set_selection_utf16(4..4).unwrap();
        let mut window = first_preview_window(&draft);

        replace_and_mark_native_text(&mut draft, &window, None, "か", None).unwrap();
        assert_eq!(draft.full_text(), "A🙂Zか");
        assert_eq!(draft.marked_range_utf16(), Some(4..5));
        assert_eq!(draft.selection_utf16(), 5..5);
        window = first_preview_window(&draft);

        replace_and_mark_native_text(&mut draft, &window, None, "かな🙂", Some(0..2)).unwrap();
        assert_eq!(draft.full_text(), "A🙂Zかな🙂");
        assert_eq!(draft.marked_range_utf16(), Some(4..8));
        assert_eq!(draft.selection_utf16(), 4..6);
        window = first_preview_window(&draft);

        replace_native_text(&mut draft, &window, None, "仮名").unwrap();
        assert_eq!(draft.full_text(), "A🙂Z仮名");
        assert_eq!(draft.marked_range_utf16(), None);
        assert_eq!(draft.selection_utf16(), 6..6);

        assert!(draft.undo());
        assert_eq!(draft.full_text(), "A🙂Z");
        assert_eq!(draft.marked_range_utf16(), None);
        assert_eq!(draft.selection_utf16(), 4..4);
        assert!(!draft.undo(), "all IME updates form one edit group");
        assert!(draft.redo());
        assert_eq!(draft.full_text(), "A🙂Z仮名");
        assert_eq!(draft.marked_range_utf16(), None);
    }

    #[test]
    fn native_keyboard_navigation_keeps_reversed_utf16_selection_direction() {
        let mut draft = MarkdownDraft::from_markdown("A🙂e\u{301}Z").unwrap();
        assert!(apply_navigation_key(&mut draft, "left", false));
        assert_eq!(draft.selection_utf16(), 5..5);
        assert!(apply_navigation_key(&mut draft, "left", true));
        assert_eq!(draft.selection_utf16(), 3..5);
        assert!(draft.selection_reversed());
        assert_eq!(draft.selection_head_utf16(), 3);

        assert!(apply_navigation_key(&mut draft, "right", true));
        assert_eq!(draft.selection_utf16(), 5..5);
        assert!(!draft.selection_reversed());
        assert!(apply_navigation_key(&mut draft, "right", true));
        assert_eq!(draft.selection_utf16(), 5..6);
        assert!(!draft.selection_reversed());
        assert!(!apply_navigation_key(&mut draft, "up", false));
    }

    #[test]
    fn native_adapter_bounds_each_replacement_but_edits_the_full_draft_window() {
        let source = format!("{}Z", "x".repeat(MAX_NATIVE_TEXT_QUERY_BYTES + 8));
        let mut draft = MarkdownDraft::from_markdown(&source).unwrap();
        let selection = MAX_NATIVE_TEXT_QUERY_BYTES + 4..MAX_NATIVE_TEXT_QUERY_BYTES + 4;
        draft.set_selection_utf16(selection.clone()).unwrap();
        let window = PreviewWindow::for_global_range(&draft, selection.clone()).unwrap();
        assert!(window.bytes.start > 0);
        replace_native_text(&mut draft, &window, Some(selection.clone()), "y").unwrap();
        assert_eq!(draft.full_text().len(), source.len() + 1);
        assert!(draft.undo());
        assert_eq!(draft.full_text(), source);

        let oversized = "y".repeat(MAX_NATIVE_TEXT_QUERY_BYTES + 1);
        assert_eq!(
            replace_native_text(&mut draft, &window, Some(selection.clone()), &oversized),
            Err(DraftError::ExceedsLimit)
        );
        assert_eq!(draft.full_text(), source);
        assert_eq!(draft.selection_utf16(), selection);
        assert!(
            !draft.can_undo(),
            "rejected native replacement creates no history"
        );
    }

    #[test]
    fn native_adapter_rejects_over_limit_replacements_atomically() {
        let full = "x".repeat(holonomy_v7_text_window::MAX_MARKDOWN_DRAFT_BYTES);
        let mut draft = MarkdownDraft::from_markdown(&full).unwrap();
        draft.set_selection_utf16(0..0).unwrap();
        let window = first_preview_window(&draft);
        assert_eq!(
            replace_native_text(&mut draft, &window, Some(0..0), "y"),
            Err(DraftError::ExceedsLimit)
        );
        assert_eq!(draft.len_bytes(), full.len());
        assert_eq!(draft.selection_utf16(), 0..0);
    }
}

fn main() {
    if let Err(error) = network_boundary::require_isolated_network() {
        eprintln!(
            "FAIL: refusing to start the Holonomy shell without runtime network denial: {error}. Launch it through scripts/run_in_network_namespace.sh."
        );
        std::process::exit(1);
    }

    let file_picker_smoke = std::env::var("HOLONOMY_FILE_PICKER_SMOKE").ok();
    if let Some(mode) = file_picker_smoke.as_deref() {
        if !matches!(mode, "import" | "export") {
            eprintln!("unsupported HOLONOMY_FILE_PICKER_SMOKE mode: {mode}");
            std::process::exit(2);
        }
    }

    let platform = gpui_linux::current_platform(false);
    Application::with_platform(platform).run(move |cx: &mut App| {
        // The accessibility-limit smoke drives the editor to the native text-query
        // bound (4 KiB) and then attempts one more keystroke, so it needs the same
        // native window as the input smoke plus a fixture at the limit.
        let accessibility_limit_smoke =
            std::env::var_os("HOLONOMY_NATIVE_ACCESSIBILITY_LIMIT_SMOKE").is_some();
        let native_input_smoke = std::env::var_os("HOLONOMY_NATIVE_INPUT_SMOKE").is_some()
            || accessibility_limit_smoke;
        let native_scroll_smoke = std::env::var_os("HOLONOMY_NATIVE_SCROLL_SMOKE").is_some();
        let window = cx
            .open_window(WindowOptions::default(), |_, cx| {
                cx.new(|cx| {
                    // The limit fixture is built, not a literal, so it needs to
                    // outlive the `&str` the other arms produce.
                    let limit_source;
                    let source = if accessibility_limit_smoke {
                        limit_source = "x".repeat(MAX_NATIVE_TEXT_QUERY_BYTES - 1);
                        limit_source.as_str()
                    } else if native_input_smoke {
                        "A🙂e\u{301}Z"
                    } else if file_picker_smoke.as_deref() == Some("import") {
                        ""
                    } else if file_picker_smoke.as_deref() == Some("export") {
                        FILE_PICKER_EXPORT_SMOKE_DRAFT
                    } else {
                        SAMPLE_MARKDOWN_DRAFT
                    };
                    let mut draft = if native_scroll_smoke {
                        // Fill to the cap by construction. The old
                        // `repeat(cap / 5) + push('x')` only summed to the cap
                        // while `cap % 5 == 4`; at 10 MiB it is one byte over and
                        // the app panics at startup, which the smoke reports as a
                        // window-search timeout.
                        let scroll_cap = holonomy_v7_text_window::MAX_MARKDOWN_DRAFT_BYTES;
                        let mut scroll_source = "line\n".repeat(scroll_cap / 5);
                        scroll_source.push_str(&"x".repeat(scroll_cap - scroll_source.len()));
                        assert_eq!(scroll_source.len(), scroll_cap);
                        MarkdownDraft::from_markdown(&scroll_source)
                    } else {
                        MarkdownDraft::from_markdown(source)
                    }
                    .expect("sample draft is below the fixed byte limit");
                    if accessibility_limit_smoke {
                        // Caret at the end so the script's End keypress and its
                        // over-limit keystroke both act where the bound is.
                        let end = draft.full_text().len();
                        draft
                            .set_selection_utf16(end..end)
                            .expect("accessibility limit smoke caret is at the fixture end");
                    } else if native_input_smoke {
                        draft
                            .set_selection_utf16(6..6)
                            .expect("native smoke caret is within the sample text");
                    } else if native_scroll_smoke {
                        draft
                            .set_selection_utf16(0..0)
                            .expect("native scroll smoke caret is at the draft start");
                    }
                    OfflineShell {
                        draft,
                        focus_handle: cx.focus_handle(),
                        preview_layout: TextLayout::default(),
                        preview_scroll_handle: ScrollHandle::new(),
                        preview_window: PreviewWindow::default(),
                        preview_scroll_state: PreviewScrollState::default(),
                        last_preview_reveal: None,
                        selection_drag_anchor_utf16: None,
                        document_status:
                            "In-memory draft · .md import/export · 10 MiB editor limit.".into(),
                        file_operation_in_progress: false,
            protected: None,
            pending_protected: None,
            passphrase_input: MarkdownDraft::new(),
            first_passphrase: String::new(),
            search_input: MarkdownDraft::new(),
            search_open: false,
            search_focus_handle: cx.focus_handle(),
            search_match_count: None,
                    }
                })
            })
            .expect("failed to open the Holonomy shell window");

        if file_picker_smoke.is_some() {
            window
                .update(cx, |shell, window, cx| {
                    window.set_window_title("Holonomy File Picker Smoke");
                    let focus_handle = shell.focus_handle.clone();
                    window.focus(&focus_handle, cx);
                })
                .expect("failed to configure the Linux file-picker smoke window");
        }

        if native_input_smoke {
            window
                .update(cx, |shell, window, cx| {
                    window.set_window_title("Holonomy Native Input Smoke");
                    let focus_handle = shell.focus_handle.clone();
                    window.focus(&focus_handle, cx);
                    window.on_next_frame(|window, _| {
                        window.on_next_frame(|_, _| {
                            println!("HOLONOMY_NATIVE_INPUT_READY");
                        });
                    });
                })
                .expect("failed to configure native input smoke window");
        }

        if native_scroll_smoke {
            window
                .update(cx, |shell, window, cx| {
                    window.set_window_title("Holonomy Native Scroll Smoke");
                    let focus_handle = shell.focus_handle.clone();
                    window.focus(&focus_handle, cx);
                    let scroll_view = cx.entity();
                    window.on_next_frame(move |window, _| {
                        let scroll_view = scroll_view.clone();
                        window.on_next_frame(move |_, cx| {
                            let (bounds, start, end, draft_bytes, selection, reversed) =
                                scroll_view.update(cx, |shell, _| {
                                    (
                                        shell.preview_scroll_handle.bounds(),
                                        shell.preview_window.bytes.start,
                                        shell.preview_window.bytes.end,
                                        shell.draft.len_bytes(),
                                        shell.draft.selection_utf16(),
                                        shell.draft.selection_reversed(),
                                    )
                                });
                            println!(
                                "HOLONOMY_NATIVE_SCROLL_READY viewport_x={} viewport_y={} viewport_width={} viewport_height={} start={} end={} draft_bytes={} selection={}..{} reversed={}",
                                u32::from(bounds.origin.x),
                                u32::from(bounds.origin.y),
                                u32::from(bounds.size.width),
                                u32::from(bounds.size.height),
                                start,
                                end,
                                draft_bytes,
                                selection.start,
                                selection.end,
                                reversed
                            );
                        });
                    });
                })
                .expect("failed to configure native scroll smoke window");
        }

        if std::env::var_os("HOLONOMY_SMOKE_TEST").is_some() {
            // GPUI invokes next-frame callbacks before drawing that frame. Queue a second
            // callback so its invocation proves the first event-loop frame was drawn and
            // presented. Quit from inside the event loop, not during launch initialization.
            window
                .update(cx, |_, window, _| {
                    window.on_next_frame(|window, _| {
                        window.on_next_frame(|_, cx| {
                            println!("HOLONOMY_FRAME_PRESENTED");
                            cx.quit();
                        });
                    });
                })
                .expect("failed to schedule the GPUI frame smoke check");
        }
    });
}

/// §5's transfer-boundary rule, enforced over this file's own source.
///
/// `LONG-DOCUMENT-DESIGN.md` §5 option (b) says the single whole-document
/// materialisation is acceptable **only** if something fails when it is reached
/// from a paint or edit path. A call-graph walk over Rust source is not something
/// this prototype has, and hand-maintained lists rot, so this checks the two
/// things that are actually true of the code and cheap to verify:
///
/// 1. every call to a whole-document accessor names its enclosing function, and
///    that function is in the allowlist below;
/// 2. none of the file's per-frame and per-keystroke entry points contains one.
///
/// This is a lexical guard, not a proof: a call routed through a callback or a
/// trait object could still slip past it. It is stated that way here because the
/// difference matters when reading the claim in §5 — this catches the mistake
/// people actually make (reaching for the whole document inside an event
/// handler), not a determined attempt to evade it.
const WHOLE_DOCUMENT_ALLOWLIST: [&str; 6] = [
    // Named transfer points: the document is being created or saved.
    "create_protected",
    "save_protected",
    "sync_protected_draft",
    "begin_export",
    // A comparison of two buffers at a prompt, not a materialisation of one.
    "begin_import",
    // The one deliberate O(document) scan: run when the Find query changes and
    // cached, so `render` never reaches it.
    "refresh_search_match_count",
];

const PER_EVENT_ENTRY_POINTS: [&str; 8] = [
    "fn render",
    "fn text_for_range",
    "fn replace_and_mark_text_in_range",
    "fn selected_text_range",
    "fn text_length_utf16",
    "fn text_input_editable_range",
    // The Find field's own key handler and the recount it performs are per-event
    // paths too. A future "just recount it in the getter" edit is exactly the
    // mistake this list exists to catch.
    "fn search_match_status",
    "fn apply_search_key",
];

/// Methods that cost O(document), whether or not they return the text.
///
/// `count_matches` is here because a scan is a whole-document access in every way
/// that matters for a paint path: it reads every leaf. Leaving it out was the
/// guard's own blind spot — the first version protected three *accessors* and so
/// could not see a scan at all.
const WHOLE_DOCUMENT_ACCESSORS: [&str; 4] = [
    "flatten_for_transfer",
    "full_text",
    "contents_equal",
    "count_matches",
];

#[cfg(test)]
mod transfer_boundary_tests {
    use super::{PER_EVENT_ENTRY_POINTS, WHOLE_DOCUMENT_ACCESSORS, WHOLE_DOCUMENT_ALLOWLIST};

    /// The source of this file, so the guard reads production code only.
    fn production_source() -> &'static str {
        include_str!("main.rs")
            .split("#[cfg(test)]\nmod tests {")
            .next()
            .expect("the test module follows production code")
    }

    /// The function enclosing `offset`, by scanning back for a `fn` line.
    fn enclosing_function(source: &str, offset: usize) -> Option<String> {
        source[..offset].rfind("fn ").map(|start| {
            source[start + 3..]
                .split(|character: char| !character.is_alphanumeric() && character != '_')
                .next()
                .unwrap_or_default()
                .to_string()
        })
    }

    #[test]
    fn every_whole_document_call_is_a_named_transfer_point() {
        let source = production_source();
        // Everything before the last top-level `use` statement is imports.
        let imports_end = source.rfind("\nuse ").map(|index| {
            source[index + 1..]
                .find(';')
                .map_or(index, |end| index + 1 + end)
        });
        let mut found = 0;
        for accessor in WHOLE_DOCUMENT_ACCESSORS {
            for (offset, _) in source.match_indices(accessor) {
                // Skip the definition and any doc comment mention.
                let line_start = source[..offset].rfind('\n').map_or(0, |index| index + 1);
                let line_end = source[offset..]
                    .find('\n')
                    .map_or(source.len(), |index| offset + index);
                let line = &source[line_start..line_end];
                // Imports, constants, and doc comments mention these names
                // without calling them. The import block is skipped by position
                // rather than by parsing, because a multi-line `use` cannot be
                // recognised from one line.
                let trimmed = line.trim_start();
                if imports_end.is_some_and(|end| offset < end)
                    || trimmed.starts_with("//")
                    || line.contains("const ")
                {
                    continue;
                }
                let enclosing = enclosing_function(source, offset).unwrap_or_default();
                if enclosing == "flatten_for_transfer" || enclosing == "full_text" {
                    continue;
                }
                found += 1;
                assert!(
                    WHOLE_DOCUMENT_ALLOWLIST.contains(&enclosing.as_str()),
                    "{accessor} is called from `{enclosing}`, which is not a named transfer point"
                );
            }
        }
        assert!(
            found > 0,
            "the guard found no whole-document calls at all, so it is not testing anything"
        );
    }

    #[test]
    fn no_per_event_entry_point_materialises_the_document() {
        let source = production_source();
        for accessor in WHOLE_DOCUMENT_ACCESSORS {
            for (offset, _) in source.match_indices(accessor) {
                let enclosing = enclosing_function(source, offset).unwrap_or_default();
                let is_entry_point = PER_EVENT_ENTRY_POINTS
                    .iter()
                    .any(|entry| enclosing == entry.trim_start_matches("fn "));
                assert!(
                    !is_entry_point,
                    "{accessor} is called from the per-event entry point `{enclosing}`"
                );
            }
        }
        // The entry-point list itself must still name real functions, or the
        // assertion above silently covers nothing.
        for entry in PER_EVENT_ENTRY_POINTS {
            assert!(
                source.contains(entry),
                "entry point `{entry}` no longer exists; update the guard"
            );
        }
    }
}
