//! Opt-in GPUI editor: native vector glyphs, with the existing encrypted session underneath.
#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod chrome;
mod design;
mod home;
mod library;
mod motion;
mod preferences;
mod settings;
mod shortcuts;

use design::components as ui;
use gpui::{
    canvas, div, fill, point, prelude::*, px, rgb, size, App, Application, Bounds, Context,
    FocusHandle, KeyDownEvent, MouseButton, PathBuilder, Pixels, Window, WindowBounds,
    WindowOptions,
};
use holonomy_native::{BoxRect, Ink, SecretInput, Session, VectorFrame};
use holonomy_shell::{Intent, Move};
use holonomy_text::{Alignment, FontFamily, Heading, ListKind, StylePatch, TriState};
use std::path::Path;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc, Arc,
};
use std::time::Duration;
use zeroize::Zeroize;

/// How often the unlock worker's channel is checked while a passphrase is being verified.
const UNLOCK_POLL_MS: u64 = 50;
/// How often an idle window re-checks for a tripped session. Nothing else rides on this timer.
const IDLE_POLL_MS: u64 = 250;

#[derive(Clone, Copy, PartialEq)]
enum Screen {
    Home,
    Unlock,
    Editor,
    Find,
    Bookmark,
    Link,
}

struct UnlockWorker(Arc<AtomicBool>);

impl Drop for UnlockWorker {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

struct PendingUnlock {
    receiver: mpsc::Receiver<std::result::Result<holonomy_gui::store::PreparedDocument, String>>,
    timeout: Option<Duration>,
}

struct NativeHome {
    focus: FocusHandle,
    fonts: holonomy_eye::FontSet,
    dark: bool,
    screen: Screen,
    create: bool,
    path: String,
    passphrase: SecretInput,
    preedit: SecretInput,
    editing_path: bool,
    query: SecretInput,
    search_index: u64,
    session: Option<Session>,
    pending_unlock: Option<PendingUnlock>,
    /// True only when a derivation on this form actually failed. The form may say the
    /// passphrase was wrong or the file altered, and it may not say that because the
    /// path was empty, a worker stopped or the input hit its byte limit.
    unlock_refused: bool,
    unlock_worker_active: Arc<AtomicBool>,
    status: String,
    save_failure: Option<String>,
    bounds: Bounds<Pixels>,
    dragging: bool,
    library: library::Library,
    show_history: bool,
    sidebar_hidden: bool,
    sidebar_forced: bool,
    sidebar_custom_width: Option<f32>,
    resizing_sidebar: bool,
    settings_page: Option<usize>,
    show_formatting: bool,
    show_typography: bool,
    home_grid: bool,
    sort_descending: bool,
    hide_hidden: bool,
    home_menu: Option<home::Menu>,
    library_filter: String,
    library_selection: usize,
    search_open: bool,
    folder_create: bool,
    shortcuts: shortcuts::Shortcuts,
    shortcut_capture: Option<String>,
    shortcut_notice: String,
    /// Title last handed to the window system, so unchanged frames never repeat that call.
    title: String,
    /// Per-frame document layout times in milliseconds, collected only when
    /// `HOLONOMY_NATIVE_TIMING` is set so the qualification drill can report interactive latency.
    frame_millis: Vec<f32>,
}

/// The drill turns this on to measure how long one document frame takes to build. Off by default so
/// a normal session never pays for the bookkeeping.
fn timing_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("HOLONOMY_NATIVE_TIMING").is_some())
}

/// Paint-phase timings, collected only under `HOLONOMY_NATIVE_TIMING`. `paint_frame` has no
/// `Context`, so the samples live in a process-wide buffer that the summary drains on exit.
static PAINT_MILLIS: std::sync::Mutex<Vec<f32>> = std::sync::Mutex::new(Vec::new());

/// Frame timings are summarised once the window goes away, so the distribution does not depend on
/// how long the drill waits between captures.
impl Drop for NativeHome {
    fn drop(&mut self) {
        if !timing_enabled() || self.frame_millis.is_empty() {
            return;
        }
        let mut sorted = std::mem::take(&mut self.frame_millis);
        sorted.sort_by(f32::total_cmp);
        let pick = |q: f32| sorted[((sorted.len() - 1) as f32 * q).round() as usize];
        let mean = sorted.iter().sum::<f32>() / sorted.len() as f32;
        let max = sorted[sorted.len() - 1];
        let mut painted = PAINT_MILLIS
            .lock()
            .map(|mut times| std::mem::take(&mut *times))
            .unwrap_or_default();
        painted.sort_by(f32::total_cmp);
        let paint = |q: f32| {
            if painted.is_empty() {
                0.
            } else {
                painted[((painted.len() - 1) as f32 * q).round() as usize]
            }
        };
        eprintln!(
            "holonomy-frame-stats n={} mean={mean:.2}ms p50={:.2}ms p95={:.2}ms max={max:.2}ms paint_p50={:.2}ms paint_p95={:.2}ms",
            sorted.len(),
            pick(0.5),
            pick(0.95),
            paint(0.5),
            paint(0.95)
        );
    }
}

fn button(id: &'static str, label: impl Into<gpui::SharedString>) -> gpui::Stateful<gpui::Div> {
    design::components::button(id, label)
}

fn field(
    id: &'static str,
    label: String,
    empty: bool,
    active: bool,
    palette: design::Palette,
) -> gpui::Stateful<gpui::Div> {
    let field = design::components::field(id, label, active, palette);
    // A placeholder must not read as typed text.
    field.text_color(rgb(if empty { palette.muted } else { palette.ink }))
}

/// A status line is read on its own, so it starts like a sentence and stops once.
/// The `Display` texts it comes from are lowercase clauses meant for embedding.
fn sentence(text: &str) -> String {
    let mut chars = text.chars();
    let mut out = match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>(),
        None => return String::new(),
    };
    out.extend(chars);
    if !out.ends_with(['.', '!', '?']) {
        out.push('.');
    }
    out
}

