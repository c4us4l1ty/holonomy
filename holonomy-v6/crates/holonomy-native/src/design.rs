//! Quiet MD design system — shadcn/ui Nova colours + Vega geometry, affectUI edge.
//! Adapted from s1dashu/quiet-md (MIT, copyright 2026 s1dashu), settled 2026-11-22.
//! Values re-implemented for GPUI; no storage/network code imported.
//! See LICENSES/quiet-md-MIT.txt, THIRD_PARTY.md, docs/NATIVE-DESIGN-SYSTEM.md.
#![allow(dead_code)]
// This module is the complete token + primitive library, not just the subset the
// current screens paint: filters, chips and the rarer elevations stay compiled and
// unit-tested so a screen never has to invent a colour, radius or shadow of its own.

pub mod components;

// ── Base radius & derived radii (Quiet.md: R = 12, Vega steps) ──────────────────
/// Base radius (`--radius`). All corners hang off it.
pub const R: f32 = 12.;
pub const R_CONTROL: f32 = R - 2.; // 10 — buttons, inputs, menus, popovers
pub const R_ITEM: f32 = R - 4.; // 8 — menu items, swatches, Kbd
pub const R_CARD: f32 = R + 4.; // 16 — cards, dialogs
pub const R_TOAST: f32 = R + 8.; // 20 — toasts
pub const R_CHECKBOX: f32 = 4.;
pub const R_PILL: f32 = 999.;

// ── Control geometry (Vega) ─────────────────────────────────────────────────────
pub const MENU_ROW_HEIGHT: f32 = 32.;
pub const CONTROL_HEIGHT: f32 = 36.;
pub const CONTROL_HEIGHT_SM: f32 = 32.;
pub const TOOL_HEIGHT: f32 = 28.;
pub const BUTTON_HEIGHT_LG: f32 = 40.;
pub const BUTTON_HEIGHT_XS: f32 = 24.;
pub const FORM_WIDTH: f32 = 448.; // Dialog default width (Quiet.md)
pub const DIALOG_WIDTH: f32 = 448.;
pub const DIALOG_WIDTH_ALERT: f32 = 512.;
pub const DOCUMENT_WIDTH: f32 = 820.; // Quiet.md page max width
pub const TOAST_WIDTH: f32 = 356.;
/// Workspace tile. The text column is derived, never a percentage: a truncated
/// label measures as the ellipsis glyph, so an auto-width column collapses.
pub const CARD_WIDTH: f32 = 252.;
pub const CARD_PAD: f32 = 16.;
pub const CARD_TEXT_WIDTH: f32 = CARD_WIDTH - 2. * CARD_PAD;
pub const MENU_WIDTH_SM: f32 = 224.;
pub const MENU_WIDTH_MD: f32 = 256.;
pub const MENU_WIDTH_LG: f32 = 288.;
pub const MENU_WIDTH_MIN: f32 = 128.;

// ── Type scale (Tailwind text-sm / text-xs) ─────────────────────────────────────
pub mod text {
    pub const SM: f32 = 14.;
    pub const SM_LINE: f32 = 20.;
    pub const XS: f32 = 12.;
    pub const XS_LINE: f32 = 16.;
    pub const TOAST: f32 = 13.;
}

// ── Neutral ramp (Tailwind neutral, shadcn Neutral) ─────────────────────────────
pub mod neutral {
    pub const N0: u32 = 0xffffff;
    pub const N50: u32 = 0xfafafa;
    pub const N100: u32 = 0xf5f5f5;
    pub const N200: u32 = 0xe5e5e5;
    pub const N300: u32 = 0xd4d4d4;
    pub const N400: u32 = 0xa1a1a1;
    pub const N500: u32 = 0x737373;
    pub const N600: u32 = 0x525252;
    pub const N700: u32 = 0x404040;
    pub const N800: u32 = 0x262626;
    pub const N900: u32 = 0x171717;
    pub const N950: u32 = 0x0a0a0a;
}

