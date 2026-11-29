//! Embedded interface icons (Lucide, ISC) and the Holonomy app mark.
//! Everything is compiled in: no filesystem or network asset lookup.
//! See LICENSES/lucide-ISC.txt and THIRD_PARTY.md.
use super::{design, NativeHome};
use gpui::{div, prelude::*, px, rgb, svg, AssetSource, Context, SharedString, Window};
use std::borrow::Cow;

/// The Holonomy app icon (`icon.svg`, 520×520 paper-collage Eye of Horus).
/// It is full-colour artwork and is packaged with the binary; the chrome does not
/// paint it, because a tinted glyph cannot carry the collage and an untinted image
/// would fight the neutral shell. The window mark is `MARK` below.
pub const APP_ICON: &str = "icon.svg";

/// Monochrome Eye of Horus (`mark.svg`, 24×24) drawn through the tinted `svg()`
/// path, so the chrome mark follows the theme exactly like the Lucide glyphs.
pub const MARK: &str = "mark.svg";

/// Named Lucide kinds. The order must stay in sync with `ICONS`.
#[allow(dead_code)] // the embedded set is a catalogue; screens use a subset
pub mod icons {
    pub const MINUS: u8 = 0;
    pub const SQUARE: u8 = 1;
    pub const X: u8 = 2;
    pub const SEARCH: u8 = 3;
    pub const GRID: u8 = 4;
    pub const PANEL_LEFT: u8 = 5;
    pub const ELLIPSIS: u8 = 6;
    pub const SLIDERS: u8 = 7;
    pub const PALETTE: u8 = 8;
    pub const KEYBOARD: u8 = 9;
    pub const FOLDER: u8 = 10;
    pub const SHIELD: u8 = 11;
    pub const INFO: u8 = 12;
    pub const ARROW_LEFT: u8 = 13;
    pub const FILE_TEXT: u8 = 14;
    pub const PLUS: u8 = 15;
    pub const LOCK: u8 = 16;
    pub const COPY: u8 = 17;
    pub const RESTORE: u8 = 18;
    pub const COUNT: u8 = 19;
}

pub struct Icons;

const ICONS: &[(&str, &[u8])] = &[
    (
        "icons/minus.svg",
        include_bytes!("../assets/icons/minus.svg"),
    ),
    (
        "icons/square.svg",
        include_bytes!("../assets/icons/square.svg"),
    ),
    ("icons/x.svg", include_bytes!("../assets/icons/x.svg")),
    (
        "icons/search.svg",
        include_bytes!("../assets/icons/search.svg"),
    ),
    (
        "icons/grid-2x2.svg",
        include_bytes!("../assets/icons/grid-2x2.svg"),
    ),
    (
        "icons/panel-left.svg",
        include_bytes!("../assets/icons/panel-left.svg"),
    ),
    (
        "icons/ellipsis.svg",
        include_bytes!("../assets/icons/ellipsis.svg"),
    ),
    (
        "icons/sliders-horizontal.svg",
        include_bytes!("../assets/icons/sliders-horizontal.svg"),
    ),
    (
        "icons/palette.svg",
        include_bytes!("../assets/icons/palette.svg"),
    ),
    (
        "icons/keyboard.svg",
        include_bytes!("../assets/icons/keyboard.svg"),
    ),
    (
        "icons/folder.svg",
        include_bytes!("../assets/icons/folder.svg"),
    ),
    (
        "icons/shield-check.svg",
        include_bytes!("../assets/icons/shield-check.svg"),
    ),
    ("icons/info.svg", include_bytes!("../assets/icons/info.svg")),
    (
        "icons/arrow-left.svg",
        include_bytes!("../assets/icons/arrow-left.svg"),
    ),
    (
        "icons/file-text.svg",
        include_bytes!("../assets/icons/file-text.svg"),
    ),
    ("icons/plus.svg", include_bytes!("../assets/icons/plus.svg")),
    (
        "icons/lock-keyhole.svg",
        include_bytes!("../assets/icons/lock-keyhole.svg"),
    ),
    ("icons/copy.svg", include_bytes!("../assets/icons/copy.svg")),
    // Window gesture used by the maximize control while the window is zoomed.
    (
        "icons/restore.svg",
        include_bytes!("../assets/icons/restore.svg"),
    ),
];