impl NativeHome {
    fn new(cx: &mut Context<Self>) -> Self {
        let preferences = preferences::Preferences::load();
        let path = std::env::args().nth(1).unwrap_or_default();
        let library_folder = if path.is_empty() {
            std::env::current_dir().unwrap_or_else(|_| ".".into())
        } else {
            let absolute = std::env::current_dir()
                .unwrap_or_else(|_| ".".into())
                .join(&path);
            absolute.parent().unwrap_or(Path::new(".")).to_path_buf()
        };
        let screen = if path.is_empty() {
            Screen::Home
        } else {
            Screen::Unlock
        };
        // A single slow heartbeat catches a session that trips while nothing else is happening. The
        // fast unlock poll is started by `unlock` itself and stops as soon as the worker answers, so
        // an idle window wakes up four times a second instead of twenty and the CPU is free to idle.
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(IDLE_POLL_MS))
                .await;
            if this
                .update(cx, |this, cx| {
                    if this.session.as_ref().is_some_and(Session::tripped) {
                        this.wipe(cx);
                        cx.notify();
                    }
                })
                .is_err()
            {
                break;
            }
        })
        .detach();
        Self {
            focus: cx.focus_handle(),
            fonts: holonomy_eye::FontSet::embedded(17).expect("embedded fonts"),
            dark: preferences.dark,
            screen,
            create: false,
            path,
            passphrase: SecretInput::default(),
            preedit: SecretInput::default(),
            editing_path: true,
            query: SecretInput::default(),
            search_index: 0,
            session: None,
            pending_unlock: None,
            unlock_refused: false,
            unlock_worker_active: Arc::new(AtomicBool::new(false)),
            status: String::new(),
            save_failure: None,
            bounds: Bounds::default(),
            dragging: false,
            library: library::Library::new(library_folder),
            show_history: false,
            sidebar_hidden: preferences.sidebar_hidden,
            sidebar_forced: false,
            sidebar_custom_width: preferences.sidebar_width,
            resizing_sidebar: false,
            settings_page: None,
            show_formatting: preferences.show_formatting,
            show_typography: false,
            home_grid: preferences.home_grid,
            sort_descending: preferences.sort_descending,
            hide_hidden: preferences.hide_hidden,
            home_menu: None,
            library_filter: String::new(),
            library_selection: 0,
            search_open: false,
            folder_create: false,
            shortcuts: preferences.shortcuts,
            shortcut_capture: None,
            shortcut_notice: String::new(),
            title: String::new(),
            frame_millis: Vec::new(),
        }
    }

    fn open_settings(&mut self, cx: &mut Context<Self>) {
        if !composition_ready(&self.preedit, &mut self.status) {
            return;
        }
        self.home_menu = None;
        self.search_open = false;
        self.folder_create = false;
        self.settings_page = Some(0);
        // A page opened fresh collects nothing yet, so neither an old capture nor the
        // notice that described it may survive the trip.
        self.shortcut_capture = None;
        self.shortcut_notice.clear();
        cx.notify();
    }

    fn close_settings(&mut self, cx: &mut Context<Self>) {
        self.save_preferences();
        self.settings_page = None;
        self.shortcut_capture = None;
        self.shortcut_notice.clear();
        cx.notify();
    }

    fn begin_document(&mut self, create: bool) {
        if !self.composition_ready() {
            return;
        }
        if self.session.is_some() {
            self.home();
            if self.session.is_some() {
                return;
            }
        }
        self.create = create;
        if create {
            self.path.clear();
        }
        self.passphrase.zeroize();
        self.editing_path = true;
        self.screen = Screen::Unlock;
        self.status.clear();
        self.unlock_refused = false;
    }

    fn open_library_entry(&mut self, entry: &library::Entry) {
        if !self.composition_ready() {
            return;
        }
        if entry.directory {
            self.library.navigate(&entry.path);
        } else {
            // Validate before saving/closing or changing the selected path. A refused
            // library name must never leave the unlock form targeting the old file.
            let Some(path) = library::input_path(&entry.path) else {
                self.status = "This path cannot be entered as bounded UTF-8 text.".into();
                return;
            };
            self.begin_document(false);
            if self.screen == Screen::Unlock && self.session.is_none() {
                self.path = path.into();
                self.editing_path = false;
            }
        }
    }

    fn report(&mut self, result: holonomy_native::Result<()>, success: &str) {
        self.status = match result {
            Ok(()) => success.into(),
            Err(error) => error.to_string(),
        };
    }

    // A composition belongs to the current field, selection and document view. Never route
    // its later platform commit into a different destination or move its insertion point.
    fn composition_ready(&mut self) -> bool {
        if self.pending_unlock.is_some() {
            self.status =
                "Unlocking securely… You can cancel while the derivation finishes.".into();
            return false;
        }
        composition_ready(&self.preedit, &mut self.status)
    }

    fn apply(&mut self, intent: Intent) {
        self.try_apply(intent);
    }

    fn try_apply(&mut self, intent: Intent) -> bool {
        if !self.composition_ready() {
            return false;
        }
        if let Some(session) = self.session.as_mut() {
            let navigation = matches!(intent, Intent::RevealCaret);
            let result = session.apply(intent);
            let accepted = result.is_ok();
            if !navigation || !accepted {
                self.report(result, "");
            }
            accepted
        } else {
            self.status = "No document is open.".into();
            false
        }
    }

    fn save_preferences(&mut self) -> bool {
        let preferences = preferences::Preferences {
            dark: self.dark,
            sidebar_width: self.sidebar_custom_width,
            shortcuts: self.shortcuts.clone(),
            sidebar_hidden: self.sidebar_hidden,
            show_formatting: self.show_formatting,
            home_grid: self.home_grid,
            sort_descending: self.sort_descending,
            hide_hidden: self.hide_hidden,
        };
        match preferences.save() {
            Ok(()) => true,
            Err(error) => {
                self.status = format!("Could not save interface preferences: {error}");
                false
            }
        }
    }

    fn save(&mut self) -> bool {
        // A preferences write that failed must stay visible: the document commit below replaces
        // the status line, and "Saved" over a lost toggle is the wrong thing to leave on screen.
        let preferences_saved = self.save_preferences();
        if self.pending_unlock.is_some() {
            self.status = "Cancel the in-progress unlock before closing.".into();
            return false;
        }
        if let Err(error) = ensure_no_composition(&self.preedit) {
            self.status = error.to_string();
            return false;
        }
        let Some(session) = self.session.as_mut() else {
            // Nothing is open: there is nothing to commit and nothing to report. Claiming a save
            // here used to overwrite the status line on Home and Settings.
            return true;
        };
        match session.prepare_close() {
            Ok(()) => {
                self.save_failure = None;
                self.status = if preferences_saved {
                    "Saved to an authenticated witness.".into()
                } else {
                    "Document saved, but interface preferences could not be written.".into()
                };
                true
            }
            Err(error) => {
                let message = error.to_string();
                self.status = "Do not assume changes are durable.".into();
                self.save_failure = Some(message);
                false
            }
        }
    }

    fn home(&mut self) {
        if !self.save() {
            return;
        }
        self.session.take();
        self.save_failure = None;
        self.unlock_refused = false;
        self.preedit.zeroize();
        self.passphrase.zeroize();
        self.query.zeroize();
        self.show_history = false;
        self.screen = Screen::Home;
    }

    fn unlock(&mut self, cx: &mut Context<Self>) {
        if self.pending_unlock.is_some() {
            return;
        }
        if let Err(error) = ensure_no_composition(&self.preedit) {
            self.status = error.to_string();
            return;
        }
        let timeout = match std::env::var("HOLONOMY_DEADMAN_MS") {
            Ok(value) => holonomy_native::parse_deadman_timeout(Some(&value)),
            Err(std::env::VarError::NotPresent) => Ok(None),
            Err(error) => Err(error.into()),
        };
        let timeout = match timeout {
            Ok(timeout) => timeout,
            Err(error) => {
                self.status = error.to_string();
                return;
            }
        };
        if self.path.trim().is_empty() {
            self.status = "Choose a document path.".into();
            return;
        }
        if self.unlock_worker_active.swap(true, Ordering::AcqRel) {
            self.status =
                "The cancelled derivation is still clearing. Please wait a moment.".into();
            return;
        }
        let worker = UnlockWorker(Arc::clone(&self.unlock_worker_active));
        // Move, never copy, the bounded passphrase. No locked key owners or editor Rc state
        // cross threads. Dropping the receiver on Cancel makes a late result zeroize on drop.
        let passphrase = std::mem::take(&mut self.passphrase);
        let path = self.path.clone();
        let create = self.create;
        let (sender, receiver) = mpsc::sync_channel(1);
        match std::thread::Builder::new()
            .name("holonomy-unlock".into())
            .spawn(move || {
                let _worker = worker;
                let result = holonomy_native::prepare_document(
                    Path::new(&path),
                    passphrase.as_bytes(),
                    create,
                );
                drop(passphrase);
                let _ = sender.send(result);
            }) {
            Ok(_) => {
                self.pending_unlock = Some(PendingUnlock { receiver, timeout });
                self.status = if create {
                    "Preparing encryption…"
                } else {
                    "Unlocking securely…"
                }
                .into();
                self.poll_unlock_until_ready(cx);
            }
            Err(error) => {
                // The passphrase moved into the closure and was zeroized with it, so say so
                // instead of leaving an empty field to look like a typing fault.
                self.status = format!(
                    "Could not start the unlock worker: {error}. The passphrase was cleared; \
                     enter it again."
                );
            }
        }
    }

    /// Watches the unlock worker at interactive latency, then stops: the loop ends as soon as there
    /// is no pending unlock, whether the worker answered or the user cancelled.
    fn poll_unlock_until_ready(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(UNLOCK_POLL_MS))
                .await;
            let pending = match this.update(cx, |this, cx| {
                this.poll_unlock(cx);
                this.pending_unlock.is_some()
            }) {
                Ok(pending) => pending,
                Err(_) => break,
            };
            if !pending {
                break;
            }
        })
        .detach();
    }

    fn poll_unlock(&mut self, cx: &mut Context<Self>) {
        let Some(pending) = &self.pending_unlock else {
            return;
        };
        // Only a derivation that ran and answered may accuse the passphrase. A worker that
        // stopped without answering is an infrastructure failure: it gets the footer line and
        // leaves the form's red line alone, because the user's passphrase was never tested.
        let (result, accused) = match pending.receiver.try_recv() {
            Ok(result) => (result, true),
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => {
                (Err("Unlock worker stopped. Please retry.".into()), false)
            }
        };
        let timeout = self
            .pending_unlock
            .take()
            .and_then(|pending| pending.timeout);
        let result = result.and_then(|prepared| {
            let document = prepared.finish().map_err(|error| error.to_string())?;
            let mut session = Session::from_document(Path::new(&self.path), document)
                .map_err(|error| error.to_string())?;
            if let Some(timeout) = timeout {
                session
                    .set_deadman(timeout)
                    .map_err(|error| error.to_string())?;
            }
            Ok(session)
        });
        match result {
            Ok(session) => {
                if let Some(parent) = session.path().parent() {
                    let folder = if parent.as_os_str().is_empty() {
                        Path::new(".")
                    } else {
                        parent
                    };
                    self.library.navigate(folder);
                }
                self.session = Some(session);
                self.screen = Screen::Editor;
                self.status.clear();
                self.unlock_refused = false;
            }
            Err(error) => {
                self.status = sentence(&error);
                self.unlock_refused = accused;
                self.editing_path = false;
            }
        }
        cx.notify();
    }

    fn cancel_unlock(&mut self) {
        self.pending_unlock.take();
        self.unlock_refused = false;
        self.preedit.zeroize();
        self.passphrase.zeroize();
        self.screen = Screen::Home;
        self.status =
            "Cancelled. Any in-flight derivation clears its temporary secret when it finishes."
                .into();
    }

    fn resize_text(&mut self, delta: i32) {
        if let Some(session) = &self.session {
            let size = match session.toolbar().size_milli {
                TriState::Uniform(size) => size,
                TriState::Mixed => 1000,
            };
            let mut patch = StylePatch::new();
            patch.size_milli = Some(adjust_text_size(size, delta));
            self.apply(Intent::Format(patch));
        }
    }

    fn format(&mut self, kind: u8) {
        if let Some(session) = &self.session {
            let toolbar = session.toolbar();
            let mut patch = StylePatch::new();
            match kind {
                0 => patch.bold = Some(!matches!(toolbar.bold, TriState::Uniform(true))),
                1 => patch.italic = Some(!matches!(toolbar.italic, TriState::Uniform(true))),
                2 => patch.underline = Some(!matches!(toolbar.underline, TriState::Uniform(true))),
                3 => {
                    patch.strikethrough =
                        Some(!matches!(toolbar.strikethrough, TriState::Uniform(true)))
                }
                4 => patch.code_span = Some(!matches!(toolbar.code_span, TriState::Uniform(true))),
                _ => return,
            }
            self.apply(Intent::Format(patch));
        }
    }

    fn find(&mut self) {
        if let Some(session) = &mut self.session {
            self.status = match session.find(&self.query, self.search_index) {
                Ok(count) => {
                    self.search_index = if count == 0 {
                        0
                    } else {
                        (self.search_index + 1) % count
                    };
                    format!("{count} matches")
                }
                Err(error) => error.to_string(),
            };
        }
    }

    fn wipe(&mut self, cx: &mut Context<Self>) {
        self.settings_page = None;
        self.shortcut_capture = None;
        self.search_open = false;
        self.folder_create = false;
        self.home_menu = None;
        self.library_filter.clear();

        let cancelled_worker = self.pending_unlock.take().is_some()
            || self.unlock_worker_active.load(Ordering::Acquire);
        let verified = self.session.as_mut().map_or(true, Session::wipe);
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(String::new()));
        self.session.take();
        self.save_failure = None;
        self.unlock_refused = false;
        self.preedit.zeroize();
        self.passphrase.zeroize();
        self.query.zeroize();
        self.screen = Screen::Home;
        self.status = if cancelled_worker {
            "Unlock cancelled. In-flight derivation cleanup completes when its worker returns; no document was exposed."
        } else if verified {
            "Resident text/keys wiped; clipboard cleared. GPU memory and clipboard history are not qualified."
        } else {
            "Key wipe could not be confirmed."
        }
        .into();
    }

    fn clipboard(&mut self, cut: bool, cx: &mut Context<Self>) {
        if !self.composition_ready() {
            return;
        }
        if let Some(session) = &mut self.session {
            match session.selected_text() {
                // `selected_text` hands back a zeroizing buffer, so the copy is cleared when this
                // arm ends even though the clipboard now holds plaintext by design.
                Ok(text) => {
                    if !text.is_empty() {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.to_string()));
                        self.status =
                            "PLAINTEXT EGRESS: selection copied to the system clipboard.".into();
                        if cut {
                            self.apply(Intent::DeleteSelection);
                        }
                    }
                }
                Err(error) => self.status = error.to_string(),
            }
        }
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let physical_key = event.keystroke.key.as_str();
        let mods = event.keystroke.modifiers;
        let command = if cfg!(target_os = "macos") {
            mods.platform
        } else {
            mods.control
        };
        if let Some(action) = self.shortcut_capture.clone() {
            if physical_key == "escape" && !command {
                self.shortcut_capture = None;
                self.shortcut_notice.clear();
            } else if command && mods.shift && physical_key == "escape" {
                self.shortcut_capture = None;
                self.wipe(cx);
            } else if command && !mods.alt && !mods.function {
                let chord = format!("{}{physical_key}", if mods.shift { "shift+" } else { "" });
                match self.shortcuts.assign(&action, &chord) {
                    Ok(()) => {
                        self.shortcut_capture = None;
                        self.shortcut_notice = "Shortcut saved.".into();
                        self.save_preferences();
                    }
                    Err(error) => self.shortcut_notice = error.into(),
                }
            } else {
                self.shortcut_notice = "Use Ctrl/Cmd plus a key, or Escape to cancel.".into();
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        let chord = format!("{}{physical_key}", if mods.shift { "shift+" } else { "" });
        let translated = if command && !mods.alt && !mods.function {
            self.shortcuts.translate(&chord)
        } else if command {
            "unassigned".into()
        } else {
            chord
        };
        // `shifted` is what the *binding* says, not what the keyboard did: a translated
        // chord carries its own Shift prefix. The event's modifiers stay untouched so the
        // selection logic further down keeps reading the key the user actually pressed.
        let (key, shifted) = if command {
            let shifted = translated.starts_with("shift+");
            (
                translated.strip_prefix("shift+").unwrap_or(&translated),
                shifted,
            )
        } else {
            (physical_key, mods.shift)
        };
        if command && key == "," {
            if self.settings_page.is_some() {
                self.close_settings(cx);
            } else {
                self.open_settings(cx);
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if command && shifted && key == "t" {
            self.dark = !self.dark;
            self.save_preferences();
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if command && shifted && key == "escape" {
            self.wipe(cx);
            // A wipe is destructive and must not also be read as an Escape by the document,
            // the composition handler or anything else that bubbles this event.
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if command && key == "j" && self.settings_page.is_none() {
            if self.composition_ready() {
                self.search_open = true;
                self.folder_create = false;
                self.library_filter.clear();
                self.library_selection = 0;
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if key == "escape" && self.home_menu.is_some() {
            self.home_menu = None;
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.search_open || self.folder_create {
            if !self.preedit.is_empty() {
                if command {
                    self.composition_ready();
                    cx.stop_propagation();
                    cx.notify();
                }
                return;
            }
            if command && key == "v" {
                if let Some(item) = cx.read_from_clipboard() {
                    if let Some(mut text) = item.text() {
                        self.commit_text(&text);
                        text.zeroize();
                    }
                }
                cx.stop_propagation();
                cx.notify();
                return;
            }
            match key {
                "escape" => {
                    self.search_open = false;
                    self.folder_create = false;
                    self.library_filter.clear();
                    self.preedit.zeroize();
                }
                "backspace" if self.preedit.is_empty() => {
                    self.library_filter.pop();
                    self.library_selection = 0;
                }
                "up" => self.library_selection = self.library_selection.saturating_sub(1),
                "down" => self.library_selection = self.library_selection.saturating_add(1),
                "enter" if self.preedit.is_empty() => {
                    if self.folder_create {
                        match self.library.create_folder(&self.library_filter) {
                            Ok(()) => {
                                self.folder_create = false;
                                self.library_filter.clear();
                                self.status = "Folder created.".into();
                            }
                            Err(error) => self.status = error.to_string(),
                        }
                    } else {
                        let entries = self.library.visible_documents(
                            &self.library_filter,
                            self.hide_hidden,
                            self.sort_descending,
                        );
                        if let Some(entry) = entries
                            .get(
                                self.library_selection
                                    .min(entries.len().min(20).saturating_sub(1)),
                            )
                            .cloned()
                        {
                            self.search_open = false;
                            self.library_filter.clear();
                            self.open_library_entry(&entry);
                        }
                    }
                }
                _ => {}
            }
            if command || matches!(key, "escape" | "backspace" | "up" | "down" | "enter") {
                cx.stop_propagation();
            }
            cx.notify();
            return;
        }
        if self.settings_page.is_some() {
            if key == "escape" {
                self.close_settings(cx);
            } else if key == "down" {
                self.settings_page = self
                    .settings_page
                    .map(|page| (page + 1).min(settings::page_count().saturating_sub(1)));
            } else if key == "up" {
                self.settings_page = self.settings_page.map(|page| page.saturating_sub(1));
            } else if command && (key == "q" || key == "w") && self.save() {
                window.remove_window();
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self
            .session
            .as_ref()
            .is_some_and(|session| session.activity().is_err())
        {
            self.wipe(cx);
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.pending_unlock.is_some() {
            if key == "escape" {
                self.cancel_unlock();
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if command && (key == "q" || key == "w") {
            if self.save() {
                self.close_settings(cx);
                window.remove_window();
            }
            cx.notify();
            return;
        }
        if !self.preedit.is_empty() {
            if command {
                self.composition_ready();
                cx.stop_propagation();
                cx.notify();
            }
            return;
        }
        if command && (key == "n" || key == "o") {
            self.begin_document(key == "n");
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if form_paste(self.screen, command, key) {
            if let Some(item) = cx.read_from_clipboard() {
                if let Some(mut text) = item.text() {
                    self.commit_text(&text);
                    text.zeroize();
                }
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.screen == Screen::Unlock {
            match key {
                "escape" => {
                    self.preedit.zeroize();
                    self.passphrase.zeroize();
                    self.screen = Screen::Home;
                }
                "tab" => self.editing_path = !self.editing_path,
                "enter" => self.unlock(cx),
                "backspace" => {
                    if self.editing_path {
                        self.path.pop();
                    } else {
                        self.passphrase.pop();
                    }
                }
                _ => {}
            }
        } else if matches!(self.screen, Screen::Find | Screen::Bookmark | Screen::Link) {
            match key {
                "escape" => {
                    self.query.zeroize();
                    self.screen = Screen::Editor;
                }
                "enter" => {
                    if self.screen == Screen::Find {
                        self.find();
                    } else if self.screen == Screen::Link {
                        let target = if self.query.is_empty() {
                            None
                        } else {
                            Some(self.query.to_string())
                        };
                        let accepted = self.try_apply(Intent::SetLink(target));
                        complete_form(&mut self.query, &mut self.screen, accepted);
                    } else if let Some(session) = &mut self.session {
                        let result = session.bookmark(&self.query);
                        let accepted = result.is_ok();
                        self.report(result, "Bookmark added.");
                        complete_form(&mut self.query, &mut self.screen, accepted);
                    }
                }
                "backspace" => {
                    self.query.pop();
                    self.search_index = 0;
                }
                _ => {}
            }
        } else if self.screen == Screen::Editor {
            if command {
                match key {
                    "left" => self.apply(Intent::Move {
                        to: Move::WordLeft,
                        extend: mods.shift,
                    }),
                    "right" => self.apply(Intent::Move {
                        to: Move::WordRight,
                        extend: mods.shift,
                    }),
                    "home" => self.apply(Intent::Move {
                        to: Move::DocumentStart,
                        extend: mods.shift,
                    }),
                    "end" => self.apply(Intent::Move {
                        to: Move::DocumentEnd,
                        extend: mods.shift,
                    }),
                    "backspace" => self.apply(Intent::DeleteWordBefore),
                    "delete" => self.apply(Intent::DeleteWordAfter),
                    "s" => {
                        self.save();
                    }
                    // The binding, not the keyboard, decides: `translate` strips the Shift
                    // prefix of a moved action, so reading `mods.shift` ran Redo for an undo
                    // rebound to `shift+r` and ran Undo for a redo rebound to an unshifted key.
                    "z" => {
                        let intent = if shifted { Intent::Redo } else { Intent::Undo };
                        self.apply(intent)
                    }
                    "y" => self.apply(Intent::Redo),
                    "a" => self.apply(Intent::SelectAll),
                    "b" => self.format(0),
                    "i" => self.format(1),
                    "u" => self.format(2),
                    "c" => self.clipboard(false, cx),
                    "x" => self.clipboard(true, cx),
                    "v" => {
                        if let Some(item) = cx.read_from_clipboard() {
                            if let Some(text) = item.text() {
                                if text.len() <= 1024 * 1024 {
                                    self.apply(Intent::Type(text));
                                } else {
                                    self.status = "Paste exceeds the 1 MiB limit.".into();
                                }
                            }
                        }
                    }
                    "f" => {
                        self.query.zeroize();
                        self.search_index = 0;
                        self.screen = Screen::Find;
                    }
                    "h" => self.show_history = !self.show_history,
                    _ => {}
                }
            } else {
                let movement = match key {
                    "left" => Some(Move::Left),
                    "right" => Some(Move::Right),
                    "up" => Some(Move::Up),
                    "down" => Some(Move::Down),
                    "home" => Some(Move::LineStart),
                    "end" => Some(Move::LineEnd),
                    _ => None,
                };
                // gpui names these `pageup`/`pagedown` on some backends and `page_up`/
                // `page_down` on others, so both spellings reach the one binding. A page is a
                // scroll, not a caret move: the caret stays where it is and the view moves, which
                // is what Page Up/Down mean everywhere else and the only way to read a document
                // without a pointing device. It goes through the same `ScrollBy` the wheel sends,
                // so there is one scroll path, not two.
                let page = match key {
                    "page_up" | "pageup" => Some(-1.),
                    "page_down" | "pagedown" => Some(1.),
                    _ => None,
                };
                if let Some(direction) = page {
                    let height = (f32::from(self.bounds.size.height) - 48.).max(160.);
                    self.apply(Intent::ScrollBy(holonomy_native::fixed(direction * height)));
                } else if let Some(to) = movement {
                    self.apply(Intent::Move {
                        to,
                        extend: mods.shift,
                    });
                    self.apply(Intent::RevealCaret);
                } else {
                    match key {
                        "backspace" => self.apply(Intent::Backspace),
                        "delete" => self.apply(Intent::DeleteForward),
                        "enter" => self.apply(Intent::Type("\n".into())),
                        "tab" => self.apply(Intent::Type("\t".into())),
                        _ => {}
                    }
                    self.apply(Intent::RevealCaret);
                }
            }
        }
        if command
            || matches!(
                key,
                "escape"
                    | "tab"
                    | "enter"
                    | "backspace"
                    | "delete"
                    | "left"
                    | "right"
                    | "up"
                    | "down"
                    | "home"
                    | "end"
                    | "page_up"
                    | "pageup"
                    | "page_down"
                    | "pagedown"
            )
        {
            cx.stop_propagation();
        }
        cx.notify();
    }

    fn commit_text(&mut self, text: &str) {
        if self.settings_page.is_some() {
            return;
        }
        if self.search_open || self.folder_create {
            if self.library_filter.len().saturating_add(text.len()) <= 255 {
                self.library_filter.push_str(text);
                self.library_selection = 0;
            } else {
                self.status = "Search/folder input exceeds 255 bytes.".into();
            }
            return;
        }

        if self.pending_unlock.is_some() {
            return;
        }
        if let Some(session) = &self.session {
            if let Err(error) = session.activity() {
                self.status = error.to_string();
                return;
            }
        }
        match self.screen {
            Screen::Unlock if self.editing_path => {
                if !append_path(&mut self.path, text) {
                    self.status = "Document path exceeds the 4096-byte limit.".into();
                }
            }
            Screen::Unlock => {
                if !self.passphrase.push_str(text) {
                    self.status = "Passphrase input exceeds the 4096-byte limit.".into();
                }
            }
            Screen::Find | Screen::Bookmark | Screen::Link => {
                if !self.query.push_str(text) {
                    self.status = "Search/bookmark input exceeds the 4096-byte limit.".into();
                }
                self.search_index = 0;
            }
            Screen::Editor => {
                if text.len() <= 1024 * 1024 {
                    self.apply(Intent::Type(text.into()));
                    self.apply(Intent::RevealCaret);
                } else {
                    self.status = "Text input exceeds the 1 MiB limit.".into();
                }
            }
            Screen::Home => {}
        }
    }

    fn pointer(&mut self, position: gpui::Point<Pixels>, extend: bool) {
        if !self.composition_ready() {
            return;
        }
        let x = f32::from(position.x - self.bounds.origin.x) - 24.;
        let y = f32::from(position.y - self.bounds.origin.y) - 24.;
        if let Some(session) = &mut self.session {
            let result = session.pointer(x, y, extend);
            self.report(result, "");
        }
    }
}

fn paint_rect(bounds: Bounds<Pixels>, rect: BoxRect, color: u32, window: &mut Window) {
    window.paint_quad(fill(
        Bounds::new(
            point(
                bounds.origin.x + px(24. + rect.x),
                bounds.origin.y + px(24. + rect.y),
            ),
            size(px(rect.width.max(0.)), px(rect.height.max(0.))),
        ),
        rgb(color),
    ));
}

/// The inks a document frame is painted in.
///
/// The frame says which role each glyph has; the window owns the palette. Keeping the mapping here
/// means a theme change (or a future syntax-aware theme) is one table, not a change to the core.
#[derive(Clone, Copy)]
struct Inks {
    body: u32,
    link: u32,
    code: u32,
    marker: u32,
    bar: u32,
    tint: u32,
}

impl Inks {
    fn new(palette: design::Palette) -> Self {
        Self {
            body: palette.ink,
            link: palette.primary,
            code: palette.muted,
            marker: palette.muted,
            bar: palette.border,
            tint: palette.muted_surface,
        }
    }

    fn of(self, ink: Ink) -> u32 {
        match ink {
            Ink::Body => self.body,
            Ink::Link => self.link,
            Ink::Code => self.code,
            Ink::Marker => self.marker,
        }
    }
}

fn paint_frame(bounds: Bounds<Pixels>, frame: VectorFrame, inks: Inks, window: &mut Window) {
    let started = timing_enabled().then(std::time::Instant::now);
    window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
        // Backgrounds first: a code tint must not cover the selection or the glyphs above it.
        for rect in &frame.tints {
            paint_rect(bounds, *rect, inks.tint, window);
        }
        for rect in &frame.selection {
            paint_rect(bounds, *rect, 0x719bb8, window);
        }
        // One path per glyph. Merging the whole frame into a single path was measured on the drill:
        // it painted about three times slower (2.2 ms to 7.0 ms p50) and changed text antialiasing,
        // so the paint stays exactly the geometry the layout produced.
        for glyph in &frame.glyphs {
            let mut builder = PathBuilder::fill();
            for contour in &glyph.contours {
                if let Some((first, rest)) = contour.split_first() {
                    builder.move_to(point(
                        bounds.origin.x + px(24. + first.0),
                        bounds.origin.y + px(24. + first.1),
                    ));
                    for &(x, y) in rest {
                        builder.line_to(point(
                            bounds.origin.x + px(24. + x),
                            bounds.origin.y + px(24. + y),
                        ));
                    }
                    builder.close();
                }
            }
            if let Ok(path) = builder.build() {
                window.paint_path(path, rgb(inks.of(glyph.ink)));
            }
        }
        // Quote bars and rules are structure, drawn behind nothing: no glyph overlaps them.
        for rect in &frame.bars {
            paint_rect(bounds, *rect, inks.bar, window);
        }
        for rect in &frame.decorations {
            paint_rect(bounds, *rect, inks.body, window);
        }
        if let Some(mut caret) = frame.caret {
            caret.width = 1. / window.scale_factor();
            paint_rect(bounds, caret, inks.body, window);
        }
    });
    if let Some(started) = started {
        if let Ok(mut times) = PAINT_MILLIS.lock() {
            if times.len() < 200_000 {
                times.push(started.elapsed().as_secs_f32() * 1_000.);
            }
        }
    }
}

impl Render for NativeHome {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Every frame used to push a title through the window system, which costs an X11 property
        // round trip (and a titlebar repaint) per keystroke. Only talk to the platform on change.
        let title = if self.settings_page.is_some() {
            if self.save_failure.is_some() {
                "Holonomy Settings · SAVE FAILED".to_string()
            } else {
                "Holonomy Settings".to_string()
            }
        } else {
            self.session.as_ref().map_or_else(
                || {
                    if self.pending_unlock.is_some() {
                        format!(
                            "Holonomy Native - Working - {}",
                            if self.dark { "Dark" } else { "Light" }
                        )
                    } else {
                        "Holonomy Native".to_string()
                    }
                },
                |session| {
                    format!(
                        "Holonomy Native — {}{}",
                        session
                            .path()
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy(),
                        if self.save_failure.is_some() {
                            " · SAVE FAILED"
                        } else if session.dirty() {
                            " · unsaved"
                        } else {
                            ""
                        }
                    )
                },
            )
        };
        if title != self.title {
            self.title.clone_from(&title);
            window.set_window_title(&title);
        }
        if self.settings_page.is_some() {
            return settings::render(self, window, cx);
        }
        let palette = design::Palette::new(self.dark);
        let (bg, panel, ink, muted) = (palette.page, palette.page, palette.ink, palette.muted);
        let inks = Inks::new(palette);
        let viewport = window.viewport_size();
        let compact_header = f32::from(viewport.width) < 640.;
        let sidebar_width = design::visible_sidebar_width(
            f32::from(viewport.width),
            self.sidebar_hidden,
            self.sidebar_forced,
        );
        let sidebar_width = if sidebar_width > 0. {
            self.sidebar_custom_width
                .map(|width| design::clamp_sidebar_width(width, f32::from(viewport.width)))
                .unwrap_or(sidebar_width)
        } else {
            0.
        };
        // A `nowrap` label clips instead of eliding in this GPUI build, so rail rows
        // are elided here, where the rail width is known.
        let rail_chars = chrome::rail_char_budget(sidebar_width);
        let body_pad = if compact_header { 16. } else { 32. };
        let toolbar = self.session.as_ref().map(Session::toolbar);
        let mut body = div()
            .id("workspace")
            .flex_1()
            .min_h_0()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_3()
            .px(px(body_pad))
            .py(px(20.));
        match self.screen {
            Screen::Home => {
                body = body.child(home::page(self, f32::from(viewport.width), cx));
            }
            Screen::Unlock => {
                let busy = self.pending_unlock.is_some();
                // The footer carries the full event line; the form only says what to do
                // about it, in the destructive ink, so one failure is not printed twice.
                let refused = !busy && self.unlock_refused;
                let (form_hint, hint_ink) = if busy {
                    (
                        "Deriving your encryption key. Escape cancels.".to_string(),
                        muted,
                    )
                } else if refused {
                    (
                        "Wrong passphrase, or the file has been altered. Try again.".to_string(),
                        palette.destructive,
                    )
                } else {
                    (
                        "Tab to switch fields · Enter to continue".to_string(),
                        muted,
                    )
                };
                // A definite width: auto margins plus percentage fields resolved
                // against the path text, so a long filename used to widen the whole
                // form past the window edge.
                let form_width = design::FORM_WIDTH
                    .min(f32::from(viewport.width) - 2. * body_pad - 8.)
                    .max(240.);
                body = body
                    .w_full()
                    .min_w_0()
                    .justify_center()
                    .child(
                        // A column container centres its children vertically, so the form
                        // needs auto margins to be centred *horizontally* too: without them
                        // it sat against the rail while its own heading text was centred.
                        div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .mx_auto()
                            .gap(px(12.))
                            .child(chrome::mark(44., ink))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .max_w(px(360.))
                                    .text_center()
                                    .gap(px(4.))
                                    .child(div().text_size(px(20.)).line_height(px(26.)).child(
                                        if self.create {
                                            "Make space for a new idea."
                                        } else {
                                            "Welcome back."
                                        },
                                    ))
                                    .child(
                                        div()
                                            .text_size(px(13.))
                                            .line_height(px(19.))
                                            .text_color(rgb(muted))
                                            .child(if self.create {
                                                "Choose a location and a strong passphrase."
                                            } else {
                                                "Your document stays private. Unlock it to begin."
                                            }),
                                    ),
                            )
                            .child(ui::badge("Encrypted · Local only", palette)),
                    )
                    .child(
                        // One definite column for the fields and their actions: labels,
                        // inputs, buttons and the hint all share the same left and right
                        // edge, whatever the path text happens to be.
                        div()
                            .w(px(form_width))
                            .min_w_0()
                            .mx_auto()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .mt(px(8.))
                                    .child(ui::label("Document location", palette)),
                            )
                            .child(
                                field(
                                    "path",
                                    if self.path.is_empty() {
                                        "/home/you/Documents/notes.wavefunction".into()
                                    } else {
                                        self.path.clone()
                                    },
                                    self.path.is_empty(),
                                    self.editing_path && !busy,
                                    palette,
                                )
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        if this.composition_ready() {
                                            this.editing_path = true;
                                        }
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(div().mt(px(8.)).child(ui::label(
                                "Passphrase  ·  never leaves this device",
                                palette,
                            )))
                            .child(
                                field(
                                    "passphrase",
                                    if self.passphrase.is_empty() {
                                        "Enter your passphrase".into()
                                    } else {
                                        "•".repeat(self.passphrase.chars().count().min(64))
                                    },
                                    self.passphrase.is_empty(),
                                    !self.editing_path && !busy,
                                    palette,
                                )
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        if this.composition_ready() {
                                            this.editing_path = false;
                                        }
                                        cx.notify();
                                    },
                                )),
                            )
                            // Both actions sit together on the right: `Cancel` is an
                            // outline button at the primary's height, not a bare word
                            // floating at the far left of the row.
                            .child(
                                div()
                                    .flex()
                                    .justify_end()
                                    .items_center()
                                    .gap_2()
                                    .mt_2()
                                    .child(ui::outline("cancel", "Cancel", palette).on_click(
                                        cx.listener(|this, _, _, cx| {
                                            this.cancel_unlock();
                                            cx.notify();
                                        }),
                                    ))
                                    .child(
                                        ui::primary(
                                            "unlock",
                                            if busy {
                                                "Working securely…"
                                            } else if self.create {
                                                "Create document"
                                            } else {
                                                "Unlock document"
                                            },
                                            palette,
                                        )
                                        .on_click(
                                            cx.listener(|this, _, _, cx| {
                                                this.unlock(cx);
                                                cx.notify();
                                            }),
                                        ),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .line_height(px(16.))
                                    .text_color(rgb(hint_ink))
                                    .child(form_hint),
                            ),
                    );
            }
            Screen::Editor | Screen::Find | Screen::Bookmark | Screen::Link => {
                let title = self
                    .session
                    .as_ref()
                    .map(|s| {
                        format!(
                            "{}{}{}",
                            s.path().file_name().unwrap_or_default().to_string_lossy(),
                            if s.dirty() { " · unsaved" } else { "" },
                            if s.in_history() {
                                " · READ ONLY HISTORY"
                            } else {
                                ""
                            }
                        )
                    })
                    .unwrap_or_default();
                body = body
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(px(16.))
                                    .line_height(px(24.))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .child(title),
                            )
                            .child(ui::badge("Encrypted · Local only", palette)),
                    )
                    .child(
                        ui::toolbar(palette)
                            .w_full()
                            .gap(px(2.))
                            .child(button("home", "Home").on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.home();
                                    cx.notify();
                                },
                            )))
                            .child(
                                ui::primary_sm("save", "Save", palette).on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.save();
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(button("undo", "↶ Undo").on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.apply(Intent::Undo);
                                    cx.notify();
                                },
                            )))
                            .child(button("redo", "↷ Redo").on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.apply(Intent::Redo);
                                    cx.notify();
                                },
                            )))
                            .child(ui::toolbar_rule(palette))
                            .child(
                                button("typography-menu", typography_label(toolbar.as_ref()))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.show_typography = !this.show_typography;
                                        cx.notify();
                                    })),
                            )
                            .child(button("size-down", "−").on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.resize_text(-100);
                                    cx.notify();
                                },
                            )))
                            .child(
                                div()
                                    .px_2()
                                    .text_size(px(12.))
                                    .child(text_size_label(toolbar.as_ref())),
                            )
                            .child(button("size-up", "+").on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.resize_text(100);
                                    cx.notify();
                                },
                            )))
                            .child(ui::toolbar_rule(palette))
                            .child(
                                ui::toggle_chip(
                                    "bold",
                                    style_label("B", toolbar.as_ref().map(|t| &t.bold)),
                                    toolbar
                                        .as_ref()
                                        .is_some_and(|t| matches!(t.bold, TriState::Uniform(true))),
                                    palette,
                                )
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.format(0);
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(
                                ui::toggle_chip(
                                    "italic",
                                    style_label("I", toolbar.as_ref().map(|t| &t.italic)),
                                    toolbar.as_ref().is_some_and(|t| {
                                        matches!(t.italic, TriState::Uniform(true))
                                    }),
                                    palette,
                                )
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.format(1);
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(
                                ui::toggle_chip(
                                    "underline",
                                    style_label("U", toolbar.as_ref().map(|t| &t.underline)),
                                    toolbar.as_ref().is_some_and(|t| {
                                        matches!(t.underline, TriState::Uniform(true))
                                    }),
                                    palette,
                                )
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.format(2);
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(
                                button(
                                    "format-toggle",
                                    if self.show_formatting {
                                        "Less formatting"
                                    } else {
                                        "Formatting"
                                    },
                                )
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.show_formatting = !this.show_formatting;
                                        this.save_preferences();
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(ui::toolbar_rule(palette))
                            .child(button("link", "Link").on_click(cx.listener(
                                |this, _, _, cx| {
                                    if this.composition_ready() {
                                        this.query.zeroize();
                                        this.screen = Screen::Link;
                                    }
                                    cx.notify();
                                },
                            )))
                            .child(button("find", "Find").on_click(cx.listener(
                                |this, _, _, cx| {
                                    if !this.composition_ready() {
                                        cx.notify();
                                        return;
                                    }
                                    this.screen = Screen::Find;
                                    this.query.zeroize();
                                    this.search_index = 0;
                                    cx.notify();
                                },
                            ))),
                    );
                if self.show_typography {
                    let mut chooser = ui::popover(palette).flex().flex_wrap().gap_2().p(px(12.));
                    for (id, label, family) in [
                        ("font-sans", "Sans serif", FontFamily::Sans),
                        ("font-serif", "Serif", FontFamily::Serif),
                        ("font-mono", "Monospace", FontFamily::Mono),
                    ] {
                        chooser = chooser.child(button(id, label).on_click(cx.listener(
                            move |this, _, _, cx| {
                                let mut patch = StylePatch::new();
                                patch.family = Some(family);
                                this.apply(Intent::Format(patch));
                                cx.notify();
                            },
                        )));
                    }
                    for (index, (_, label, patch)) in
                        formatting_presets().into_iter().take(3).enumerate()
                    {
                        chooser = chooser.child(
                            div()
                                .id(("typography-heading", index))
                                .child(button("choose-heading", label))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.apply(Intent::Format(patch.clone()));
                                    cx.notify();
                                })),
                        );
                    }
                    body = body.child(chooser);
                }
                let mut formatting = ui::toolbar(palette).w_full();
                for (id, label, kind) in [("strike", "Strike", 3), ("code-span", "Code", 4)] {
                    formatting = formatting.child(button(id, label).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.format(kind);
                            cx.notify();
                        },
                    )));
                }
                for (id, label, patch) in formatting_presets() {
                    formatting = formatting.child(button(id, label).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.apply(Intent::Format(patch.clone()));
                            cx.notify();
                        },
                    )));
                }
                formatting = formatting
                    .child(
                        button("history", "History").on_click(cx.listener(|this, _, _, cx| {
                            if !this.composition_ready() {
                                cx.notify();
                                return;
                            }
                            this.show_history = !this.show_history;
                            cx.notify();
                        })),
                    )
                    .child(button("bookmark", "Bookmark").on_click(cx.listener(
                        |this, _, _, cx| {
                            if !this.composition_ready() {
                                cx.notify();
                                return;
                            }
                            this.query.zeroize();
                            this.screen = Screen::Bookmark;
                            cx.notify();
                        },
                    )))
                    .child(
                        button("verify", "Verify").on_click(cx.listener(|this, _, _, cx| {
                            if let Some(s) = &this.session {
                                let result = s.verify();
                                this.report(result, "World-line authenticated.");
                            }
                            cx.notify();
                        })),
                    );
                if self.show_formatting {
                    body = body.child(formatting);
                }
                if self.screen != Screen::Editor {
                    body = body.child(format!(
                        "{} · Enter confirms · Escape cancels",
                        if self.screen == Screen::Find {
                            "Find"
                        } else if self.screen == Screen::Link {
                            "Link URL (empty removes link)"
                        } else {
                            "Bookmark name"
                        }
                    ));
                    let entity = cx.entity();
                    body = body.child(
                        canvas(
                            move |bounds, window, cx| {
                                entity.update(cx, |this, _| {
                                    holonomy_native::vector_text(
                                        &this.fonts,
                                        &this.query,
                                        f32::from(bounds.size.width) - 48.,
                                        window.scale_factor(),
                                    )
                                    .unwrap_or_default()
                                })
                            },
                            move |bounds, frame, window, _| {
                                paint_frame(bounds, frame, inks, window)
                            },
                        )
                        .w_full()
                        .h(px(72.)),
                    );
                }
                if self.show_history {
                    let mut history = div().flex().flex_wrap().gap_2().child(
                        button("current", "Current document").on_click(cx.listener(
                            |this, _, _, cx| {
                                if !this.composition_ready() {
                                    cx.notify();
                                    return;
                                }
                                if let Some(s) = &mut this.session {
                                    s.show_current();
                                }
                                cx.notify();
                            },
                        )),
                    );
                    if let Some(session) = &self.session {
                        for sequence in session.witnesses().into_iter().rev().take(30) {
                            history = history.child(
                                div()
                                    .id(("witness", sequence))
                                    .cursor_pointer()
                                    .p_2()
                                    .child(format!("Witness {sequence}"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if !this.composition_ready() {
                                            cx.notify();
                                            return;
                                        }
                                        if let Some(s) = &mut this.session {
                                            let result = s.show_witness(sequence);
                                            this.report(result, "Read-only checkpoint.");
                                        }
                                        cx.notify();
                                    })),
                            );
                        }
                    }
                    body = body.child(history);
                }
                let entity = cx.entity();
                let drawing = canvas(
                    move |bounds, window, cx| {
                        entity.update(cx, |this, _| {
                            this.bounds = bounds;
                            let started = std::time::Instant::now();
                            let Some(session) = &mut this.session else {
                                return VectorFrame::default();
                            };
                            session.resize(
                                f32::from(bounds.size.width) - 48.,
                                f32::from(bounds.size.height) - 48.,
                            );
                            let frame = match session.frame(window.scale_factor()) {
                                Ok(frame) => frame,
                                Err(error) => {
                                    this.status = error.to_string();
                                    VectorFrame::default()
                                }
                            };
                            if timing_enabled() {
                                this.frame_millis
                                    .push(started.elapsed().as_secs_f32() * 1_000.);
                            }
                            frame
                        })
                    },
                    move |bounds, frame, window, _| paint_frame(bounds, frame, inks, window),
                )
                .size_full();
                body = body.child(
                    div()
                        .id("document")
                        .flex_1()
                        .min_h_0()
                        .overflow_hidden()
                        .rounded(px(design::R_CARD))
                        .shadow(design::shadow::frame(palette.dark))
                        .bg(rgb(panel))
                        .w_full()
                        .max_w(px(design::DOCUMENT_WIDTH))
                        .mx_auto()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                                this.focus.focus(window);
                                this.dragging = true;
                                this.pointer(event.position, event.modifiers.shift);
                                cx.notify();
                            }),
                        )
                        .on_mouse_up(
                            MouseButton::Left,
                            cx.listener(|this, _, _, _| {
                                this.dragging = false;
                            }),
                        )
                        .on_mouse_move(cx.listener(|this, event: &gpui::MouseMoveEvent, _, cx| {
                            if this.dragging && event.dragging() {
                                this.pointer(event.position, true);
                                cx.notify();
                            }
                        }))
                        .on_scroll_wheel(cx.listener(
                            |this, event: &gpui::ScrollWheelEvent, _, cx| {
                                let delta = event.delta.pixel_delta(px(24.));
                                this.apply(Intent::ScrollBy(holonomy_native::fixed(-f32::from(
                                    delta.y,
                                ))));
                                cx.notify();
                            },
                        ))
                        .child(drawing),
                );
            }
        }
        if !self.preedit.is_empty() {
            let entity = cx.entity();
            body = body.child(
                canvas(
                    move |bounds, window, cx| {
                        entity.update(cx, |this, _| {
                            holonomy_native::vector_text(
                                &this.fonts,
                                if this.screen == Screen::Unlock && !this.editing_path {
                                    "••••"
                                } else {
                                    &this.preedit
                                },
                                f32::from(bounds.size.width) - 48.,
                                window.scale_factor(),
                            )
                            .unwrap_or_default()
                        })
                    },
                    move |bounds, frame, window, _| paint_frame(bounds, frame, inks, window),
                )
                .h(px(64.))
                .w_full(),
            );
        }
        if matches!(self.screen, Screen::Home | Screen::Unlock) {
            // A scroll viewport and a natural-height content column must be separate. Making
            // the constrained flex column itself scrollable lets wrapped text shrink/overlap.
            body = body
                .flex_none()
                .min_h(px((f32::from(viewport.height) - 82.).max(0.)));
            if f32::from(viewport.height) < 640. {
                body = body.justify_start();
            }
            body = div()
                .id("page-scroll")
                .flex_1()
                .min_h_0()
                .min_w_0()
                .overflow_y_scroll()
                .child(body);
        }
        let input_entity = cx.entity();
        let focus = self.focus.clone();
        let input = canvas(
            |_, _, _| (),
            move |bounds, _, window, cx| {
                window.handle_input(
                    &focus,
                    gpui::ElementInputHandler::new(bounds, input_entity),
                    cx,
                );
            },
        )
        .absolute()
        .size_full();
        let mut shell = div()
            .size_full()
            .flex()
            .bg(rgb(bg))
            .text_color(rgb(ink))
            .text_size(px(14.))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| {
                    if this.resizing_sidebar {
                        this.save_preferences();
                    }
                    this.resizing_sidebar = false;
                }),
            )
            .on_mouse_move(
                cx.listener(|this, event: &gpui::MouseMoveEvent, window, cx| {
                    if this.resizing_sidebar && event.dragging() {
                        this.sidebar_custom_width = Some(design::clamp_sidebar_width(
                            f32::from(event.position.x),
                            f32::from(window.viewport_size().width),
                        ));
                        cx.notify();
                    } else if !event.dragging() && this.resizing_sidebar {
                        this.save_preferences();
                        this.resizing_sidebar = false;
                    }
                }),
            )
            .child(input);
        let mut library_list = div()
            .id("library-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_1();
        // One listing per frame: the rail used to clone, lower-case and sort the whole library
        // twice — once to draw it and once to decide whether it was empty.
        let rail_documents =
            self.library
                .visible_documents("", self.hide_hidden, self.sort_descending);
        for (index, entry) in rail_documents.iter().enumerate() {
            let entry = entry.clone();
            let selected = self
                .session
                .as_ref()
                .is_some_and(|s| library::same_document(s.path(), &entry.path));
            let label = entry
                .path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            library_list = library_list.child(
                ui::nav_row(
                    ("library-entry", index),
                    chrome::icon(
                        if entry.directory {
                            chrome::icons::FOLDER
                        } else {
                            chrome::icons::FILE_TEXT
                        },
                        if selected { palette.ink } else { muted },
                    ),
                    chrome::elide(&label, rail_chars),
                    selected,
                    palette,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.open_library_entry(&entry);
                    cx.notify();
                })),
            );
        }
        if rail_documents.is_empty() {
            library_list = library_list.child(
                div()
                    .px(px(8.))
                    .py(px(10.))
                    .text_size(px(12.))
                    .line_height(px(17.))
                    .text_color(rgb(muted))
                    .child("No .wavefunction documents here."),
            );
        }
        if sidebar_width > 0. {
            shell = shell.child(
                div()
                    .w(px(sidebar_width))
                    .h_full()
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .bg(rgb(palette.rail))
                    .px(px(design::shell::RAIL_PAD))
                    .py(px(10.))
                    .gap(px(2.))
                    // The rail header is the app lockup and nothing else. The rail
                    // toggle belongs to the chrome band (one control, one place) and
                    // `New document` to the action group beside it; repeating either
                    // here is what made the top row read as two of everything.
                    .child(
                        div()
                            .h(px(32.))
                            .mb(px(8.))
                            .px(px(2.))
                            .flex()
                            .items_center()
                            .child(chrome::brand(18., self.dark)),
                    )
                    .child(
                        ui::nav_row(
                            "rail-home",
                            chrome::icon(chrome::icons::FOLDER, palette.ink),
                            chrome::elide(
                                &self
                                    .library
                                    .folder
                                    .file_name()
                                    .unwrap_or_default()
                                    .to_string_lossy(),
                                rail_chars,
                            ),
                            true,
                            palette,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            if this.session.is_some() {
                                this.home();
                            } else {
                                this.cancel_unlock();
                            }
                            cx.notify();
                        })),
                    )
                    .child(
                        div()
                            .h(px(24.))
                            .mt(px(8.))
                            .px(px(4.))
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(ui::section_label("Documents", palette))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(2.))
                                    .child(
                                        ui::icon_button("library-up", 24.)
                                            .child(chrome::icon(chrome::icons::ARROW_UP, muted))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if let Some(parent) = this
                                                    .library
                                                    .folder
                                                    .parent()
                                                    .map(Path::to_path_buf)
                                                {
                                                    this.library.navigate(&parent);
                                                }
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        ui::icon_button("library-refresh", 24.)
                                            .child(chrome::icon(chrome::icons::REFRESH_CW, muted))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.library.refresh();
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    )
                    .child(library_list)
                    .child(
                        div()
                            .px(px(4.))
                            .py(px(4.))
                            .text_size(px(11.))
                            .line_height(px(15.))
                            .text_color(rgb(muted))
                            .child(self.library.notice.clone()),
                    )
                    .child(
                        ui::nav_row(
                            "rail-settings",
                            chrome::icon(chrome::icons::SLIDERS, muted),
                            "Settings",
                            false,
                            palette,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.open_settings(cx);
                            cx.notify();
                        })),
                    ),
            );
        }
        if sidebar_width > 0. {
            shell = shell.child(
                div()
                    .id("sidebar-resize")
                    .w(px(4.))
                    .h_full()
                    .flex_shrink_0()
                    .cursor(gpui::CursorStyle::ResizeLeftRight)
                    .hover(|style| style.bg(gpui::rgba(0x88888830)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.resizing_sidebar = true;
                            cx.stop_propagation();
                        }),
                    ),
            );
        }
        let workspace = shell.child(
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .flex_col()
                .bg(rgb(palette.page))
                .shadow(design::shadow::plane(palette.dark))
                .child(
                    // The chrome band carries controls only — the rail toggle, the
                    // surface actions and the window trio. Whatever is on screen is
                    // named once, by the page below: no breadcrumb, no second app
                    // mark and no document title repeated inside one 40 pt row.
                    div()
                        .h(px(design::shell::HEADER_H))
                        .flex_shrink_0()
                        .px(px(if compact_header { 8. } else { 12. }))
                        .flex()
                        .items_center()
                        .gap_2()
                        .when(compact_header, |header| header.gap_1())
                        .border_b_1()
                        .border_color(palette.hairline())
                        .child(
                            ui::icon_button("toggle-sidebar", 28.)
                                .child(chrome::icon(chrome::icons::PANEL_LEFT, ink))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    if design::sidebar_width(f32::from(
                                        window.viewport_size().width,
                                    )) == 0.
                                    {
                                        this.sidebar_forced = !this.sidebar_forced;
                                        this.sidebar_hidden = false;
                                    } else {
                                        this.sidebar_hidden = !this.sidebar_hidden;
                                        this.sidebar_forced = false;
                                    }
                                    this.save_preferences();
                                    cx.notify();
                                })),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .h_full()
                                .on_mouse_down(MouseButton::Left, |_, window, _| {
                                    window.start_window_move()
                                }),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .when(compact_header, |actions| actions.gap_1())
                                .child(
                                    ui::icon_button("header-new", 28.)
                                        .child(chrome::icon(chrome::icons::PLUS, ink))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.home_menu =
                                                if this.home_menu == Some(home::Menu::New) {
                                                    None
                                                } else {
                                                    Some(home::Menu::New)
                                                };
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    ui::icon_button("header-view", 28.)
                                        .child(chrome::icon(chrome::icons::GRID, ink))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.home_menu =
                                                if this.home_menu == Some(home::Menu::View) {
                                                    None
                                                } else {
                                                    Some(home::Menu::View)
                                                };
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    ui::icon_button("header-search", 28.)
                                        .child(chrome::icon(chrome::icons::SEARCH, ink))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if this.composition_ready() {
                                                this.search_open = true;
                                                this.folder_create = false;
                                                this.library_filter.clear();
                                                this.library_selection = 0;
                                            }
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    ui::icon_button("header-more", 28.)
                                        .child(chrome::icon(chrome::icons::ELLIPSIS, ink))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.home_menu =
                                                if this.home_menu == Some(home::Menu::More) {
                                                    None
                                                } else {
                                                    Some(home::Menu::More)
                                                };
                                            cx.notify();
                                        })),
                                ),
                        )
                        .child(chrome::controls(ink, window, cx)),
                )
                .child(body)
                .child(chrome::status_bar(
                    if let Some(error) = &self.save_failure {
                        format!("SAVE FAILED: {error} · {}", self.status)
                    } else {
                        self.status.clone()
                    },
                    format!("{:.2}× · Local workspace", window.scale_factor()),
                    compact_header,
                    self.dark,
                )),
        );
        div()
            .relative()
            .size_full()
            .text_color(rgb(ink))
            .text_size(px(14.))
            .child(workspace)
            .children(home::overlay(self, f32::from(viewport.width), cx))
            .into_any_element()
    }
}

