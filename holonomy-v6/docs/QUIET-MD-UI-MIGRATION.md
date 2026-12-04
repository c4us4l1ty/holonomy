# Quiet MD UI investigation and replacement direction

## Status

Source inspected locally from `https://github.com/s1dashu/quiet-md`, commit
`eb741299a25e0a9d19c0ef52e27a5e00feab286a`.
The checkout is `.reference-quiet-md/`, excluded locally using `.git/info/exclude`.
It is reference material, not a new dependency or part of the shipped application.
**In progress:** `crates/holonomy-native` is an opt-in GPUI 0.2.2 frontend, now
connected to the existing encrypted editing engine. It supports native vector
document painting, create/open, editing, undo/redo, basic formatting, streaming
find, read-only witness previews, bookmarks and save-before-close. See its README
for the exact implemented/remaining checklist and build/run instructions.

Document strings do not enter GPUI text elements: the core shapes them and exports
positioned vector outlines. This avoids additional framework-owned plaintext text
cache copies; it does **not** make rendered glyph geometry non-sensitive or establish
GPU-memory erasure.

**New platform blocker:** the existing `holonomy-line` implementation explicitly
refuses non-Unix durability. Windows UI compilation was never proof of a usable
Windows document backend. Native Windows encrypted operations now fail explicitly
before KDF/file creation. That fence remains; Windows storage qualification and the
remaining security/feature gates must close before replacing the default frontend.

The cooperative canary-verified reaper and optional latched dead-man timer are now
wired into the native session. Suspend/USB producers and GPU scene lifecycle
qualification remain open; this is not equivalence with all existing lifecycle gates.

The user reports that the current application remains blurry at 200% after the
Windows DPI-awareness change. That report supersedes the previous assertion that
integer framebuffer scaling was sufficient to make the application crisp.

## What the source actually does

Quiet MD is a Rust/GPUI application, not an Electron or WebView application.

- `Cargo.toml`: GPUI and GPUI platform are path dependencies under `vendor/zed`.
  The application and vendored GPUI use Rust edition 2024. Holonomy currently
  declares edition 2021 and Rust 1.81; adopting these dependencies requires an
  explicit toolchain/MSRV decision, not just adding a crate name.
- `src/ui.rs::icon` and `src/editor_ui.rs::icon`: SVG elements sized in logical
  units, rather than icons baked into an enlarged whole-window bitmap.
- `vendor/zed/crates/gpui/src/window.rs`: window scale factor is obtained from the
  platform window and refreshed with window state.
- `vendor/zed/crates/gpui/src/text_system.rs`: glyph raster parameters include
  scale factor (including it in their hash), and rasterization goes through the
  platform text system.
- `vendor/zed/crates/gpui/src/util.rs`: helpers round geometry and strokes to
  device pixels. Native-scale rendering still needs deliberate stroke alignment.
- `src/zoom.rs`: document text zoom is separate from sidebar and toolbar sizing.

This is an architectural difference, not a theme or a sharpening filter.

## Why the previous fix is insufficient

`crates/holonomy-gui/src/platform.rs::ScaledWindow` explicitly gives the renderer
an inverse-scaled logical viewport. `present_argb` then enlarges the completed
framebuffer: pixel repetition at integer scales and bilinear sampling otherwise.
At 200%, a glyph rasterized at logical size still has only the original number
of samples. Repeating each sample cannot recover the detail of a glyph rasterized
at twice the size. Existing antialias coverage is enlarged too. The DPI-awareness
fix can remove a second OS stretch, but cannot remove this application-level one.

This explains a remaining limitation; it is not a visual diagnosis proven on the
user's machine. The replacement must be checked there at the reported scale.

## Chosen direction

Build a GPUI frontend alongside the existing frontend, then replace the default
only after parity and visual qualification. Do not embed the existing framebuffer
in a GPUI image: that would preserve precisely the low-resolution text path the
replacement is meant to remove.

Keep:

- `holonomy-seal`, `holonomy-line`, `holonomy-ledger`: encryption and persistence.
- `holonomy-text`: document mutations, selections and formatting semantics.
- `holonomy-shell`: intent routing and bounded document access where suitable.
- Existing save-failure, witness/history and secure-session behaviour.

Replace/adapt:

- Native window/event integration, text entry/IME, clipboard and focus handling.
- Canvas-drawn Home, unlock prompt, toolbar, menus, search, history and settings.
- Text measurement, glyph drawing, selection/caret painting and hit testing as a
  coherent pipeline. GPUI text measurement and painting must use the same shaped
  runs; retaining incompatible old advances would cause caret drift.
