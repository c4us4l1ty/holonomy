# Native shell design system

Reference: Quiet MD `668f2011fa3d1d5626ed523bbcf68daae055a007`, especially
`src/design/`, `docs/design/DESIGN_SYSTEM.md`, `COMPONENTS.md`,
`SHADCN_AUDIT.md` and `src/gallery/`. MIT attribution remains bundled.
Values and component responsibilities are adapted to registry GPUI 0.2.2;
Quiet MD's framework/shader patches and commercial Nucleo assets are not imported.

## Ownership

- `crates/holonomy-native/src/design.rs`: semantic light/dark palette, radii,
  control/menu geometry, responsive rail sizing and elevation recipes.
- `crates/holonomy-native/src/design/components.rs`: state-free builders for
  ghost/tool and primary buttons, menu rows, fields, cards, popovers and dialogs.
- `chrome.rs`: embedded Lucide SVG asset source and native window actions.
- `motion.rs`: keyed switch thumb easing. Timing state never contains document data.
- Screens own navigation, text/IME, selection, focus, save fences and event handlers.

## Adopted tokens

| Role | Value |
| --- | --- |
| Page | white / #1c1c1c |
| Raised card / popover | white / #262626 |
| Foreground | #0a0a0a / #fafafa |
| Muted text | #737373 / #a1a1a1 |
| Primary / on-primary | #171717 / #fafafa, reversed in dark |
| Control / menu item / card radius | 10 / 8 / 16 pt |
| Default control / tool / menu row | 36 / 28 / 32 pt |
| Dialog overlay | black 10%, no fake blur |
| Surface edges | 0.5pt shadow-drawn ring plus role-specific drop |

Cards use resting elevation; menus floating elevation; search/folder dialogs
modal elevation. Do not stack an explicit surface border on top of the edge ring.
Fields keep an explicit 1pt input border; the active field uses the semantic ring
color. The editor's encrypted document styles remain separate from shell tokens.

## Deliberate boundaries

This is a small component foundation, not a claim that the entire upstream
library or component gallery has been ported. It does not add database tags,
remote images, agents, plaintext previews, translucent-window patches or updates.
The existing input routing and IME/save/wipe guards are retained. No framework
fork, JavaScript runtime or second GUI toolkit is introduced. The component
builders are reusable by a future isolated gallery without changing app state.

## Qualification

Native CI exercises encrypted edit/save/reopen/crash recovery, same-window
Settings and wipe, failed-save close, real menus and switch clicks, and screenshot
card alignment at 1/1.25/1.5/1.75/2 scale on X11. Fedora 44/45 run the same shipped
binaries at 1/2 scale without a compiler. Inspect actual native screenshots; passing
behavioral tests is not a pixel-parity, Wayland or hardware-GPU certification.