// Keep IME preedit separate from the encrypted editor until the platform commits it. This
// avoids turning each composition update into an undoable/persisted edit. The context deliberately
// excludes surrounding document/passphrase text; reconversion outside the marked range is refused.
impl gpui::EntityInputHandler for NativeHome {
    fn text_for_range(
        &mut self,
        range: std::ops::Range<usize>,
        adjusted: &mut Option<std::ops::Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        if self.screen == Screen::Unlock && !self.editing_path {
            return None;
        }
        let bytes = holonomy_native::utf16_range_bytes(&self.preedit, range.clone())?;
        *adjusted = Some(range);
        Some(self.preedit[bytes].to_string())
    }
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<gpui::UTF16Selection> {
        if self.settings_page.is_some()
            || (self.screen == Screen::Home && !self.search_open && !self.folder_create)
        {
            return None;
        }
        let end = self.preedit.encode_utf16().count();
        Some(gpui::UTF16Selection {
            range: end..end,
            reversed: false,
        })
    }
    fn marked_text_range(
        &self,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<std::ops::Range<usize>> {
        if self.preedit.is_empty() {
            None
        } else {
            Some(0..self.preedit.encode_utf16().count())
        }
    }
    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let text = std::mem::take(&mut self.preedit);
        if !text.is_empty() {
            self.commit_text(&text);
        }
        cx.notify();
    }
    fn replace_text_in_range(
        &mut self,
        range: Option<std::ops::Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pending_unlock.is_some() || self.settings_page.is_some() {
            return;
        }
        let range = range.unwrap_or(0..self.preedit.encode_utf16().count());
        if !self.preedit.replace_utf16(range, text) {
            self.status =
                "Input range is unsupported or exceeds the 4096-byte composition limit.".into();
            cx.notify();
            return;
        }
        let committed = std::mem::take(&mut self.preedit);
        self.commit_text(&committed);
        cx.notify();
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<std::ops::Range<usize>>,
        text: &str,
        _: Option<std::ops::Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pending_unlock.is_some() || self.settings_page.is_some() {
            return;
        }
        let range = range.unwrap_or(0..self.preedit.encode_utf16().count());
        if !self.preedit.replace_utf16(range, text) {
            self.status = "Composition range is unsupported or exceeds the 4096-byte limit.".into();
        }
        cx.notify();
    }
    fn bounds_for_range(
        &mut self,
        _: std::ops::Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        if let Some(session) = &mut self.session {
            if let Some(caret) = session.frame(1.).ok()?.caret {
                return Some(Bounds::new(
                    point(
                        self.bounds.origin.x + px(24. + caret.x),
                        self.bounds.origin.y + px(24. + caret.y),
                    ),
                    size(px(1.), px(caret.height)),
                ));
            }
        }
        Some(bounds)
    }
    fn character_index_for_point(
        &mut self,
        _: gpui::Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

fn main() {
    // Publishing the window icon waits for the window the UI thread is about to create, so
    // it starts first and never blocks startup.
    holonomy_native::window_icon::install();
    Application::new()
        .with_assets(chrome::Icons)
        .run(|cx: &mut App| {
            let bounds = Bounds::centered(None, size(px(1100.), px(800.)), cx);
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    // `WM_CLASS`: what a shell matches against `holonomy.desktop` for the
                    // icon and for grouping. Without it the window is class-less.
                    app_id: Some(holonomy_native::window_icon::APP_ID.into()),
                    ..Default::default()
                },
                |window, cx| {
                    let entity = cx.new(NativeHome::new);
                    entity.read(cx).focus.focus(window);
                    let weak = entity.downgrade();
                    window.on_window_should_close(cx, move |_, cx| {
                        weak.update(cx, |this, cx| {
                            let saved = this.save();
                            if saved {
                                this.close_settings(cx);
                            }
                            cx.notify();
                            saved
                        })
                        .unwrap_or(false)
                    });
                    entity
                },
            )
            .expect("could not open the native frontend");
            cx.on_window_closed(|cx| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            cx.activate(true);
        });
}

// Refused transactions retain the input and form so the user can correct/retry.
fn complete_form(query: &mut SecretInput, screen: &mut Screen, accepted: bool) {
    if accepted {
        query.zeroize();
        *screen = Screen::Editor;
    }
}

fn adjust_text_size(size: u32, delta: i32) -> u32 {
    (i64::from(size) + i64::from(delta)).clamp(500, 3000) as u32
}

fn text_size_label(toolbar: Option<&holonomy_text::ToolbarState>) -> String {
    match toolbar.map(|t| &t.size_milli) {
        Some(TriState::Uniform(size)) => format!("{}%", size / 10),
        _ => "Mixed".into(),
    }
}

fn typography_label(toolbar: Option<&holonomy_text::ToolbarState>) -> &'static str {
    match toolbar.map(|t| &t.family) {
        Some(TriState::Uniform(FontFamily::Sans)) => "Sans serif / Style",
        Some(TriState::Uniform(FontFamily::Serif)) => "Serif / Style",
        Some(TriState::Uniform(FontFamily::Mono)) => "Monospace / Style",
        _ => "Mixed / Style",
    }
}

