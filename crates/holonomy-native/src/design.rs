//! Quiet MD-inspired neutral palette and Vega geometry, adapted from s1dashu/quiet-md
//! a4b89029c29d5e0d4aaba660ee7930b9d0c4942f (MIT, copyright 2026 s1dashu).
//! No storage/network code is imported. See LICENSES/quiet-md-MIT.txt and THIRD_PARTY.md.

pub mod components;

pub const R_CONTROL: f32 = 10.;
pub const R_ITEM: f32 = 8.;
pub const R_CARD: f32 = 16.;
pub const MENU_ROW_HEIGHT: f32 = 32.;
pub const CONTROL_HEIGHT: f32 = 36.;
pub const TOOL_HEIGHT: f32 = 28.;
pub const FORM_WIDTH: f32 = 440.;
pub const DOCUMENT_WIDTH: f32 = 860.;

#[derive(Clone, Copy)]
pub struct Palette {
    pub dark: bool,
    pub card: u32,
    pub input: u32,
    pub ring: u32,
    pub page: u32,
    pub rail: u32,
    pub ink: u32,
    pub muted: u32,
    pub border: u32,
    pub selected: u32,
    pub primary: u32,
    pub on_primary: u32,
}

impl Palette {
    pub fn new(dark: bool) -> Self {
        if dark {
            Self {
                dark,
                card: 0x262626,
                input: 0x474747,
                ring: 0x737373,
                page: 0x1c1c1c,
                rail: 0x252827,
                ink: 0xfafafa,
                muted: 0xa1a1a1,
                border: 0x333333,
                selected: 0x343735,
                primary: 0xe5e5e5,
                on_primary: 0x171717,
            }
        } else {
            Self {
                dark,
                card: 0xffffff,
                input: 0xe5e5e5,
                ring: 0xa1a1a1,
                page: 0xffffff,
                rail: 0xf5f5f5,
                ink: 0x0a0a0a,
                muted: 0x737373,
                border: 0xe5e5e5,
                selected: 0xebebeb,
                primary: 0x171717,
                on_primary: 0xfafafa,
            }
        }
    }
}

/// Crisp shadow-drawn edge, not a border stacked over another edge.
/// Values adapted from Quiet MD's documented affectUI-style elevation recipes (MIT).
#[derive(Clone, Copy)]
pub enum Elevation {
    Frame,
    Popover,
    Dialog,
}

pub fn shadow(dark: bool, level: Elevation) -> Vec<gpui::BoxShadow> {
    use gpui::{point, px, rgba, BoxShadow};
    let make = |color, y, blur, spread| BoxShadow {
        color: rgba(color).into(),
        offset: point(px(0.), px(y)),
        blur_radius: px(blur),
        spread_radius: px(spread),
    };
    let edge = make(if dark { 0xffffff24 } else { 0x00000014 }, 0., 0., 0.5);
    let drop = match (dark, level) {
        (true, Elevation::Frame) => make(0x00000066, 1., 2., 0.),
        (false, Elevation::Frame) => make(0x0000000d, 1., 2., 0.),
        (true, Elevation::Popover) => make(0x00000099, 12., 32., -8.),
        (false, Elevation::Popover) => make(0x00000024, 8., 24., -6.),
        (true, Elevation::Dialog) => make(0x00000099, 24., 48., -12.),
        (false, Elevation::Dialog) => make(0x0000002e, 24., 48., -12.),
    };
    vec![edge, drop]
}

/// Narrow windows keep the document usable instead of shrinking it behind a fixed rail.
pub fn sidebar_width(width: f32) -> f32 {
    if width >= 1000. {
        196.
    } else if width >= 760. {
        184.
    } else {
        0.
    }
}

/// An explicit rail toggle on compact windows must work, while retaining writing space.
pub fn visible_sidebar_width(width: f32, hidden: bool, forced: bool) -> f32 {
    if hidden {
        0.
    } else if forced && sidebar_width(width) == 0. {
        (width * 0.4).clamp(0., 224.)
    } else {
        sidebar_width(width)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semantic_surfaces_and_elevation_have_consistent_roles() {
        assert_eq!(R_CARD, 16.);
        assert!(R_ITEM < R_CONTROL && R_CONTROL < R_CARD);
        assert!(TOOL_HEIGHT < MENU_ROW_HEIGHT && MENU_ROW_HEIGHT < CONTROL_HEIGHT);
        for dark in [false, true] {
            let palette = Palette::new(dark);
            assert_ne!(palette.page, palette.ink);
            assert_ne!(palette.card, palette.ink);
            assert_ne!(palette.primary, palette.on_primary);
            for level in [Elevation::Frame, Elevation::Popover, Elevation::Dialog] {
                let shadows = shadow(dark, level);
                assert_eq!(shadows.len(), 2);
                assert_eq!(shadows[0].blur_radius, gpui::px(0.));
                assert_eq!(shadows[0].spread_radius, gpui::px(0.5));
                assert!(shadows[1].blur_radius > shadows[0].blur_radius);
            }
        }
    }

    #[test]
    fn compact_sidebar_can_be_explicitly_opened_and_closed() {
        assert_eq!(visible_sidebar_width(480., false, false), 0.);
        assert_eq!(visible_sidebar_width(480., false, true), 192.);
        assert_eq!(visible_sidebar_width(1200., true, true), 0.);
        assert_eq!(visible_sidebar_width(1200., false, false), 196.);
    }

    #[test]
    fn narrow_layout_prioritizes_the_writing_surface() {
        assert_eq!(sidebar_width(480.), 0.);
        assert_eq!(sidebar_width(800.), 184.);
        assert_eq!(sidebar_width(1200.), 196.);
        assert!(CONTROL_HEIGHT > TOOL_HEIGHT);
        assert!(FORM_WIDTH < DOCUMENT_WIDTH);
        for dark in [false, true] {
            let palette = Palette::new(dark);
            assert_ne!(palette.ink, palette.page);
            assert_ne!(palette.primary, palette.on_primary);
        }
    }
}

/// Keep a usable document pane, including an explicitly opened compact rail.
pub fn clamp_sidebar_width(requested: f32, viewport: f32) -> f32 {
    requested.clamp(160., (viewport - 320.).clamp(160., 400.))
}

#[cfg(test)]
mod sidebar_resize_tests {
    use super::*;

    #[test]
    fn sidebar_resize_preserves_document_space() {
        assert_eq!(clamp_sidebar_width(100., 1200.), 160.);
        assert_eq!(clamp_sidebar_width(900., 1200.), 400.);
        assert_eq!(clamp_sidebar_width(300., 600.), 280.);
        assert_eq!(clamp_sidebar_width(300., 320.), 160.);
    }
}
