//! What the desktop shows for a Holonomy window: its class, and its icon.
//!
//! GPUI 0.2.2 has no window-icon API (`WindowOptions` has no icon field and `Window` has no
//! setter), so `icon.svg` was packaged and tested but never reached a window manager: docks,
//! taskbars and alt-tab lists painted a generic placeholder for a titled Holonomy window.
//! Two independent mechanisms close that gap:
//!
//! * [`APP_ID`] goes to `WindowOptions::app_id`, which the X11 backend writes as `WM_CLASS`.
//!   A shell that matches the class against `packaging/linux/holonomy.desktop` resolves
//!   `Icon=holonomy` from the hicolor theme (`scripts/install-desktop-entry.sh` installs
//!   both). This is also the only route on Wayland, where a client never writes icons.
//! * [`install`] writes the EWMH `_NET_WM_ICON` property on the process's own top-level
//!   window, so window managers that read the property directly show the icon whether or
//!   not a desktop entry is installed.
//!
//! The pixels are `icon.svg` rasterized by `scripts/gen-app-icons.py` at the two sizes below;
//! nothing is decoded, scaled or read from disk at run time.

#[cfg(target_os = "linux")]
use x11rb::connection::Connection as _;
#[cfg(target_os = "linux")]
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _, PropMode, Window};
// `change_property*` are the typed helpers, which live on the wrapper trait rather than on
// `xproto::ConnectionExt` (that one carries the generated requests).
#[cfg(target_os = "linux")]
use x11rb::wrapper::ConnectionExt as _;

/// Window-manager class, desktop-entry `StartupWMClass`, and the `Icon=` stem.
pub const APP_ID: &str = "Holonomy";

/// Sizes of the embedded rasters, smallest first.
pub const ICON_SIZES: [u32; 2] = [64, 128];

const ICON_64: &[u8] = include_bytes!("../assets/app-icon-64.rgba");
const ICON_128: &[u8] = include_bytes!("../assets/app-icon-128.rgba");