// Mixed selections must not look uniformly enabled. The dot communicates mixed state
// without copying selected document text into the framework text cache.
fn style_label(label: &str, state: Option<&TriState<bool>>) -> String {
    match state {
        Some(TriState::Mixed) => format!("{label} ·"),
        _ => label.into(),
    }
}

// Every visible format control maps to an undoable engine patch, not Markdown insertion.
fn formatting_presets() -> Vec<(&'static str, &'static str, StylePatch)> {
    let mut result = Vec::new();
    for (id, label, heading) in [
        ("body-text", "Text", Heading::None),
        ("heading-1", "H1", Heading::H1),
        ("heading-2", "H2", Heading::H2),
    ] {
        let mut patch = StylePatch::new();
        patch.heading = Some(heading);
        result.push((id, label, patch));
    }
    for (id, label, alignment) in [
        ("align-start", "Left", Alignment::Start),
        ("align-center", "Center", Alignment::Center),
        ("align-end", "Right", Alignment::End),
    ] {
        let mut patch = StylePatch::new();
        patch.alignment = Some(alignment);
        result.push((id, label, patch));
    }
    let mut bullet = StylePatch::new();
    bullet.list = Some(ListKind::Bullet { depth: 1 });
    result.push(("bullet-list", "• List", bullet));
    let mut ordered = StylePatch::new();
    ordered.list = Some(ListKind::Ordered { depth: 1, start: 1 });
    result.push(("ordered-list", "1. List", ordered));
    let mut quote = StylePatch::new();
    quote.blockquote = Some(1);
    result.push(("quote", "Quote", quote));
    let mut plain = StylePatch::new();
    plain.list = Some(ListKind::None);
    result.push(("no-list", "No list", plain));
    result.push(("clear-format", "Clear format", StylePatch::clear_all()));
    result
}

