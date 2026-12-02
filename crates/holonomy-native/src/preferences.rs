//! Versioned shell-only preferences. Never store paths, keys, queries or document text.
use std::path::PathBuf;

#[derive(Clone)]
pub struct Preferences {
    pub dark: bool,
    pub sidebar_width: Option<f32>,
    pub shortcuts: crate::shortcuts::Shortcuts,
    pub sidebar_hidden: bool,
    pub show_formatting: bool,
    pub home_grid: bool,
    pub sort_descending: bool,
    pub hide_hidden: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            dark: false,
            sidebar_width: None,
            shortcuts: Default::default(),
            sidebar_hidden: false,
            show_formatting: false,
            home_grid: true,
            sort_descending: false,
            hide_hidden: true,
        }
    }
}

impl Preferences {
    pub fn parse(text: &str) -> Self {
        let mut result = Self::default();
        if text.len() > 8192 || !text.starts_with("version=1\n") {
            return result;
        }
        for line in text.lines().skip(1) {
            if let Some(value) = line.strip_prefix("dark=") {
                if let Some(flag) = parse_flag(value) {
                    result.dark = flag;
                }
            } else if let Some(value) = line.strip_prefix("shortcut.") {
                if let Some((id, chord)) = value.split_once('=') {
                    result.shortcuts.0.push((id.into(), chord.into()));
                }
            } else if let Some(value) = line.strip_prefix("sidebar_hidden=") {
                if let Some(flag) = parse_flag(value) {
                    result.sidebar_hidden = flag;
                }
            } else if let Some(value) = line.strip_prefix("show_formatting=") {
                if let Some(flag) = parse_flag(value) {
                    result.show_formatting = flag;
                }
            } else if let Some(value) = line.strip_prefix("home_grid=") {
                if let Some(flag) = parse_flag(value) {
                    result.home_grid = flag;
                }
            } else if let Some(value) = line.strip_prefix("sort_descending=") {
                if let Some(flag) = parse_flag(value) {
                    result.sort_descending = flag;
                }
            } else if let Some(value) = line.strip_prefix("hide_hidden=") {
                if let Some(flag) = parse_flag(value) {
                    result.hide_hidden = flag;
                }
            } else if let Some(value) = line.strip_prefix("sidebar_width=") {
                result.sidebar_width = value
                    .parse::<f32>()
                    .ok()
                    .filter(|v| v.is_finite() && sidebar_bounds().contains(v));
            }
        }
        // Drop only the rows that no longer describe a usable binding. One stale or colliding line
        // (an action removed from the catalog, a hand-edited chord, two actions on one key) must not
        // silently reset every other shortcut the user chose.
        let mut checked = crate::shortcuts::Shortcuts::default();
        let mut accepted: Vec<(String, String)> = Vec::new();
        for (id, chord) in std::mem::take(&mut result.shortcuts.0) {
            if checked.assign(&id, &chord).is_ok() {
                accepted.retain(|(existing, _)| *existing != id);
                accepted.push((id, chord));
            }
        }
        result.shortcuts.0 = accepted;
        result
    }

    fn path() -> Option<PathBuf> {
        let root = if cfg!(target_os = "windows") {
            std::env::var_os("APPDATA").map(PathBuf::from)
        } else if cfg!(target_os = "macos") {
            std::env::var_os("HOME")
                .map(|home| PathBuf::from(home).join("Library/Application Support"))
        } else {
            std::env::var_os("XDG_CONFIG_HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .or_else(|| {
                    std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config"))
                })
        }?;
        Some(root.join("holonomy").join("native-preferences-v1"))
    }

    pub fn load() -> Self {
        use std::io::Read;
        let Some(path) = Self::path() else {
            return Self::default();
        };
        let Ok(file) = std::fs::File::open(path) else {
            return Self::default();
        };
        let mut text = String::new();
        if file.take(8193).read_to_string(&mut text).is_err() {
            return Self::default();
        }
        Self::parse(&text)
    }

    pub fn save(&self) -> std::io::Result<()> {
        let Some(path) = Self::path() else {
            return Err(std::io::Error::other("No configuration directory"));
        };
        // Every toggle saves; most saves rewrite bytes that are already on disk. Remember the last
        // text this process wrote and skip rewrite-and-rename entirely when nothing changed.
        static LAST_SAVED: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
        let rendered = self.render();
        let mut last = LAST_SAVED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if last.as_deref() == Some(rendered.as_str()) {
            return Ok(());
        }
        self.save_text(&path, &rendered)?;
        *last = Some(rendered);
        Ok(())
    }

    fn render(&self) -> String {
        use std::fmt::Write as _;
        let mut text = format!(
            "version=1\ndark={}\nsidebar_width={}\n",
            self.dark,
            self.sidebar_width
                .map(|v| v.to_string())
                .unwrap_or_default()
        );
        let _ = writeln!(
            text,
            "sidebar_hidden={}\nshow_formatting={}\nhome_grid={}\nsort_descending={}\nhide_hidden={}",
            self.sidebar_hidden, self.show_formatting, self.home_grid, self.sort_descending, self.hide_hidden
        );
        for (id, chord) in &self.shortcuts.0 {
            let _ = writeln!(text, "shortcut.{id}={chord}");
        }
        text
    }

    /// Test-only entry point: production saves go through [`Preferences::save`], which skips
    /// rewrites of unchanged text.
    #[cfg(test)]
    fn save_to(&self, path: &std::path::Path) -> std::io::Result<()> {
        self.save_text(path, &self.render())
    }

    fn save_text(&self, path: &std::path::Path, text: &str) -> std::io::Result<()> {
        use std::io::Write;
        std::fs::create_dir_all(path.parent().unwrap())?;
        // Exclusive temporary file: never follow an existing file or symlink.
        let temporary = path.with_extension(format!("{}.tmp", std::process::id()));
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temporary)?;
        let result = (|| {
            file.write_all(text.as_bytes())?;
            // No fsync: these are rebuildable interface flags, never secrets, and a synchronous
            // flush on the UI thread stalls the very toggle that triggered it. The rename below
            // still keeps readers from ever seeing a half-written file.
            drop(file);
            std::fs::rename(&temporary, path)
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(temporary);
        }
        result
    }
}