- Whole-window bitmap scaling with GPUI logical layout and device-scale drawing.
  Keep document zoom separate from display scale. Avoid applying an extra 200%
  application scale on top of an OS-provided 2x device scale.

Do not import Quiet MD's plain Markdown/XML storage, telemetry, updater, network
font downloads or agent connector. Its functionality is not equivalent to
Holonomy's encrypted document model.

## Implementation gates

1. Pin a GPUI revision and review its dependency/toolchain/platform requirements.
   Prefer a reproducible dependency over copying the entire Quiet MD repository.
   Any copied Quiet MD code/assets must retain its MIT notice; vendored GPUI has
   its own Apache-2.0 license and transitive notices requiring review.
2. Add an opt-in frontend binary in the workspace, sharing Holonomy session and
   intent APIs. First render a text/SVG/stroke specimen and Home/unlock screens.
   Keep the old default available while this is unqualified.
3. Connect a real encrypted document: bounded visible text, typing, selection,
   scrolling, undo/redo, formatting, search and save. No full-document plaintext
   copy into a framework widget. Review framework glyph/text caches and their
   lifetime against the existing wipe guarantees before claiming equivalence.
4. Port history/bookmarks, navigation, themes and shortcuts. Verify failed saves
   never discard the open session. Use a feature-parity checklist, not screenshots
   alone, to decide when the old frontend can be retired.
5. Qualify Windows, macOS and Linux builds and real display behaviour. Do not
   change the default until these pass.

## Rich text presentation

The core has carried a full rich-text model since the Spine's `StyleMap`: bold, italic,
underline, strikethrough, code spans, three families, title/H1–H3, alignment, list kind and depth,
blockquote depth, link targets and horizontal rules. The native frame exported glyph outlines for
all of it and then painted every glyph in one ink, so a bold heading differed from body text only
by its outline and a list, a quote, a code span and a rule looked like plain paragraphs. That is
the reported defect: the model was rich, the window was not.

The presentation layer now names roles instead of colours:

- `VectorGlyph.ink` is `Body`, `Link`, `Code` or `Marker`. `VectorFrame.bars` carries blockquote
  bars and horizontal rules; `VectorFrame.tints` carries inline code grounds.
- `paint_frame` maps those roles through the window's `Palette` (`ink`, `primary`, `muted`,
  `border`, `muted_surface`). A theme change is one table in `Inks`, not a change to the core, and
  the frame still carries no strings.
- List markers are shaped from the paragraph's own style and right-aligned against the indent the
  layout charged for the item, so `9.` and `10.` share an edge. A marker belongs to the paragraph,
  so it is drawn once for the paragraph's first line and not for the lines it wraps onto. Knowing
  that a line opens a paragraph needs the byte before it, which only the window has: `FrameText`
  passes the window's text and origin, and a byte whose predecessor lies outside the window is not
  treated as a paragraph start rather than guessed.

Structural indent was also broken in the shared layout: `Style::indent_units` charges two indent
units per level and `indent_for` spent one logical pixel per unit, so a nested list stepped two
pixels, a depth-two bullet sat in the same gutter as a depth-one bullet, and quote text was not
indented at all. Each unit now costs twelve logical pixels (`INDENT_PX_PER_UNIT`), so a level is
twenty-four pixels — exactly the gutter a marker is painted into (`anchor - 16`), which is what the
old pixel frontend assumed when it placed its markers. Paint and hit testing share the one layout,
so the caret moves with the text.

The legacy pixel frontend had the same defect from the other side: it drew quote bars and rules at
a fixed page margin behind an `x <= 24` indent guard, which held only while a level was two pixels
wide. Both now follow the text's own indent, so a nested quote keeps its bars and a rule inside a
quote starts where the quote starts.

Remaining, and deliberately not claimed: the toolbar does not light up the attributes in force at
the caret, and a collapsed-caret toggle is a no-op because `apply_style` refuses an empty byte
range — formatting must currently be applied to a selection before typing continues in it. Both are
core/shell work; the paint layer cannot fix them. Tables and link-preview cards are absent from the
document model, not merely unpainted, so they need a model change as well.

## Visual acceptance

Capture native-resolution screenshots (no image-viewer scaling) at 100%, 125%,
150%, 175% and the user's 200%. Include text, plus/minus icons and hairline rules.
Compare the same logical size against Quiet MD and a native text application.
At 200%, glyphs must be independently rasterized at device size, not composed
of repeated 2x2 logical samples. Antialiasing itself is expected, not a failure.
Verify caret positions and hit testing at every scale, resize and move between
monitors with different DPI, and test IME, selection and keyboard focus.

Automated geometry tests and green CI are necessary but cannot certify the
reported visual defect fixed. Obtain the user's confirmation before calling it
resolved.
