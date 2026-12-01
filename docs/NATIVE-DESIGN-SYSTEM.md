# Native shell design system

Reference: Quiet MD `668f2011fa3d1d5626ed523bbcf68daae055a007`, especially
`src/design/`, `docs/design/DESIGN_SYSTEM.md`, `COMPONENTS.md`,
`SHADCN_AUDIT.md` and `src/gallery/`. MIT attribution remains bundled.
Values and component responsibilities are adapted to registry GPUI 0.2.2;
Quiet MD's framework/shader patches and commercial Nucleo assets are not imported.
The app mark (`icon.svg`) is Holonomy's own artwork, not upstream material.

## Ownership

- `crates/holonomy-native/src/design.rs`: the complete token layer — neutral ramp,
  semantic light/dark palette, chip hues, radii derived from one base `R`, control
  and menu geometry (`Geo`), the five-level elevation ladder and responsive rail sizing.
- `crates/holonomy-native/src/design/components.rs`: state-free builders — button
  variants and sizes, menu rows/labels/rules, cards, items, fields, toolbars,
  segmented controls, toggle chips, badges, keyboard hints, toasts, dialogs,
  scrim, empty states and navigation rows.
- `chrome.rs`: embedded Lucide SVG asset source, the Holonomy app mark and the
  About page's raster artwork, plus native window actions and the shared footer.
- `motion.rs`: keyed switch thumb easing. Timing state never contains document data.
- Screens own navigation, text/IME, selection, focus, save fences and event handlers.
  They compose tokens and builders; they never invent a colour, radius or shadow.

## Adopted tokens

| Role | Value |
| --- | --- |
| Base radius `R` | 12 pt (`sm 8` / `md 10` / `lg 12` / `xl 16` / toast 20 / pill) |
| Page | `#ffffff` / `#1c1c1c` |
| Raised card, popover, tooltip | `#ffffff` / `#262626` |
| Window ground behind the rail | `#eff0f1` / `#171717` |
| Foreground | `#0a0a0a` / `#fafafa` |
| Muted text | `#737373` / `#a1a1a1` |
| Primary / on-primary | `#171717` / `#fafafa`, reversed in dark |
| Accent (lit row, hover wash) | `#f5f5f5` / `#404040` |
| Border / input / field | `#e5e5e5` / white 10% / white 15% / input 30% |
| Destructive | `#e7000b` / `#ff6467`, 10%/20% soft fill only |
| Default control / tool / menu row | 36 / 28 / 32 pt |
| Field, select | 36 pt (`sm` 32), 10 pt inset |
| Dialog | 448 pt wide (alert 512), 24 pt pad and gap |
| Toast | 356 pt wide, 20 pt radius |
| Menu width tiers | 224 / 256 / 288 pt (min 128) |
| Document measure | 820 pt |
| Workspace tile | 252 pt wide, 16 pt inset, 220 pt text column (`CARD_TEXT_WIDTH`) |
| Dialog overlay | black 10%, no fake blur |
| Surface edges | 0.5 pt shadow-drawn ring plus role-specific drop |

Elevation is a ladder, not a single shadow: `plane` (the document edge over the
rail), `rest`/`frame` (cards, document sheet), `toast` (hover lift), `popover`
(menus, floating toolbars) and `dialog` (modals over the scrim). Cards use
`frame`; menus `popover`; search and folder dialogs `dialog`. Do not stack an
explicit surface border on top of the edge ring.

Fields keep an explicit 1 pt input border; the active field uses the semantic
ring colour. The editor's encrypted document styles remain separate from shell
tokens, and document glyphs are still painted as vector outlines.

## App mark

Two files, two jobs.

`icon.svg` (520 × 520, squircle-clipped paper-collage Eye of Horus) is the
product icon: the repository-root copy is the release/packaging asset, and
`assets/icon.svg` is embedded so window and bundle tooling can reach it.
`scripts/gen-app-icons.py` derives the X11 rasters, the freedesktop theme PNGs and
`assets/app-icon.png` from it, and `scripts/test-app-icon.py` fails if any of them
drift apart.

The artwork appears **once** in the interface, on Settings → About, at 96 pt via
`chrome::app_icon()`. It is the committed 256 px PNG, because this GPUI build
cannot rasterize the SVG at run time (`img()` on `icon.svg` produced no pixels)
and because decoding the bitmap is the only way to keep a collage's colours.
GPUI's asset-loader route (`img("app-icon.png")`) paints nothing here either: the
resource is requested but never reaches a frame, and the frontend installs no
logger to report why. So `chrome::app_icon()` decodes the embedded PNG itself,
swaps its colour bytes into the BGRA GPUI's own PNG loader produces (straight
alpha, no premultiplication) and paints `ImageSource::Render` — the one image
route that resolves synchronously.
`scripts/test-about-icon.py` measures the real screenshot: saturated artwork
pixels, roughly square, centred in the page column. A flat mark, a tinted glyph
or a missing image fails the drill.