/// The rail widths a user can actually produce; a stored value outside this did not come from
/// the splitter, so it is dropped instead of being snapped to some other width.
fn sidebar_bounds() -> std::ops::RangeInclusive<f32> {
    crate::design::SIDEBAR_MIN..=crate::design::SIDEBAR_MAX
}

fn parse_flag(value: &str) -> Option<bool> {
    match value {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restart_roundtrip_and_replacement() {
        let directory =
            std::env::temp_dir().join(format!("holonomy-shell-prefs-{}", std::process::id()));
        std::fs::create_dir(&directory).unwrap();
        let path = directory.join("preferences");
        for dark in [false, true] {
            let mut shortcuts = crate::shortcuts::Shortcuts::default();
            shortcuts.assign("save", "shift+s").unwrap();
            Preferences {
                dark,
                sidebar_width: Some(256.),
                shortcuts,
                show_formatting: true,
                home_grid: false,
                ..Preferences::default()
            }
            .save_to(&path)
            .unwrap();
            let loaded = Preferences::parse(&std::fs::read_to_string(&path).unwrap());
            assert_eq!(loaded.dark, dark);
            assert_eq!(loaded.sidebar_width, Some(256.));
            assert_eq!(loaded.shortcuts.translate("shift+s"), "s");
            assert_eq!(loaded.shortcuts.translate("s"), "unassigned");
            assert!(loaded.show_formatting);
            assert!(!loaded.home_grid);
        }
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn one_unusable_shortcut_never_resets_the_others() {
        let parsed = Preferences::parse(
            "version=1\nshortcut.save=shift+s\nshortcut.find=not-a-chord\nshortcut.history=k\n",
        );
        assert_eq!(parsed.shortcuts.translate("shift+s"), "s");
        assert_eq!(parsed.shortcuts.binding("find"), "f");
        assert_eq!(parsed.shortcuts.binding("history"), "k");

        // A stored collision keeps the row that survived validation and leaves the other action on
        // its catalog default instead of discarding the whole catalog.
        let collided =
            Preferences::parse("version=1\nshortcut.save=k\nshortcut.open=k\nshortcut.history=l\n");
        assert_eq!(collided.shortcuts.binding("save"), "k");
        assert_eq!(collided.shortcuts.binding("open"), "o");
        assert_eq!(collided.shortcuts.binding("history"), "l");
    }

    #[test]
    fn malformed_flags_keep_the_documented_default() {
        let parsed = Preferences::parse("version=1\nhome_grid=yes\nhide_hidden=1\ndark=TRUEE\n");
        assert!(parsed.home_grid);
        assert!(parsed.hide_hidden);
        assert!(!parsed.dark);
        let parsed = Preferences::parse("version=1\nhome_grid=false\nhide_hidden=false\n");
        assert!(!parsed.home_grid);
        assert!(!parsed.hide_hidden);
    }

    #[test]
    fn preferences_are_bounded_and_versioned() {
        assert!(Preferences::parse("version=1\ndark=true\nsidebar_width=250\n").dark);
        // The splitter and this parser must agree on the range: a width the drag can reach in
        // one session is the width the next session opens with. Both ends are named through
        // the constants the drag clamps to, so the two rules cannot drift apart again.
        for width in [crate::design::SIDEBAR_MIN, crate::design::SIDEBAR_MAX] {
            assert!(
                Preferences::parse(&format!("version=1\nsidebar_width={width}\n"))
                    .sidebar_width
                    .is_some()
            );
        }
        for width in [
            crate::design::SIDEBAR_MIN - 1.,
            crate::design::SIDEBAR_MAX + 1.,
        ] {
            assert!(
                Preferences::parse(&format!("version=1\nsidebar_width={width}\n"))
                    .sidebar_width
                    .is_none()
            );
        }
        for value in ["NaN", "inf", "invalid"] {
            assert!(
                Preferences::parse(&format!("version=1\nsidebar_width={value}\n"))
                    .sidebar_width
                    .is_none()
            );
        }
        assert!(!Preferences::parse("version=2\ndark=true\n").dark);
        assert!(Preferences::parse(&"x".repeat(8193))
            .sidebar_width
            .is_none());
    }
}
