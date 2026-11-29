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
- `chrome.rs`: embedded Lucide SVG asset source, the full-colour Holonomy app mark
  and native window actions.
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

`icon.svg` (520 × 520, squircle-clipped paper-collage Eye of Horus) is the
product icon. It is compiled into the binary twice from one file: the repository
root copy is the release/packaging asset, and `assets/icon.svg` is the embedded
copy the UI paints. Because it is a full-colour SVG, it is drawn through the
image pipeline (`chrome::mark`, `chrome::brand`) and never through the tinted
`svg()` path used for Lucide glyphs, which would flatten the collage into a
silhouette. It appears at 18 pt in the header and rail lockups, 44 pt on the
unlock screen, 56 pt in the empty workspace and 72 pt on the About page.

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

## Qualification

Native CI exercises encrypted edit/save/reopen/crash recovery, same-window
Settings and wipe, failed-save close, real menus and switch clicks, and screenshot
card alignment at 1/1.25/1.5/1.75/2 scale on X11. Fedora 44/45 run the same shipped
binaries at 1/2 scale without a compiler. Inspect actual native screenshots; passing
behavioural tests is not a pixel-parity, Wayland or hardware-GPU certification.
