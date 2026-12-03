# GPUI desktop — experimental build

The desktop launchers now select this frontend by default. **This is not a
production-qualified release.** GPUI draws
window chrome; document text is shaped by Holonomy and painted as vector glyph
outlines at the monitor's device scale. No finished logical framebuffer is enlarged,
and document strings are not passed into GPUI's text layout cache.

```sh
cargo run --locked -p holonomy-native --features native-ui -- /absolute/document.wavefunction
```

Omit the path for Home. Choose New or Open, enter a path, Tab/click to the masked
passphrase field, then Enter. Creation refuses existing files; an open failure
never falls back to creation. Development builds are unsigned, not installers.
The Native UI preview workflow publishes platform binaries as run artifacts.

## Implemented

- Encrypted create/open using the existing store, bounded residency and document engine.
- Native vector document rendering; logical paint/hit-test geometry is shared with the core.
- Rich text is painted as rich text: headings at their own sizes and weights, bold/italic from the
  shaped outlines, underline/strikethrough as decoration lines, inline code spans on a tinted
  ground, links in the accent ink, list markers (`•`/`◦`/`▪` and `N.`) in the paragraph's gutter,
  blockquote bars and horizontal rules as vertical furniture. A frame names the *role* of each
  glyph (`Ink`) and the window paints it from its own palette, so themes never reach the core.
- Native text-input callbacks and bounded, zeroizing IME preedit. Document composition is
  committed as one text insertion rather than persisting each intermediate candidate.
- Keyboard editing, mouse selection, drag, scroll, undo/redo, select-all and basic formatting.
- Save and save-before-close/Home; a save refusal keeps the session open and displays a
  persistent SAVE FAILED warning until a successful save or explicit wipe. See
  `docs/LINUX-SAVE-RECOVERY.md` for recovery and plaintext-egress cautions. Uncommitted IME
  composition blocks unlock/create/save/close until the platform commits or cancels it.
- Streaming Find, read-only witness previews, bookmark creation and integrity verification.
- Explicit bounded clipboard copy/cut/paste with plaintext-egress disclosure.
- Cooperative canary-verified resident-buffer/key wipe and clipboard clearing; **not** a
  GPU-erasure guarantee. Optional `HOLONOMY_DEADMAN_MS` enables the existing latched dead-man
  watcher; an explicitly configured invalid/zero timeout is refused rather than disabling it.
  A foreground poll observes a trip without repainting while idle; reads/saves after a
  latched trip are refused until the wipe completes.
- Fixed-capacity secret input buffers; deleted graphemes and dropped glyph contour buffers
  are zeroized. Search/bookmark input is painted through the same vector path.

## Qualification and platform limits

**Windows encrypted editing is unavailable.** The pre-existing world-line backend
refuses platforms without its qualified durability primitives. The native frontend
now reports this before KDF/file creation rather than hitting a debug assertion.
A compiling Windows UI binary is not evidence of working Windows persistence.
Do not remove that fence without implementing and qualifying a Windows storage backend.

Linux/macOS exercise real encrypted round trips in session tests. Linux additionally
runs Xvfb smoke tests at 1x, 1.25x, 1.5x, 1.75x and 2x: wrong-passphrase refusal,
unlock, native input, editing, undo/redo, find, formatting, refused close with pending
text, continued refusal of a poisoned handle, explicit wipe/quit, and independent
encrypted reopen verification of the last committed version. Session tests pin the frame
geometry for rich text: one marker per list paragraph (not per wrapped line), markers left of the
text they open, ordered labels that count across items, one quote bar per quoted line, a
full-width rule for a horizontal rule, and code/link runs told apart from body ink. The same drill types a
paragraph and reports the per-frame layout distribution (`HOLONOMY_NATIVE_TIMING`), so a
document frame that stops keeping up with the caret fails the job instead of only
feeling slow. Frames reuse cached glyph outlines, the window applies a window title only
when it changes, and an idle window wakes four times a second for the trip check instead
of twenty. A failed append requires
recovery/reopen; restoring a pathname never clears the storage safety fence. CI
screenshots are test specimens, not proof of quality on the user's actual monitor.