// ── Semantic palette ────────────────────────────────────────────────────────────
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub dark: bool,
    // Surfaces
    pub page: u32, // background — note/document ground
    pub card: u32, // popover / card
    pub popover: u32,
    pub rail: u32,          // window background behind the sidebar
    pub muted_surface: u32, // `muted` surface token (badges, Kbd, soft fills)
    // Text
    pub ink: u32, // foreground
    pub foreground: u32,
    /// Legacy text role — muted foreground (captions, placeholders, icons).
    pub muted: u32,
    pub muted_foreground: u32,
    // Controls
    pub primary: u32,
    pub on_primary: u32,
    pub primary_foreground: u32,
    pub secondary: u32,
    pub secondary_foreground: u32,
    pub accent: u32,
    pub accent_foreground: u32,
    pub destructive: u32,
    // Lines & rings
    pub border: u32,
    pub input: u32,
    pub field: u32,
    pub ring: u32,
    /// Selected / lit row surface (Quiet.md `accent`).
    pub selected: u32,
}

impl Palette {
    pub fn new(dark: bool) -> Self {
        use neutral::*;
        if dark {
            Self {
                dark,
                page: 0x1c1c1c,
                card: N800,
                popover: N800,
                rail: N900,
                muted_surface: N800,
                ink: N50,
                foreground: N50,
                muted: N400,
                muted_foreground: N400,
                primary: N200,
                on_primary: N900,
                primary_foreground: N900,
                secondary: N800,
                secondary_foreground: N50,
                accent: N700,
                accent_foreground: N50,
                destructive: 0xff6467,
                border: 0x333333,
                input: 0x414141,
                field: 0x292929,
                ring: N500,
                selected: N700,
            }
        } else {
            Self {
                dark,
                page: N0,
                card: N0,
                popover: N0,
                rail: 0xeff0f1,
                muted_surface: N100,
                ink: N950,
                foreground: N950,
                muted: N500,
                muted_foreground: N500,
                primary: N900,
                on_primary: N50,
                primary_foreground: N50,
                secondary: N100,
                secondary_foreground: N900,
                accent: N100,
                accent_foreground: N900,
                destructive: 0xe7000b,
                border: N200,
                input: N200,
                field: N0,
                ring: N400,
                selected: N100,
            }
        }
    }

    /// Primary action, hovered and pressed. A shade of the same colour, never an opacity
    /// fade: fading the element also fades its label and lets the shadow underneath read
    /// through the fill, which is what made a hovered button look lopsided.
    pub fn primary_hover(&self) -> u32 {
        if self.dark {
            neutral::N300
        } else {
            neutral::N800
        }
    }

    pub fn primary_active(&self) -> u32 {
        if self.dark {
            neutral::N400
        } else {
            neutral::N700
        }
    }

    /// Outline control: page ground at rest, so its hover and pressed states step away from
    /// the page. Opaque for the same reason as [`Palette::primary_hover`].
    pub fn outline_hover(&self) -> u32 {
        if self.dark {
            neutral::N800
        } else {
            neutral::N100
        }
    }

    pub fn outline_active(&self) -> u32 {
        if self.dark {
            neutral::N700
        } else {
            neutral::N200
        }
    }

    /// Secondary control: one step above the page at rest, so its states step from there —
    /// the same ramp as the outline control, shifted so every state stays visible against
    /// both the page and the muted fill it starts from.
    pub fn secondary_hover(&self) -> u32 {
        if self.dark {
            neutral::N700
        } else {
            neutral::N200
        }
    }

    pub fn secondary_active(&self) -> u32 {
        if self.dark {
            neutral::N600
        } else {
            neutral::N300
        }
    }

    /// Soft hover wash for ghost buttons and inactive rows.
    pub fn subtle_hover(&self) -> gpui::Hsla {
        if self.dark {
            self.white(0.06)
        } else {
            gpui::rgb(self.accent).into()
        }
    }

    /// Pressed state for ghost buttons (one step deeper than hover).
    pub fn subtle_active(&self) -> gpui::Hsla {
        if self.dark {
            self.white(0.10)
        } else {
            gpui::rgb(0xe9e9e9).into()
        }
    }