// Forms do not inherit the document editor's clipboard shortcuts. Route paste explicitly
// through their bounded input path, never as a document edit or a partial field insertion.
fn form_paste(screen: Screen, command: bool, key: &str) -> bool {
    command
        && key == "v"
        && matches!(
            screen,
            Screen::Unlock | Screen::Find | Screen::Bookmark | Screen::Link
        )
}

fn append_path(path: &mut String, text: &str) -> bool {
    if path.len().saturating_add(text.len()) > 4096 {
        return false;
    }
    path.push_str(text);
    true
}

// Saving cannot silently drop text that still belongs to the platform's composition. Refuse
// until the IME commits/cancels rather than guessing at a commit and later inserting it twice.
fn composition_ready(preedit: &SecretInput, status: &mut String) -> bool {
    match ensure_no_composition(preedit) {
        Ok(()) => true,
        Err(error) => {
            *status = error.to_string();
            false
        }
    }
}

fn ensure_no_composition(preedit: &SecretInput) -> holonomy_native::Result<()> {
    if preedit.is_empty() {
        Ok(())
    } else {
        Err("Finish or cancel the current text composition before continuing.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn refused_link_and_bookmark_keep_input_until_success_or_cancel() {
        for initial in [Screen::Link, Screen::Bookmark] {
            let mut query = SecretInput::default();
            assert!(query.push_str("keep this input"));
            let mut screen = initial;
            complete_form(&mut query, &mut screen, false);
            assert!(screen == initial);
            assert_eq!(&*query, "keep this input");
            complete_form(&mut query, &mut screen, true);
            assert!(screen == Screen::Editor);
            assert!(query.is_empty());
        }
    }

    #[test]
    fn toolbar_size_steps_are_bounded_and_do_not_overflow() {
        assert_eq!(adjust_text_size(1000, 100), 1100);
        assert_eq!(adjust_text_size(500, -100), 500);
        assert_eq!(adjust_text_size(3000, 100), 3000);
        assert_eq!(adjust_text_size(u32::MAX, i32::MAX), 3000);
    }

    #[test]
    fn mixed_style_label_does_not_claim_uniform_formatting() {
        assert_eq!(style_label("B", Some(&TriState::Mixed)), "B ·");
        assert_eq!(style_label("B", Some(&TriState::Uniform(true))), "B");
        assert_eq!(style_label("B", None), "B");
    }

    #[test]
    fn toolbar_presets_have_unique_ids_and_clear_is_a_real_reset() {
        let presets = formatting_presets();
        let ids: std::collections::HashSet<_> = presets.iter().map(|(id, _, _)| *id).collect();
        assert_eq!(ids.len(), presets.len());
        assert!(presets
            .iter()
            .all(|(_, label, patch)| !label.is_empty() && *patch != StylePatch::new()));
        assert_eq!(presets.last().unwrap().2, StylePatch::clear_all());
    }

    #[test]
    fn form_paste_is_routed_only_to_active_fields() {
        for screen in [Screen::Unlock, Screen::Find, Screen::Bookmark, Screen::Link] {
            assert!(form_paste(screen, true, "v"));
            assert!(!form_paste(screen, false, "v"));
            assert!(!form_paste(screen, true, "c"));
        }
        assert!(!form_paste(Screen::Home, true, "v"));
        assert!(!form_paste(Screen::Editor, true, "v"));
    }

    #[test]
    fn path_paste_is_atomic_and_utf8_byte_bounded() {
        let mut path = "x".repeat(4094);
        assert!(append_path(&mut path, "é"));
        assert_eq!(path.len(), 4096);
        assert!(!append_path(&mut path, "x"));
        assert_eq!(path.len(), 4096);
        let mut original = "notes.wavefunction".to_string();
        assert!(!append_path(&mut original, &"x".repeat(4096)));
        assert_eq!(original, "notes.wavefunction");
    }

    #[test]
    fn unlock_worker_guard_releases_single_flight_gate_on_drop() {
        let active = Arc::new(AtomicBool::new(true));
        let guard = UnlockWorker(Arc::clone(&active));
        assert!(active.load(Ordering::Acquire));
        drop(guard);
        assert!(!active.load(Ordering::Acquire));
    }

    #[test]
    fn composition_transition_guard_preserves_pending_text_and_reports_refusal() {
        let mut input = SecretInput::default();
        input.push_str("किताब");
        let mut status = String::new();
        assert!(!composition_ready(&input, &mut status));
        assert!(!status.is_empty());
        assert_eq!(&*input, "किताब");
        input.zeroize();
        assert!(composition_ready(&input, &mut status));
    }

    #[test]
    fn pending_composition_refuses_save_without_consuming_text() {
        let mut input = SecretInput::default();
        input.push_str("किताब");
        assert!(ensure_no_composition(&input).is_err());
        assert_eq!(&*input, "किताब");
        input.zeroize();
        assert!(ensure_no_composition(&input).is_ok());
    }
}