Still outstanding before production qualification:

- Suspend/USB tripwire producers, complete scene/cache lifecycle review and shutdown/OS-quit
  failure handling. Manual/dead-man CPU/key wipe is not a full lifecycle qualification.
- Full IME reconversion/selection and accessibility qualification. The input context
  deliberately does not expose surrounding document/passphrase text to the framework.
- Full toolbar/chrome parity (including links, folders/recent-file navigation, import/export UI,
  complete history navigation and document zoom). Formatting is painted, but the toolbar does not
  yet light up the attributes in force at the caret, and a collapsed-caret toggle (Ctrl+B then
  type) is a no-op: `apply_style` refuses an empty range, so formatting must be applied to a
  selection. Both need core work, not paint work. Tables and link-preview cards, which the Quiet MD
  reference shows, are not in the document model at all and are not claimed.
- Native-platform runtime qualification, mixed-monitor DPI, fractional-scale visual
  checks and user confirmation at 200%.

**Use test documents only until these gates close.** `holonomy-gui` and `holonomy gui`
launch the sibling `holonomy-native` executable. Release bundles include it. The old
pixel frontend is available only via explicit `HOLONOMY_LEGACY_GUI=1`; missing GPUI
binaries never silently fall back. Use `scripts/run-desktop.sh` for a source checkout.

See `docs/QUIET-MD-UI-MIGRATION.md` and `vendor/xattr/HOLONOMY.md` for the migration
and temporary compatibility patch. Linux build dependencies are listed in
`.github/workflows/native-ui.yml`.


## Workspace design and responsiveness

The shell adopts Quiet MD's design system (MIT attribution in `THIRD_PARTY.md`):
shadcn's Neutral palette, Vega's geometry and affectUI's shadow-drawn surface edge.
`src/design.rs` owns the tokens — one base radius `R = 12` with derived `sm/md/xl`
steps, the five-level elevation ladder (`plane`, `frame`, `toast`, `popover`,
`dialog`), control heights (36/32/28), and the neutral window ground behind the
rail. `src/design/components.rs` owns the builders (buttons, menu rows, cards,
fields, toolbars, segmented controls, badges, blank states). Screens compose those
and never paint a colour or radius of their own; `docs/NATIVE-DESIGN-SYSTEM.md`
tabulates the values and the deliberate boundaries.

The app icon is `icon.svg` — the paper-collage Eye of Horus at `520 × 520`, embedded
for packaging. The chrome draws `assets/mark.svg` instead: the same eye reduced to a
24 × 24 `currentColor` glyph, so it is tinted by the theme like every Lucide icon, and
it appears in the rail lockup, the unlock screen and the empty workspace.

Settings → About paints the real artwork instead: `chrome::app_icon()` decodes
`assets/app-icon.png`, the same 256 px PNG the icon theme installs, and hands GPUI the
finished texture (`ImageSource::Render`). This GPUI build cannot rasterize an SVG at run
time, and its asset-loader route renders nothing for that PNG in this app, so the decoded
bitmap is what keeps the collage's colours on screen; `scripts/test-about-icon.py` fails
the drill if that image stops painting.

The desktop sees the same collage, not a placeholder: `src/window_icon.rs` publishes the
window's `WM_CLASS` and the EWMH `_NET_WM_ICON` property from 64 px and 128 px rasters that
`scripts/gen-app-icons.py` renders out of `icon.svg`. GPUI 0.2.2 has no window-icon API, so
the property is written directly from a short-lived worker that waits for the window.
`Icon=`-driven shells (GNOME, KDE) need the installed entry instead:
`packaging/linux/holonomy.desktop` plus the hicolor tree, both written by
`scripts/install-desktop-entry.sh`. Wayland delivers the icon only through that entry.