    pub fn white(&self, alpha: f32) -> gpui::Hsla {
        let mut h: gpui::Hsla = gpui::rgb(0xffffff).into();
        h.a = alpha;
        h
    }

    pub fn black(&self, alpha: f32) -> gpui::Hsla {
        let mut h: gpui::Hsla = gpui::rgb(0x000000).into();
        h.a = alpha;
        h
    }

    pub fn alpha(&self, color: u32, alpha: f32) -> gpui::Hsla {
        let mut h: gpui::Hsla = gpui::rgb(color).into();
        h.a *= alpha;
        h
    }

    /// Destructive soft fill (10% light / 20% dark).
    pub fn destructive_soft(&self) -> gpui::Hsla {
        self.alpha(self.destructive, if self.dark { 0.2 } else { 0.1 })
    }

    /// Destructive soft fill, hovered (20% light / 30% dark).
    pub fn destructive_hover(&self) -> gpui::Hsla {
        self.alpha(self.destructive, if self.dark { 0.3 } else { 0.2 })
    }

    /// Destructive soft fill, pressed (30% light / 40% dark): pressing settles the fill
    /// further instead of leaving the button at the shade the pointer already found.
    pub fn destructive_active(&self) -> gpui::Hsla {
        self.alpha(self.destructive, if self.dark { 0.4 } else { 0.3 })
    }

    /// Hairline separators: solid token in light, 10% white in dark.
    pub fn hairline(&self) -> gpui::Hsla {
        if self.dark {
            self.white(0.10)
        } else {
            gpui::rgb(self.border).into()
        }
    }

    /// Input/outline border: `input` token (15% white in dark).
    pub fn input_border(&self) -> gpui::Hsla {
        if self.dark {
            self.white(0.15)
        } else {
            gpui::rgb(self.input).into()
        }
    }

    /// Field ground: opaque white in light mode so shadows never bleed through.
    pub fn field_ground(&self) -> gpui::Hsla {
        if self.dark {
            self.white(0.045)
        } else {
            gpui::rgb(self.field).into()
        }
    }

    /// Dialog scrim.
    pub fn scrim(&self) -> gpui::Hsla {
        self.black(0.10)
    }
}

// ── Chip colours (database option tags) ─────────────────────────────────────────
pub mod chip {
    /// (light fill, light text, dark fill, dark fill opacity, dark text)
    #[derive(Clone, Copy)]
    pub struct Chip(pub u32, pub u32, pub u32, pub f32, pub u32);
    pub const BLUE: Chip = Chip(0xbedbff, 0x193cb8, 0x162456, 0.6, 0x8ec5ff);
    pub const LIME: Chip = Chip(0xd8f999, 0x3c6300, 0x192e03, 0.6, 0x7ccf00);
    pub const YELLOW: Chip = Chip(0xfff085, 0x894b00, 0x432004, 0.6, 0xf0b100);
    pub const ORANGE: Chip = Chip(0xffd6a7, 0x9f2d00, 0x441306, 0.6, 0xff6900);
    pub const ROSE: Chip = Chip(0xffccd3, 0xa50036, 0x4d0218, 0.6, 0xff637e);
    pub const PINK: Chip = Chip(0xfccee8, 0xa3004c, 0x510424, 0.6, 0xfb64b6);
    pub const PURPLE: Chip = Chip(0xe9d4ff, 0x6e11b0, 0x3c0366, 0.6, 0xc27aff);
    pub const CYAN: Chip = Chip(0xa2f4fd, 0x005f78, 0x053345, 0.6, 0x00d3f2);
    pub const SKY: Chip = Chip(0xb8e6fe, 0x00598a, 0x052f4a, 0.6, 0x00bcff);
    pub const ALL: [Chip; 9] = [BLUE, LIME, YELLOW, ORANGE, ROSE, PINK, PURPLE, CYAN, SKY];

