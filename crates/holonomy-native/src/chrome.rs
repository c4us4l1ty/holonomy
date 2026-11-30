//! Embedded interface icons (Lucide, ISC) and the Holonomy app mark.
//! Everything is compiled in: no filesystem or network asset lookup.
//! See LICENSES/lucide-ISC.txt and THIRD_PARTY.md.
use super::{design, NativeHome};
use gpui::{
    div, img, prelude::*, px, rgb, svg, AssetSource, Context, ImageSource, RenderImage,
    SharedString, Window,
};
use std::borrow::Cow;
use std::sync::{Arc, OnceLock};

/// The Holonomy app icon vector source (`icon.svg`, 520×520 paper-collage Eye of
/// Horus). The window mark and the shell chrome use the tinted `MARK` below; this
/// file is the packaging source of truth.
pub const APP_ICON: &str = "icon.svg";

/// The same artwork as a 256×256 raster. A tinted `svg()` cannot carry a collage, and
/// this build cannot decode one at run time, so the About page hands GPUI a
/// pre-decoded texture (`app_icon_texture()`). `scripts/gen-app-icons.py` writes it
/// from `icon.svg`; it is byte-identical to the 256 px theme icon.
pub const APP_ICON_PNG: &str = "app-icon.png";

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
    pub const ARROW_UP: u8 = 19;
    pub const REFRESH_CW: u8 = 20;
    pub const COUNT: u8 = 21;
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
    (
        "icons/arrow-up.svg",
        include_bytes!("../assets/icons/arrow-up.svg"),
    ),
    (
        "icons/refresh-cw.svg",
        include_bytes!("../assets/icons/refresh-cw.svg"),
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
        if path == APP_ICON_PNG {
            return Ok(Some(Cow::Borrowed(include_bytes!(
                "../assets/app-icon.png"
            ))));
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
        for asset in [APP_ICON, APP_ICON_PNG, MARK] {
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

/// The real product artwork, painted as a decoded texture.
///
/// `svg()` only paints a tinted mask, which would flatten the collage, and the
/// asset-loader route (`img("app-icon.png")`) paints nothing in this app: the
/// request never reaches the screen and this build installs no logger to say why.
/// A `RenderImage` built here is handed over already decoded, so the only step left
/// is the one every glyph already uses — upload the texture and paint it.
pub fn app_icon(size: f32) -> impl IntoElement {
    img(ImageSource::Render(app_icon_texture())).size(px(size)).flex_shrink_0()
}

/// One colour channel, premultiplied against its alpha, as textures are stored.
fn premultiplied(channel: u8, alpha: u32) -> u8 {
    (u32::from(channel) * alpha / 255) as u8
}

/// The artwork as GPUI wants it: premultiplied BGRA, decoded once and cached.
fn app_icon_texture() -> Arc<RenderImage> {
    static TEXTURE: OnceLock<Arc<RenderImage>> = OnceLock::new();
    TEXTURE
        .get_or_init(|| {
            let decoded = image::load_from_memory_with_format(
                include_bytes!("../assets/app-icon.png"),
                image::ImageFormat::Png,
            )
            .expect("the embedded app icon is a PNG this build can decode")
            .into_rgba8();
            let (width, height) = decoded.dimensions();
            let mut pixels = decoded.into_raw();
            for pixel in pixels.chunks_exact_mut(4) {
                let alpha = u32::from(pixel[3]);
                let red = premultiplied(pixel[0], alpha);
                let green = premultiplied(pixel[1], alpha);
                let blue = premultiplied(pixel[2], alpha);
                pixel[0] = blue;
                pixel[1] = green;
                pixel[2] = red;
            }
            // `Frame` only ever carries an `RgbaImage`, so the buffer keeps that type
            // while its bytes are the BGRA above — exactly what `swap_rgba_pa_to_bgra`
            // leaves behind in GPUI's own loader.
            let buffer = image::ImageBuffer::from_raw(width, height, pixels)
                .expect("the decoded buffer keeps its dimensions");
            Arc::new(RenderImage::new([image::Frame::new(buffer)]))
        })
        .clone()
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

/// Truncate a label to a character budget with a real ellipsis.
///
/// A truncated `nowrap` label measures as its ellipsis glyph in this GPUI build, so a
/// rail row whose text overflows simply clips mid-word. The rail therefore elides the
/// filename itself, keeping both ends of a long name readable.
pub fn elide(text: &str, budget: usize) -> String {
    let count = text.chars().count();
    if count <= budget || budget < 7 {
        return text.to_string();
    }
    let keep = budget.saturating_sub(1);
    let head = keep.div_ceil(2);
    let tail = keep - head;
    let start: String = text.chars().take(head).collect();
    let end: String = text
        .chars()
        .skip(count.saturating_sub(tail))
        .collect::<String>();
    format!("{start}…{end}")
}

/// Character budget for a 13 pt rail label at `width`: the rail's 20 pt padding, the
/// row's 16 pt padding, the 18 pt glyph and its 9 pt gap, at roughly 6.9 pt per
/// character. Floored so a narrow rail still shows a recognisable head and tail.
pub fn rail_char_budget(width: f32) -> usize {
    let text = (width - 63.).max(48.);
    ((text / 6.9) as usize).max(9)
}

/// The 30 pt footer shared by the workspace and Settings: a muting event line on the
/// left, a scale/identity hint on the right. One builder so both screens agree.
pub fn status_bar(left: String, right: String, compact: bool, dark: bool) -> gpui::Div {
    let palette = design::Palette::new(dark);
    div()
        .h(px(design::shell::STATUS_H))
        .flex_shrink_0()
        .px(px(if compact { 12. } else { 16. }))
        .flex()
        .items_center()
        .justify_between()
        .gap_3()
        .border_t_1()
        .border_color(palette.hairline())
        .text_size(px(11.))
        .line_height(px(15.))
        .text_color(rgb(palette.muted))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(left),
        )
        .child(div().flex_shrink_0().whitespace_nowrap().child(right))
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
        assert_eq!(icons::REFRESH_CW, icons::COUNT - 1);
        assert_eq!(icons::ARROW_UP + 1, icons::REFRESH_CW);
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
    fn about_page_paints_the_raster_artwork() {
        let bytes = Icons.load(APP_ICON_PNG).unwrap().unwrap();
        // A real PNG with the committed square size: `app_icon_texture()` rejects
        // anything else at startup, and the drill would find no artwork on About.
        assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
        let width = u32::from_be_bytes(bytes[16..20].try_into().unwrap());
        let height = u32::from_be_bytes(bytes[20..24].try_into().unwrap());
        assert_eq!((width, height), (256, 256));
        assert!(bytes.len() > 32 * 1024, "the collage needs real bytes");
        // The screen decodes these bytes itself; prove the decoder accepts them.
        let decoded =
            image::load_from_memory_with_format(&bytes[..], image::ImageFormat::Png).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (256, 256));
        // Same artwork as the freedesktop 256 px theme icon, byte for byte, so the
        // dock, the window and the About page can never drift apart.
        assert_eq!(
            &bytes[..],
            include_bytes!("../../../packaging/linux/icons/hicolor/256x256/apps/holonomy.png")
                .as_slice()
        );
        assert!(Icons
            .list("app-icon")
            .unwrap()
            .iter()
            .any(|name| name.as_ref() == APP_ICON_PNG));
        // The tinted mark stays the chrome glyph; the raster is only for About.
        assert_ne!(APP_ICON, APP_ICON_PNG);
        assert_ne!(MARK, APP_ICON_PNG);
        // The texture the About page paints is that image, once, at its own size.
        let texture = app_icon_texture();
        assert_eq!(texture.frame_count(), 1);
        let size = texture.size(0);
        assert_eq!((size.width.0, size.height.0), (256, 256));
        assert_eq!(texture.as_bytes(0).unwrap().len(), 256 * 256 * 4);
    }

    #[test]
    fn rail_labels_elide_between_both_ends() {
        assert_eq!(elide("notes.wavefunction", 24), "notes.wavefunction");
        let short = elide("native-smoke.wavefunction", 18);
        assert_eq!(short.chars().count(), 18);
        assert!(short.contains('…'));
        assert!(short.starts_with("native-"));
        assert!(short.ends_with("wavefunction") || short.ends_with("n"));
        // Too narrow to elide meaningfully: show the head instead of one glyph.
        assert_eq!(elide("abcdefghij", 3), "abcdefghij");
    }

    #[test]
    fn rail_budgets_shrink_with_the_rail() {
        assert!(rail_char_budget(260.) > rail_char_budget(180.));
        assert!(rail_char_budget(80.) >= 9);
        // The default 186 pt rail leaves room for the fixture's document name.
        assert!(rail_char_budget(186.) >= 17);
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
