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
                result.dark = value == "true";
            } else if let Some(value) = line.strip_prefix("shortcut.") {
                if let Some((id, chord)) = value.split_once('=') {
                    result.shortcuts.0.push((id.into(), chord.into()));
                }
            } else if let Some(value) = line.strip_prefix("sidebar_hidden=") {
                result.sidebar_hidden = value == "true";
            } else if let Some(value) = line.strip_prefix("show_formatting=") {
                result.show_formatting = value == "true";
            } else if let Some(value) = line.strip_prefix("home_grid=") {
                result.home_grid = value != "false";
            } else if let Some(value) = line.strip_prefix("sort_descending=") {
                result.sort_descending = value == "true";
            } else if let Some(value) = line.strip_prefix("hide_hidden=") {
                result.hide_hidden = value != "false";
            } else if let Some(value) = line.strip_prefix("sidebar_width=") {
                result.sidebar_width = value
                    .parse::<f32>()
                    .ok()
                    .filter(|v| v.is_finite() && (160.0..=400.0).contains(v));
            }
        }
        let mut checked = result.shortcuts.clone();
        for (id, chord) in &result.shortcuts.0 {
            if checked.assign(id, chord).is_err() {
                result.shortcuts = Default::default();
                break;
            }
        }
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
        self.save_to(&path)
    }

    fn save_to(&self, path: &std::path::Path) -> std::io::Result<()> {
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
            writeln!(
                file,
                "version=1\ndark={}\nsidebar_width={}",
                self.dark,
                self.sidebar_width
                    .map(|v| v.to_string())
                    .unwrap_or_default()
            )?;
            writeln!(file, "sidebar_hidden={}\nshow_formatting={}\nhome_grid={}\nsort_descending={}\nhide_hidden={}", self.sidebar_hidden, self.show_formatting, self.home_grid, self.sort_descending, self.hide_hidden)?;
            for (id, chord) in &self.shortcuts.0 {
                writeln!(file, "shortcut.{id}={chord}")?;
            }
            file.sync_all()?;
            drop(file);
            std::fs::rename(&temporary, path)
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(temporary);
        }
        result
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
    fn preferences_are_bounded_and_versioned() {
        assert!(Preferences::parse("version=1\ndark=true\nsidebar_width=250\n").dark);
        for value in ["NaN", "inf", "159", "401", "invalid"] {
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