    pub fn colors(i: usize, dark: bool) -> (gpui::Hsla, gpui::Hsla) {
        let c = ALL[i.min(8)];
        if dark {
            let mut fill: gpui::Hsla = gpui::rgb(c.2).into();
            fill.a *= c.3;
            (fill, gpui::rgb(c.4).into())
        } else {
            (gpui::rgb(c.0).into(), gpui::rgb(c.1).into())
        }
    }

    pub fn neutral(dark: bool) -> (gpui::Hsla, gpui::Hsla) {
        let p = super::Palette::new(dark);
        let text = if dark { p.muted_foreground } else { 0x6b6b6b };
        (gpui::rgb(p.muted_surface).into(), gpui::rgb(text).into())
    }
}

// ── Geometry ────────────────────────────────────────────────────────────────────
pub struct Geo {
    pub text: f32,
    pub text_xs: f32,
    pub button_h: f32,
    pub button_r: f32,
    pub button_px: f32,
    pub button_sm_h: f32,
    pub field_h: f32,
    pub field_r: f32,
    pub field_sm_h: f32,
    pub field_px: f32,
    pub menu_r: f32,
    pub menu_pad: f32,
    pub menu_row_h: f32,
    pub menu_row_r: f32,
    pub menu_row_px: f32,
    pub menu_gap: f32,
    pub rule_inset: f32,
    pub popover_pad: f32,
    pub popover_gap: f32,
    pub dialog_r: f32,
    pub dialog_pad: f32,
    pub dialog_gap: f32,
    pub badge_h: f32,
    pub badge_px: f32,
    pub checkbox: f32,
    pub checkbox_r: f32,
    pub switch_w: f32,
    pub switch_h: f32,
    pub thumb: f32,
    pub tool_h: f32,
    pub seg_h: f32,
    pub seg_pad: f32,
    pub seg_r: f32,
    pub table_head: f32,
    pub row_short: f32,
    pub row_medium: f32,
    pub item_h: f32,
    pub item_px: f32,
    pub item_py: f32,
    pub toast_r: f32,
    pub toast_px: f32,
    pub toast_py: f32,
    pub footer_h: f32,
}

pub const G: Geo = Geo {
    text: text::SM,
    text_xs: text::XS,
    button_h: 36.,
    button_r: R - 2.,
    button_px: 10.,
    button_sm_h: 32.,
    field_h: 36.,
    field_r: R - 2.,
    field_sm_h: 32.,
    field_px: 10.,
    menu_r: R - 2.,
    menu_pad: 4.,
    menu_row_h: 32.,
    menu_row_r: R - 4.,
    menu_row_px: 8.,
    menu_gap: 8.,
    rule_inset: 12.,
    popover_pad: 16.,
    popover_gap: 16.,
    dialog_r: R + 4.,
    dialog_pad: 24.,
    dialog_gap: 24.,
    badge_h: 20.,
    badge_px: 8.,
    checkbox: 16.,
    checkbox_r: 4.,
    switch_w: 32.,
    switch_h: 18.4,
    thumb: 16.,
    tool_h: 28.,
    seg_h: 36.,
    seg_pad: 3.,
    seg_r: R,
    table_head: 40.,
    row_short: 36.,
    row_medium: 44.,
    item_h: 48.,
    item_px: 16.,
    item_py: 14.,
    toast_r: R + 8.,
    toast_px: 16.,
    toast_py: 16.,
    footer_h: 40.,
};

pub fn geo() -> &'static Geo {
    &G
}

// ── Elevation (5-level ladder, affectUI edge) ───────────────────────────────────
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Elevation {
    Flat,
    Rest,
    Toast,
    Frame,
    Popover,
    Dialog,
}

pub mod shadow {
    use gpui::{point, px, rgba, BoxShadow};

    fn drop(dark: bool, a: f32, y: f32, blur: f32, spread: f32) -> BoxShadow {
        let a = if dark { (a * 3.).min(0.6) } else { a };
        BoxShadow {
            // rgba() packs alpha in the low byte (0xRRGGBBAA), black ground by design.
            color: rgba(((a.clamp(0., 1.) * 255.) as u32).min(255)).into(),
            offset: point(px(0.), px(y)),
            blur_radius: px(blur),
            spread_radius: px(spread),
        }
    }