/// The embedded `icon.svg` rasters as `(width, height, straight-alpha RGBA, top-left origin)`.
pub fn embedded_icons() -> [(u32, u32, &'static [u8]); 2] {
    [
        (ICON_SIZES[0], ICON_SIZES[0], ICON_64),
        (ICON_SIZES[1], ICON_SIZES[1], ICON_128),
    ]
}

/// The `_NET_WM_ICON` payload: one `width, height, 0xAARRGGBB…` block per image.
///
/// The window-manager spec stores each pixel as a 32-bit ARGB cardinal, so the value is the
/// numeric ARGB word rather than the bytes in memory order. Several images may share the
/// property; readers pick the closest size instead of scaling a single bitmap.
pub fn icon_property(images: &[(u32, u32, &[u8])]) -> Vec<u32> {
    let words: usize = images
        .iter()
        .map(|(width, height, _)| 2 + (*width as usize) * (*height as usize))
        .sum();
    let mut property = Vec::with_capacity(words);
    for (width, height, rgba) in images {
        assert_eq!(
            rgba.len(),
            (*width as usize) * (*height as usize) * 4,
            "icon pixels must match the declared size"
        );
        property.push(*width);
        property.push(*height);
        property.extend(
            rgba.chunks_exact(4)
                // r, g, b, a -> 0xAARRGGBB
                .map(|pixel| u32::from_be_bytes([pixel[3], pixel[0], pixel[1], pixel[2]])),
        );
    }
    property
}

/// Point the process's own X11 window at the embedded icon, off the UI thread.
///
/// Best effort by design: a Wayland session, a missing display, or a window the server never
/// shows all end the same way — Holonomy starts without a window icon instead of failing.
#[cfg(target_os = "linux")]
pub fn install() {
    let _ = std::thread::Builder::new()
        .name("window-icon".into())
        .spawn(|| {
            let _ = publish();
        });
}

/// Nothing to publish: the macOS and Windows backends own their icon channel.
#[cfg(not(target_os = "linux"))]
pub fn install() {}

/// How a managed window is nested: the client inside a frame the manager reparented. An
/// unmanaged session (Xvfb, no window manager) exposes the client directly under the root.
#[cfg(target_os = "linux")]
const WALK_DEPTH: u8 = 3;

/// How long to wait for the window the UI thread is creating, in tenths of a second.
///
/// A cold debug start on a loaded hosted runner can spend longer than three seconds
/// before the toolkit maps its window. Giving up that early left the placeholder icon
/// in place for the whole session, so the budget outlasts the native drill's own wait.
#[cfg(target_os = "linux")]
const WAIT_TENTHS: u8 = 250;

/// The atoms this module needs by name.
#[cfg(target_os = "linux")]
struct Atoms {
    /// `_NET_WM_ICON`: the icon property itself.
    icon: u32,
    /// `_NET_WM_PID`: the direct answer to "is this window ours?".
    pid: u32,
    /// `_NET_WM_NAME`: the title, when the toolkit publishes no legacy `WM_NAME`.
    name: u32,
}

/// Write `_NET_WM_ICON` on every top-level window this process owns.
#[cfg(target_os = "linux")]
fn publish() -> Result<(), Box<dyn std::error::Error>> {
    let (connection, screen) = x11rb::connect(None)?;
    let root = connection
        .setup()
        .roots
        .get(screen)
        .ok_or("display has no screen")?
        .root;
    let intern = |name: &[u8]| -> Result<u32, Box<dyn std::error::Error>> {
        Ok(connection.intern_atom(false, name)?.reply()?.atom)
    };
    let atoms = Atoms {
        icon: intern(b"_NET_WM_ICON")?,
        pid: intern(b"_NET_WM_PID")?,
        name: intern(b"_NET_WM_NAME")?,
    };
    let property = icon_property(&embedded_icons());
    let own_pid = std::process::id();
    // The window is created and mapped by the UI thread, so wait for it briefly instead of
    // racing it. A window manager that never sees the window simply keeps its own icon.
    for _ in 0..WAIT_TENTHS {
        if mark_owned_windows(&connection, root, &atoms, &property, own_pid) > 0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    // Property writes are unchecked requests. This round trip sends them to the server before
    // the connection is dropped; without it a buffered write could vanish and the window would
    // keep the placeholder the whole change exists to replace.
    connection
        .intern_atom(false, &b"_NET_WM_ICON"[..])?
        .reply()?;
    Ok(())
}

/// Mark our windows and report how many were found.
#[cfg(target_os = "linux")]
fn mark_owned_windows(
    connection: &impl x11rb::connection::Connection,
    window: Window,
    atoms: &Atoms,
    property: &[u32],
    own_pid: u32,
) -> usize {
    let mut marked = 0;
    let mut level = vec![window];
    for _ in 0..WALK_DEPTH {
        let mut next = Vec::new();
        for parent in level {
            for child in children(connection, parent) {
                if belongs_to_us(connection, child, atoms, own_pid)
                    && write_identity(connection, child, atoms.icon, property)
                {
                    marked += 1;
                }
                next.push(child);
            }
        }
        level = next;
    }
    marked
}

/// Children of `window`, or none when another client dropped it mid-walk. Other clients own
/// these windows; a window that disappears is one to skip, not a reason to give up.
#[cfg(target_os = "linux")]
fn children(connection: &impl x11rb::connection::Connection, window: Window) -> Vec<Window> {
    connection
        .query_tree(window)
        .ok()
        .and_then(|cookie| cookie.reply().ok())
        .map(|reply| reply.children)
        .unwrap_or_default()
}

/// Write the window's class and icon; whether the server accepted both.
///
/// The class is written here as well as through `WindowOptions::app_id`, so grouping and the
/// desktop-entry match do not depend on what the toolkit chose to publish.
#[cfg(target_os = "linux")]
fn write_identity(
    connection: &impl x11rb::connection::Connection,
    window: Window,
    atom: u32,
    property: &[u32],
) -> bool {
    let class = connection.change_property8(
        PropMode::REPLACE,
        window,
        AtomEnum::WM_CLASS,
        AtomEnum::STRING,
        &window_class(),
    );
    let icon = connection.change_property32(
        PropMode::REPLACE,
        window,
        atom,
        AtomEnum::CARDINAL,
        property,
    );
    class.is_ok() && icon.is_ok()
}

/// `WM_CLASS` as ICCCM wants it: instance, then class, both nul-terminated.
pub fn window_class() -> Vec<u8> {
    let mut class = Vec::with_capacity(APP_ID.len() * 2 + 2);
    class.extend_from_slice(APP_ID.as_bytes());
    class.push(0);
    class.extend_from_slice(APP_ID.as_bytes());
    class.push(0);
    class
}

/// Whether `window` is this process's own: its `_NET_WM_PID`, else the class or title that
/// this crate sets. Toolkits differ on publishing the pid, so neither signal stands alone.
#[cfg(target_os = "linux")]
fn belongs_to_us(
    connection: &impl x11rb::connection::Connection,
    window: Window,
    atoms: &Atoms,
    own_pid: u32,
) -> bool {
    let pid = connection
        .get_property(false, window, atoms.pid, AtomEnum::CARDINAL, 0, 1)
        .ok()
        .and_then(|cookie| cookie.reply().ok())
        .and_then(|reply| reply.value32().and_then(|mut words| words.next()));
    if pid == Some(own_pid) {
        return true;
    }
    // `WM_CLASS` is `instance\0class\0`, and every name this crate sets starts with the app
    // id, so a prefix match is the window's own identity rather than a guess. The three names
    // cover toolkits that publish only the legacy or only the EWMH title.
    let names = [
        u32::from(AtomEnum::WM_CLASS),
        u32::from(AtomEnum::WM_NAME),
        atoms.name,
    ];
    names
        .into_iter()
        .any(|atom| starts_with_our_id(connection, window, atom))
}

/// Whether the window's property begins with this app's id.
#[cfg(target_os = "linux")]
fn starts_with_our_id(
    connection: &impl x11rb::connection::Connection,
    window: Window,
    atom: u32,
) -> bool {
    text(connection, window, atom).is_some_and(|value| value.starts_with(APP_ID.as_bytes()))
}

/// A property's raw bytes, or none when the window does not carry it.
#[cfg(target_os = "linux")]
fn text(
    connection: &impl x11rb::connection::Connection,
    window: Window,
    atom: u32,
) -> Option<Vec<u8>> {
    Some(
        connection
            .get_property(false, window, atom, AtomEnum::ANY, 0, 256)
            .ok()?
            .reply()
            .ok()?
            .value,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_rasters_match_their_declared_sizes() {
        for (width, height, rgba) in embedded_icons() {
            assert_eq!(width, height);
            assert!(ICON_SIZES.contains(&width));
            assert_eq!(rgba.len(), (width * height) as usize * 4);
            // The artwork is a squircle on transparent paper: a transparent corner, an
            // opaque centre, and the collage's colours in between rather than a flat mask.
            assert_eq!(rgba[3], 0, "{width}px top-left corner is transparent");
            let centre = ((height / 2 * width + width / 2) * 4) as usize;
            assert_eq!(rgba[centre + 3], 255, "{width}px centre is opaque");
            let colours: std::collections::HashSet<[u8; 3]> = rgba
                .chunks_exact(4)
                .filter(|pixel| pixel[3] == 255)
                .map(|pixel| [pixel[0], pixel[1], pixel[2]])
                .collect();
            assert!(colours.len() > 64, "{width}px carries the collage");
        }
    }

    #[test]
    fn icon_property_follows_the_window_manager_layout() {
        let images = embedded_icons();
        let property = icon_property(&images);
        assert_eq!(
            property.len(),
            images
                .iter()
                .map(|(width, height, _)| 2 + (width * height) as usize)
                .sum::<usize>()
        );
        let mut start = 0;
        for (width, height, rgba) in images {
            assert_eq!((property[start], property[start + 1]), (width, height));
            for (index, pixel) in rgba.chunks_exact(4).enumerate() {
                let expected = u32::from(pixel[3]) << 24
                    | u32::from(pixel[0]) << 16
                    | u32::from(pixel[1]) << 8
                    | u32::from(pixel[2]);
                assert_eq!(property[start + 2 + index], expected);
            }
            // A transparent corner proves alpha landed in the high byte, not the low one.
            assert_eq!(property[start + 2], 0);
            start += 2 + (width * height) as usize;
        }
    }

    #[test]
    fn window_class_is_the_instance_and_class_pair() {
        assert_eq!(window_class(), &b"Holonomy\0Holonomy\0"[..]);
    }

    #[test]
    fn app_id_is_a_stable_window_class_token() {
        assert!(!APP_ID.is_empty());
        assert!(APP_ID.bytes().all(|byte| byte.is_ascii_alphanumeric()));
        assert_eq!(APP_ID, "Holonomy");
    }
}