`mark.svg` (24 × 24, single-colour wedge-eye, `currentColor`) is the chrome mark,
drawn through the same tinted `svg()` path as the Lucide glyphs, so it follows
`palette.ink` in both themes. `chrome::mark(size, ink)` draws it and
`chrome::brand(size, dark)` locks it up with the wordmark. It appears at 18 pt in
the rail lockup and on the unlock screen at 44 pt and in the empty workspace at
56 pt. Both SVGs carry an embedded-asset test (`chrome::tests`) that asserts they
are script- and reference-free.

## Advertised shortcuts

One helper turns a chord into a label: `shortcuts::hint`, and `Shortcuts::hint(id)` for
the chord currently bound to an action. It prints `Ctrl+Shift+Z` on Windows and Linux
and `⌘+Shift+Z` on macOS. Every surface that shows a chord — the Home search trigger,
the workspace menu rows, the Settings list and the Quick-new row — reads it from the
live binding, so one rebinding changes all of them together and no surface can
advertise a key that does nothing.

## Deliberate boundaries

The builders are a design-system surface, not a claim that every upstream
component (`Table`, `Slider`, `Radio`, `Swatch`, gallery) is painted by a screen
today. The `design` module carries a module-level `dead_code` allow for that reason (it
covers its builders too): the unused primitives are compiled and unit-tested so a
screen never has to invent its own geometry, and the allow keeps `-D warnings`
meaningful for the rest of the crate. Nothing here adds database tags, remote images, agents,
plaintext previews, translucent-window patches or updates. The existing input
routing and IME/save/wipe guards are retained. No framework fork, JavaScript
runtime or second GUI toolkit is introduced.

## Window chrome

The 40 pt band above the page belongs to the window, not to the page:

- Workspace: the rail toggle on the left, a drag area, then the surface actions
  (`+`, view, search, `…`) and the window trio. Settings: the same band with only
  the drag area and the trio; its back arrow lives in the rail.
- Nothing in this band repeats what the page says. The page names itself once —
  `Documents` on Home, the filename above the editor toolbar, the category on a
  Settings page — so the header carries no breadcrumb, no second app mark and no
  title. The previous build drew the app mark twice, the collapse control twice,
  `New document` twice and the open filename twice, all within one screen.
- One action has one home: the rail toggle is the chrome's, `New document` is the
  action group's, Home is the rail's folder row, and the rail header is the app
  lockup and nothing else.
- Both band and footer are shared code: `chrome::controls()` for the trio and
  `chrome::status_bar()` for the 30 pt footer (event line left, scale or version
  right), so the workspace and Settings cannot drift apart.
- Rail rows are elided by `chrome::elide()` from `chrome::rail_char_budget()`: this
  GPUI build clips a truncated `nowrap` label instead of drawing an ellipsis, so a
  long document name is shortened between its ends rather than cut mid-word.

## Layout constraints

Two behaviours of this GPUI build shape the screens. A truncated, nowrap label
measures as its ellipsis glyph, so a collapsed tile title is not a text bug: the
tile's text column is derived from `CARD_WIDTH`/`CARD_PAD` instead of a percentage.
A `flex_wrap` row also misplaces its later lines, so the Home header picks a narrow
or wide arrangement from the viewport width rather than wrapping inside one row.
That is why `home::page` takes the window width and why the hero is not a wrap
container.

## Destructive actions

`Emergency wipe` is never a resting toolbar control: the editor toolbar carries only
reversible tools, and wipe sits in the header's **…** menu and in Settings → Privacy,
with Ctrl/Cmd+Shift+Esc always available. The toolbar therefore stays a single row at
1100 pt (`HOME`/`Save`/undo/redo/typography/size/B·I·U/Formatting/Link/Find) instead of
wrapping a lone red chip onto a second line.

## Qualification

Native CI exercises encrypted edit/save/reopen/crash recovery, same-window
Settings and wipe, failed-save close, real menus and switch clicks, and screenshot
card alignment at 1/1.25/1.5/1.75/2 scale on X11. It also measures the Settings
cards against each other (`scripts/test-settings-layout.py`), the unlock form's
inputs against the 448 pt column they are supposed to share
(`scripts/test-unlock-form.py`) and the About artwork against its expected size and
column centre (`scripts/test-about-icon.py`), so a card that drifts out of the
column, a field that quietly narrows or an icon that stops painting fails the run. Fedora 44/45 run the same shipped
binaries at 1/2 scale without a compiler. Inspect actual native screenshots; passing
behavioural tests is not a pixel-parity, Wayland or hardware-GPU certification.