    fn s(color: u32, y: f32, blur: f32, spread: f32) -> BoxShadow {
        BoxShadow {
            color: rgba(color).into(),
            offset: point(px(0.), px(y)),
            blur_radius: px(blur),
            spread_radius: px(spread),
        }
    }

    /// The 0.5pt shadow-drawn hairline used by every raised surface.
    pub fn ring(dark: bool, width: f32) -> BoxShadow {
        s(if dark { 0xffffff24 } else { 0x00000014 }, 0., 0., width)
    }

    /// Level 0 — note plane's left edge over the sidebar.
    pub fn plane(dark: bool) -> Vec<BoxShadow> {
        let mut v = vec![drop(dark, 0.012, 0., 1., 0.), drop(dark, 0.014, 0., 6., 0.)];
        v[1].offset.x = px(-1.);
        v
    }

    /// Level 1 — fields & outline buttons (omitted in dark).
    pub fn xs(dark: bool) -> Vec<BoxShadow> {
        if dark {
            vec![]
        } else {
            rest(dark)
        }
    }

    /// Level 1 — segmented tab & slider thumb (omitted in dark).
    pub fn sm(dark: bool) -> Vec<BoxShadow> {
        if dark {
            vec![]
        } else {
            vec![drop(false, 0.1, 1., 3., 0.), drop(false, 0.1, 1., 2., -1.)]
        }
    }

    /// Level 1 — opaque resting cards.
    pub fn rest(dark: bool) -> Vec<BoxShadow> {
        vec![drop(dark, 0.05, 1., 2., 0.)]
    }

    /// Level 1 — Card / embedded tables (0.5pt ring + 1–2pt drop).
    pub fn frame(dark: bool) -> Vec<BoxShadow> {
        if dark {
            vec![ring(true, 0.5), s(0x00000066, 1., 2., 0.)]
        } else {
            vec![
                ring(false, 0.5),
                s(0x0000001a, 1., 1., -1.),
                s(0x0000000d, 1., 2., 0.),
            ]
        }
    }

    /// Level 1 — folder cards / full-pane tables.
    pub fn sheet(dark: bool) -> Vec<BoxShadow> {
        vec![drop(dark, 0.035, 8., 22., -2.)]
    }

    /// Level 2 — Toasts, hovered inline buttons, dragged cards.
    pub fn toast(dark: bool) -> Vec<BoxShadow> {
        if dark {
            vec![
                ring(true, 0.5),
                s(0x0000006b, 4., 12., -2.),
                s(0x00000040, 1., 3., 0.),
            ]
        } else {
            vec![
                ring(false, 0.5),
                s(0x0000001a, 4., 12., -2.),
                s(0x0000000f, 1., 3., 0.),
            ]
        }
    }

    /// Level 3 — Menus, dropdowns, floating toolbars.
    pub fn popover(dark: bool) -> Vec<BoxShadow> {
        if dark {
            vec![ring(true, 0.5), s(0x00000099, 12., 32., -8.)]
        } else {
            vec![
                ring(false, 0.5),
                s(0x00000024, 8., 24., -6.),
                s(0x0000000f, 2., 6., -2.),
            ]
        }
    }

    /// Level 4 — Dialogs over the black/10 scrim.
    pub fn dialog(dark: bool) -> Vec<BoxShadow> {
        if dark {
            vec![ring(true, 0.5), s(0x00000099, 24., 48., -12.)]
        } else {
            vec![
                ring(false, 0.5),
                s(0x0000002e, 24., 48., -12.),
                s(0x0000000f, 4., 12., -4.),
            ]
        }
    }

    /// Frozen column rightward edge.
    pub fn sticky(dark: bool) -> Vec<BoxShadow> {
        let side = |a: f32, x: f32, blur: f32, spread: f32| {
            let mut d = drop(dark, a, 0., blur, spread);
            d.offset.x = px(x);
            d
        };
        vec![side(0.1, 1., 3., 0.), side(0.1, 1., 2., -1.)]
    }
}

