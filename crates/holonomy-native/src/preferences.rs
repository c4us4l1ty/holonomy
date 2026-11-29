//! Versioned shell-only preferences. Never store paths, keys, queries or document text.
use std::path::PathBuf;

#[derive(Default)]
pub struct Preferences {
    pub dark: bool,
    pub sidebar_width: Option<f32>,
}

impl Preferences {
    pub fn parse(text: &str) -> Self {
        let mut result = Self::default();
        if text.len() > 256 || !text.starts_with("version=1\n") {
            return result;
        }
        for line in text.lines().skip(1) {
            if let Some(value) = line.strip_prefix("dark=") {
                result.dark = value == "true";
            } else if let Some(value) = line.strip_prefix("sidebar_width=") {
                result.sidebar_width = value
                    .parse::<f32>()
                    .ok()
                    .filter(|v| v.is_finite() && (160.0..=400.0).contains(v));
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
        if file.take(257).read_to_string(&mut text).is_err() {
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
            file.sync_all()?;
            drop(file);
            std::fs::rename(&temporary, &path)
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
            Preferences {
                dark,
                sidebar_width: Some(256.),
            }
            .save_to(&path)
            .unwrap();
            let loaded = Preferences::parse(&std::fs::read_to_string(&path).unwrap());
            assert_eq!(loaded.dark, dark);
            assert_eq!(loaded.sidebar_width, Some(256.));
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
        assert!(Preferences::parse(&"x".repeat(257)).sidebar_width.is_none());
    }
}