The result is a recessed document rail, a 40 pt control band that repeats none of the
page's own titles, compact ghost tools with a lit-only-when-active toolbar, a shared
30 pt footer, a bounded 820 pt writing measure on a shadowed sheet, and a centered,
width-stable unlock form. Narrow windows hide the rail and wrap tools; short
Home/unlock screens use a separate scroll viewport rather than shrinking text.

Calibration and memory-hard passphrase derivation now run on a single background worker.
The UI stays interactive, displays progress, and supports Cancel/Escape. Cancellation
revokes the result; Argon2 itself cannot be interrupted, so its zeroizing temporary is
cleared when the worker returns. No file is created for a cancelled preparation. Existing
locked key owners and the editor remain on their original thread, without unsafe Send.
Final world-line authentication, save, search and verification remain synchronous, so
this is not a guarantee against every slow-disk or large-document stall.

The real-KDF 200% smoke test requires a theme repaint while derivation is still running,
then creates, saves and independently reopens the document. It also records narrow-window
screenshots. Downloaded development executables use opt-level=1; they remain experimental.
Cmd/Ctrl+N and Cmd/Ctrl+O open New/Open; Cmd/Ctrl+Shift+T switches theme.

### Workspace navigation and toolbar

The sidebar lists folders and `.wavefunction` files in the open document's folder (or
current directory at Home). Click a folder to browse it; **Up** and **Refresh** navigate
and rescan. Click a document to save/close the current one and unlock the selected file.
Save failure, unfinished IME composition, or an active unlock blocks document switching.
The browser reads directory metadata only: it does not decrypt previews, write a recent-file
index, or follow listed symlinks. Scans are bounded to 1024 entries, displaying at most 128;
large/inaccessible folders show a notice. **Open** still accepts an explicit path.

**Formatting** expands heading, inline code/strike, alignment, list/quote, clear-format,
history/bookmark and authentication controls. Save, undo/redo, B/I/U and Find remain in the
compact bar. Uniform active inline styles are highlighted; mixed selections have a dot.
Formatting uses engine transactions and remains undoable. Emergency wipe is deliberately not
a toolbar button: it lives under the header's **…** menu and in Privacy, with
Ctrl/Cmd+Shift+Esc as the always-available chord. Shortcut hints everywhere are generated
from the live binding, so a rebound action renames its own hint on the menu, the Home search
trigger and the Settings list.

The header toggles the sidebar, including in compact windows. **Settings** (Ctrl/Cmd+,)
controls light/dark appearance and extra-format visibility; Escape closes it. Shell
preferences (theme, layout, sidebar width, hidden-file filter and shortcuts) are stored in
the versioned `native-preferences-v1` file — never paths, passphrases, queries or document
text, and no plaintext content cache. The opaque neutral rail intentionally replaces the
reference app's platform-specific translucent background.

Settings is a dedicated **page inside the existing app window**, with General, Appearance,
Shortcuts, Documents, Privacy and About categories. Back/Escape restores the document or
form underneath without closing it or resetting undo/input state. No second desktop window
is created. Ctrl/Cmd+Q and the top-right close button retain the normal save guard;
emergency wipe also works from Settings.

Home shows actual metadata-only document/folder cards, with Grid/List and title order in
View; + offers encrypted Document, Folder and Open. Ctrl/Cmd+J opens a bounded filename
search palette (Up/Down, Enter, Escape, paste supported). Folders are created only from a
validated single-component name and never overwrite existing entries. Hidden names are
filtered by default and can be enabled in Documents settings. Preferences persist in the
versioned shell-only file described above.
The caption controls minimize, maximize/restore, and save-guarded close. The design does
not expose database/board/import/agent/trash functionality unsupported by this engine.

The rounded editor toolbar now includes a family/style chooser (Sans/Serif/Monospace and
body/H1/H2), bounded text-size −/+ controls, and a Link form (empty URL removes a link).
Size is relative to body text (100% = 1em), **not** document zoom or point size. Formatting
uses the existing selection/undo/encrypted persistence path; URLs are not automatically
opened. Unsupported reference-app operations (printing, image insertion, comments, text
color and unqualified native zoom) are not presented as working controls.