/// Legacy entry point — delegates to the full ladder.
pub fn shadow(dark: bool, level: Elevation) -> Vec<gpui::BoxShadow> {
    match level {
        Elevation::Flat => vec![],
        Elevation::Rest => shadow::rest(dark),
        Elevation::Toast => shadow::toast(dark),
        Elevation::Frame => shadow::frame(dark),
        Elevation::Popover => shadow::popover(dark),
        Elevation::Dialog => shadow::dialog(dark),
    }
}

// ── Sidebar geometry ────────────────────────────────────────────────────────────
/// Narrow windows keep the document usable instead of shrinking it behind a fixed rail.
pub fn sidebar_width(width: f32) -> f32 {
    if width >= 1000. {
        208.
    } else if width >= 760. {
        196.
    } else {
        0.
    }
}

/// An explicit rail toggle on compact windows must work, while retaining writing space.
pub fn visible_sidebar_width(width: f32, hidden: bool, forced: bool) -> f32 {
    if hidden {
        0.
    } else if forced && sidebar_width(width) == 0. {
        (width * 0.4).clamp(0., 232.)
    } else {
        sidebar_width(width)
    }
}

/// Narrowest rail the splitter can produce.
pub const SIDEBAR_MIN: f32 = 168.;
/// Widest rail the splitter can produce.
pub const SIDEBAR_MAX: f32 = 420.;

/// Keep a usable document pane, including an explicitly opened compact rail.
///
/// These are the only rail bounds: the drag, and the persisted value it writes, both come
/// from [`SIDEBAR_MIN`]/[`SIDEBAR_MAX`]. A narrower parse window used to drop the widest
/// rails a drag could produce, so a split the user had just made came back at its default.
pub fn clamp_sidebar_width(requested: f32, viewport: f32) -> f32 {
    requested.clamp(
        SIDEBAR_MIN,
        (viewport - 360.).clamp(SIDEBAR_MIN, SIDEBAR_MAX),
    )
}

// ── Window shell metrics (Quiet.md) ─────────────────────────────────────────────
/// Sidebar sits directly on the window background; the note surface is flush with
/// top/right/bottom edges, no outer gutters, only a leftward plane shadow.
pub mod shell {
    pub const HEADER_H: f32 = 40.;
    /// Horizontal inset inside a rail. Both rails use it, so a row's hover wash is the
    /// same distance from each rail edge.
    pub const RAIL_PAD: f32 = 12.;
    pub const HEADER_ACTIONS_H: f32 = 28.;
    pub const PAGE_INSET: f32 = 6.; // (HEADER_H - HEADER_ACTIONS_H) / 2
    pub const SIDEBAR_GAP: f32 = 1.;
    pub const ROW_H: f32 = 30.;
    pub const STATUS_H: f32 = 30.;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semantic_surfaces_and_elevation_have_consistent_roles() {
        assert_eq!(R_CARD, 16.);
        assert_eq!(R, 12.);
        // Written as equalities: clippy rejects assert! on a constant condition.
        assert_eq!((R_ITEM, R_CONTROL, R_CARD), (8., 10., 16.));
        assert_eq!(
            (TOOL_HEIGHT, MENU_ROW_HEIGHT, CONTROL_HEIGHT),
            (28., 32., 36.)
        );
        for dark in [false, true] {
            let palette = Palette::new(dark);
            assert_ne!(palette.page, palette.ink);
            assert_ne!(palette.card, palette.ink);
            assert_ne!(palette.primary, palette.on_primary);
            assert_eq!(palette.foreground, palette.ink);
            assert_eq!(palette.popover, palette.card);
            assert_eq!(palette.muted, palette.muted_foreground);
            for level in [Elevation::Frame, Elevation::Popover, Elevation::Dialog] {
                let shadows = shadow(dark, level);
                assert!(!shadows.is_empty());
                assert_eq!(shadows[0].spread_radius, gpui::px(0.5));
            }
            assert!(!shadow::plane(dark).is_empty());
            assert!(!shadow::frame(dark).is_empty());
            assert!(!shadow::popover(dark).is_empty());
            assert!(!shadow::dialog(dark).is_empty());
            assert!(!shadow::toast(dark).is_empty());
            // Interaction roles stay distinct so hover and press never look identical.
            assert!(hsla_distance(palette.subtle_hover(), palette.subtle_active()) > 0.001);
            assert!(
                hsla_distance(palette.destructive_hover(), palette.destructive_active()) > 0.001
            );
            assert!(palette.destructive_soft().a <= 0.2);
            assert!(palette.scrim().a < 0.5);
        }
    }

