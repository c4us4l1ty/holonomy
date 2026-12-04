# Reference UI correction and implementation plan

## User intent
Settings is an internal application page, NOT a second desktop window. The supplied Quiet MD screenshots define the desired layout: settings navigation rail and grouped rows; a file-card homepage with New/View/More menus and a keyboard-driven search palette; close/maximize/minimize controls in the top-right.

## Implementation order
1. Replace auxiliary-window settings with reversible in-app navigation. Preserve underlying editor, form, undo state, pending save failure and IME boundaries. Settings must not register document text input. Escape/Back restores the previous surface; emergency wipe and guarded close still work.
2. Adapt Quiet MD's grouped settings-row/card geometry and category rail, using the upstream source in `/tmp/quiet-md-reference` as a design reference. Implement real appearance, toolbar/sidebar and library-view preferences; show unsupported storage/network capabilities honestly rather than fake toggles. Keep privacy and encrypted persistence invariants.
3. Replace New/Open promotional homepage cards with actual folder/document cards. Add grid/list view, title sort direction, New/View/More menus and metadata-only keyboard search. Folder creation must validate a single path component and refuse overwrite. No decrypted previews or disk-backed recent-file index.
4. Add vector-painted top-right minimize, maximize/restore and guarded close controls; titlebar drag region must not swallow control clicks.
5. Add pure navigation/filter/folder validation tests and update real native runtime drills to assert the SAME native window enters/exits Settings, preserves failed saves, wipes while Settings has focus, and navigates the homepage/search/menus.
6. Run exact-SHA workspace/native/Fedora checks; inspect actual screenshots at normal and compact/high-DPI sizes. Correct visible layout faults before claiming visual verification.

## Acceptance boundaries
- Layout/style and implemented interactions are the target. Do not claim exact pixel parity before direct screenshot comparison.
- Quiet MD's database/board/Markdown-import/agent/trash features are not Holonomy engine capabilities and must not be presented as working controls. Network search/images remain off; no plaintext content previews.
- Preferences are session-only unless a separately audited metadata-only persistence design is implemented.
- Existing security, failure, wipe and performance thresholds must not be relaxed to qualify the redesign.
- Stay on the current Arena branch. Do not merge a partial redesign merely because behavioral tests are green.

## Detail convergence pass
Source re-cloned in full at `668f2011fa3d1d5626ed523bbcf68daae055a007`.
Reference components: `src/settings.rs`, `src/design/card.rs`, `src/design/control.rs`,
`src/sidebar.rs`. Match the 640pt column (760pt Shortcuts), 196pt rail, 30pt
navigation rows, 13pt text, 14pt vertical row padding, 28pt section spacing,
internal-only separators and icon-led navigation. Keep long descriptions inside
the shared column rather than letting intrinsic text width expand individual cards.
Switches use keyed 150ms ease-out thumb motion, rebased on reversal; no animation
state contains document content. No idle timer or continuous repaint is introduced.
Unsupported opacity/system-theme/agent/trash controls are not copied. Document
font edits retain the existing encrypted, undoable editor path, not global plaintext
preferences. Hardware visual approval remains separate from headless qualification.

## Document-only Home and icon correction
Home cards and metadata search list only non-directory `.wavefunction` entries;
the sidebar uses the same document-only filter. Folder navigation remains available
through explicit Open/path navigation, not a dump of repository directories.
Cards are compact, metadata-only surfaces, not blank decrypted-preview placeholders.
All chrome/navigation icons use embedded, unmodified Lucide SVGs from upstream
`44bfe3f3ba0ec3667e1d282aa639e9f1c9bfb975`, with ISC/Feather notices bundled.
Quiet MD's Nucleo assets require separate commercial licensing and are not copied.
Rust/UI's Dioxus components are visual references, not another renderer dependency.

## Convenience convergence
The sidebar supports bounded drag resizing (168–420pt, the range in
`design::SIDEBAR_MIN..=SIDEBAR_MAX`, which both the drag and the persisted
preference use, with document-space reservation), and window chrome reads actual
maximize state for restore glyphs.
Theme, preferred rail width, rail visibility, formatting-toolbar visibility,
Home layout, filename order, hidden-document preference and customized shortcuts
use a bounded versioned local shell-preferences file. Files contain no document
paths, text, search queries or keys. Appearance includes layout and reset controls;
document formatting remains separate, encrypted and undoable.

The Shortcuts page captures Ctrl/Cmd plus a letter or comma, optionally Shift,
for all cataloged app/editor actions. It rejects conflicts and reserved keys,
supports Escape cancellation and reset-all, and uses the same catalog for labels,
persistence and dispatch. Clipboard/selection, native navigation, Ctrl/Cmd+W,
Ctrl/Cmd+Y and emergency wipe remain fixed intentionally. Unsupported remote,
translucency and agent controls are not added as fake settings. This is compatible
convenience convergence, not a port of every upstream component or feature.

Hardware Wayland/GPU crispness, compositor-specific native snap behavior and
physical maximize/restore visuals cannot be certified in headless CI.
