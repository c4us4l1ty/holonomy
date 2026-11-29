//! Embedded Lucide SVGs (ISC): consistent curves, round caps and a 24-unit grid.
//! No filesystem or network asset lookup. See LICENSES/lucide-ISC.txt.
use super::{button, NativeHome};
use gpui::{div, prelude::*, px, rgb, svg, AssetSource, Context, SharedString, Window};
use std::borrow::Cow;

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
];

impl AssetSource for Icons {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        Ok(ICONS
            .iter()
            .find(|(name, _)| *name == path)
            .map(|(_, bytes)| Cow::Borrowed(*bytes)))
    }

    fn list(&self, path: &str) -> anyhow::Result<Vec<SharedString>> {
        Ok(ICONS
            .iter()
            .filter(|(name, _)| name.starts_with(path))
            .map(|(name, _)| SharedString::from(*name))
            .collect())
    }
}

pub fn icon(kind: u8, ink: u32) -> impl IntoElement {
    svg()
        .path(ICONS.get(usize::from(kind)).unwrap_or(&ICONS[6]).0)
        .size(px(if kind <= 2 { 16. } else { 18. }))
        .flex_shrink_0()
        .text_color(rgb(ink))
}

pub fn controls(ink: u32, window: &Window, cx: &mut Context<NativeHome>) -> gpui::Div {
    let mut controls = div().flex().items_center().gap_1().flex_shrink_0();
    for (id, kind) in [
        ("window-minimize", 0),
        ("window-maximize", 1),
        ("window-close", 2),
    ] {
        controls = controls.child(
            button(id, "")
                .w(px(32.))
                .child(icon(
                    if kind == 1 && window.is_maximized() {
                        17
                    } else {
                        kind
                    },
                    ink,
                ))
                .on_click(cx.listener(move |owner, _, window, cx| {
                    match kind {
                        0 => window.minimize_window(),
                        1 => window.zoom_window(),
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
    }
}