    #[test]
    fn dark_mode_lifts_opaque_surfaces_above_the_page() {
        let dark = Palette::new(true);
        assert_ne!(dark.rail, dark.page);
        assert_ne!(dark.card, dark.page);
        assert_ne!(dark.field, dark.page);
        let light = Palette::new(false);
        assert_ne!(light.rail, light.page);
        assert_eq!(light.card, light.page);
    }

    #[test]
    fn geometry_matches_vega() {
        let g = geo();
        assert_eq!(g.button_h, 36.);
        assert_eq!(g.menu_row_h, 32.);
        assert_eq!(g.field_h, 36.);
        assert_eq!(g.dialog_pad, 24.);
        assert_eq!(g.popover_pad, 16.);
        assert_eq!(g.badge_h, 20.);
        assert_eq!(g.checkbox, 16.);
        assert_eq!(g.switch_w, 32.);
        assert_eq!(g.tool_h, 28.);
        assert_eq!(g.seg_h, 36.);
        assert_eq!(g.toast_r, 20.);
        assert_eq!(DOCUMENT_WIDTH, 820.);
        assert_eq!(TOAST_WIDTH, 356.);
        assert_eq!(DIALOG_WIDTH, 448.);
    }

    /// Hsla does not implement PartialEq, so colours are compared as a distance.
    fn hsla_distance(a: gpui::Hsla, b: gpui::Hsla) -> f32 {
        (a.h - b.h).abs() + (a.s - b.s).abs() + (a.l - b.l).abs() + (a.a - b.a).abs()
    }

    #[test]
    fn chip_palette_has_nine_hues() {
        assert_eq!(chip::ALL.len(), 9);
        for dark in [false, true] {
            let (fill, text) = chip::colors(0, dark);
            assert!(hsla_distance(fill, text) > 0.001);
            let (neutral_fill, neutral_text) = chip::neutral(dark);
            assert!(hsla_distance(neutral_fill, neutral_text) > 0.001);
        }
    }

    #[test]
    fn compact_sidebar_can_be_explicitly_opened_and_closed() {
        assert_eq!(visible_sidebar_width(480., false, false), 0.);
        assert_eq!(visible_sidebar_width(480., false, true), 192.);
        assert_eq!(visible_sidebar_width(1200., true, true), 0.);
        assert_eq!(visible_sidebar_width(1200., false, false), 208.);
    }

    #[test]
    fn narrow_layout_prioritizes_the_writing_surface() {
        assert_eq!(sidebar_width(480.), 0.);
        assert_eq!(sidebar_width(800.), 196.);
        assert_eq!(sidebar_width(1200.), 208.);
        assert_eq!(CONTROL_HEIGHT - TOOL_HEIGHT, 8.);
        assert_eq!((FORM_WIDTH, DOCUMENT_WIDTH), (448., 820.));
        for dark in [false, true] {
            let palette = Palette::new(dark);
            assert_ne!(palette.ink, palette.page);
            assert_ne!(palette.primary, palette.on_primary);
        }
    }
}

#[cfg(test)]
mod sidebar_resize_tests {
    use super::*;

    #[test]
    fn sidebar_resize_preserves_document_space() {
        assert_eq!(clamp_sidebar_width(100., 1200.), 168.);
        assert_eq!(clamp_sidebar_width(900., 1200.), 420.);
        assert_eq!(clamp_sidebar_width(300., 700.), 300.);
        assert_eq!(clamp_sidebar_width(300., 400.), 168.);
    }
}