impl AssetSource for Icons {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        if path == APP_ICON {
            return Ok(Some(Cow::Borrowed(include_bytes!("../assets/icon.svg"))));
        }
        if path == MARK {
            return Ok(Some(Cow::Borrowed(include_bytes!("../assets/mark.svg"))));
        }
        Ok(ICONS
            .iter()
            .find(|(name, _)| *name == path)
            .map(|(_, bytes)| Cow::Borrowed(*bytes)))
    }

    fn list(&self, path: &str) -> anyhow::Result<Vec<SharedString>> {
        let mut names: Vec<SharedString> = ICONS
            .iter()
            .filter(|(name, _)| name.starts_with(path))
            .map(|(name, _)| SharedString::from(*name))
            .collect();
        for asset in [APP_ICON, MARK] {
            if asset.starts_with(path) {
                names.push(SharedString::from(asset));
            }
        }
        Ok(names)
    }
}

/// Tinted single-colour interface glyph (18pt grid; window controls use 16pt).
pub fn icon(kind: u8, ink: u32) -> impl IntoElement {
    svg()
        .path(ICONS.get(usize::from(kind)).unwrap_or(&ICONS[6]).0)
        .size(px(if kind <= icons::X { 16. } else { 18. }))
        .flex_shrink_0()
        .text_color(rgb(ink))
}

/// Tinted Eye of Horus. `size` is the drawn square in points.
pub fn mark(size: f32, ink: u32) -> impl IntoElement {
    svg()
        .path(MARK)
        .size(px(size))
        .flex_shrink_0()
        .text_color(rgb(ink))
}

/// Brand lockup: app mark plus wordmark, used at the top of the rail and on Home.
pub fn brand(size: f32, dark: bool) -> impl IntoElement {
    let palette = design::Palette::new(dark);
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .child(mark(size, palette.ink))
        .child(
            div()
                .text_size(px(13.))
                .line_height(px(18.))
                .text_color(rgb(palette.ink))
                .child("Holonomy"),
        )
}

pub fn controls(ink: u32, window: &Window, cx: &mut Context<NativeHome>) -> gpui::Div {
    let mut controls = div().flex().items_center().gap_1().flex_shrink_0();
    for (id, kind) in [
        ("window-minimize", icons::MINUS),
        ("window-maximize", icons::SQUARE),
        ("window-close", icons::X),
    ] {
        controls = controls.child(
            super::button(id, "")
                .w(px(32.))
                .child(icon(
                    if kind == icons::SQUARE && window.is_maximized() {
                        icons::RESTORE
                    } else {
                        kind
                    },
                    ink,
                ))
                .on_click(cx.listener(move |owner, _, window, cx| {
                    match kind {
                        icons::MINUS => window.minimize_window(),
                        icons::SQUARE => window.zoom_window(),
                        _ => {
                            if owner.save() {
                                window.remove_window();
                            }
                        }
                    }
                    cx.stop_propagation();
                    cx.notify();
                })),
        );
    }
    controls
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_are_embedded_svg_assets_not_external_resources() {
        for (name, bytes) in ICONS {
            let source = std::str::from_utf8(bytes).unwrap();
            assert!(name.starts_with("icons/"));
            assert!(source.contains("viewBox=\"0 0 24 24\""));
            assert!(source.contains("stroke-linecap=\"round\""));
            assert!(!source.contains("href=") && !source.contains("<script"));
            assert!(Icons.load(name).unwrap().is_some());
        }
        assert!(Icons.load("/etc/passwd").unwrap().is_none());
        assert!(Icons.load("icon.png").unwrap().is_none());
    }

    #[test]
    fn named_icon_kinds_stay_in_sync_with_the_table() {
        assert_eq!(usize::from(icons::COUNT), ICONS.len());
        assert_eq!(icons::RESTORE, icons::COUNT - 1);
    }

    #[test]
    fn chrome_mark_is_embedded_tinted_geometry() {
        let bytes = Icons.load(MARK).unwrap().unwrap();
        let source = std::str::from_utf8(&bytes).unwrap();
        assert!(source.contains("viewBox=\"0 0 24 24\""));
        assert!(source.contains("currentColor"));
        assert!(!source.contains("<script") && !source.contains("href="));
        assert!(Icons
            .list("mark")
            .unwrap()
            .iter()
            .any(|name| name.as_ref() == MARK));
    }

    #[test]
    fn app_mark_is_embedded_and_script_free() {
        let bytes = Icons.load(APP_ICON).unwrap().unwrap();
        let source = std::str::from_utf8(&bytes).unwrap();
        assert!(source.contains("viewBox=\"0 0 520 520\""));
        assert!(source.contains("<title>Holonomy</title>"));
        assert!(!source.contains("<script") && !source.contains("href="));
        assert!(Icons
            .list("icon")
            .unwrap()
            .iter()
            .any(|name| name.as_ref() == "icon.svg"));
    }
}
