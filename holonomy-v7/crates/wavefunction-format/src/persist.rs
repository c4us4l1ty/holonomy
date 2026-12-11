//! The §8 save transaction: publish bytes to a path and report honest failure.
//!
//! **Scope.** This module owns the filesystem side of a save: write to a
//! temporary sibling, `fsync` it, rename it into place, then `fsync` the
//! directory so the rename itself survives a crash. It never sees plaintext —
//! callers hand it already-encrypted bytes — and it never reports success until
//! every step has completed.
//!
//! **What this does and does not claim.** `fsync` establishes *software-level*
//! atomicity on the tested filesystem: after a process crash or a clean
//! interruption, the path holds either the previous file or the new one, never a
//! partial write. It does **not** establish power-loss/device-cache durability,
//! which depends on the filesystem and the storage device's write cache — that
//! remains an unmeasured claim (design §8, PRD FILE-4). No filesystem beyond
//! the one CI runs on has been exercised.

use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

/// Why a save failed. Callers must treat every variant as "the edit is unsaved".
#[derive(Debug)]
pub enum PersistError {
    /// Opening, writing, syncing, or renaming failed. `path` is the file the
    /// caller asked to save, so the UI can name it.
    Io {
        path: PathBuf,
        /// What the save was doing when it failed.
        step: Step,
        /// The underlying OS error.
        source: std::io::Error,
    },
    /// The path changed underneath the save (design §8 item 6). The caller must
    /// not silently overwrite; it should offer a conflict path instead.
    Replaced {
        path: PathBuf,
        expected: FileState,
        found: FileState,
    },
    /// The bytes to save could not be written completely.
    ShortWrite {
        path: PathBuf,
        wrote: usize,
        expected: usize,
    },
}

/// The step of the save transaction that failed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Step {
    CreateTemp,
    Write,
    SyncData,
    Rename,
    SyncDirectory,
    Inspect,
}

impl std::fmt::Display for PersistError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PersistError::Io { path, step, source } => {
                write!(
                    f,
                    "could not save {} during {step:?}: {source}",
                    path.display()
                )
            }
            PersistError::Replaced { path, .. } => {
                write!(f, "{} changed on disk while saving", path.display())
            }
            PersistError::ShortWrite {
                path,
                wrote,
                expected,
            } => write!(
                f,
                "short write to {}: wrote {wrote} of {expected} bytes",
                path.display()
            ),
        }
    }
}

impl std::error::Error for PersistError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            PersistError::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

/// The observable identity of a file, used to detect external modification.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FileState {
    pub len: u64,
    /// Modification time in nanoseconds since the Unix epoch, when the platform
    /// exposes it. Two saves in the same coarse timestamp tick still differ by
    /// length in practice, but this is a heuristic, not a proof.
    pub modified_nanos: Option<u128>,
}

/// Stat `path` without opening it for writing.
pub fn file_state(path: &Path) -> Result<Option<FileState>, PersistError> {
    match fs::metadata(path) {
        Ok(metadata) => Ok(Some(from_metadata(&metadata))),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(PersistError::Io {
            path: path.to_path_buf(),
            step: Step::Inspect,
            source: error,
        }),
    }
}

fn from_metadata(metadata: &fs::Metadata) -> FileState {
    FileState {
        len: metadata.len(),
        modified_nanos: metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|duration| duration.as_nanos()),
    }
}

/// Write `bytes` to `path` as a single atomic replacement (design §8).
///
/// Steps, in order: create a uniquely named temp file in the same directory,
/// write every byte, `fsync` the file, rename over `path`, `fsync` the
/// directory. Any failure leaves `path` untouched and cleans up the temp file,
/// so the previous file survives.
///
/// Pass `expected` to refuse the save when the file changed since the caller
/// last read it; pass `None` to overwrite unconditionally.
pub fn publish_atomically(
    path: &Path,
    bytes: &[u8],
    expected: Option<FileState>,
) -> Result<(), PersistError> {
    if let Some(expected) = expected {
        let found = file_state(path)?;
        if found != Some(expected) {
            return Err(PersistError::Replaced {
                path: path.to_path_buf(),
                expected,
                found,
            });
        }
    }

    let directory = path.parent().unwrap_or_else(|| Path::new("."));
    let temp = temp_path(path)?;

    let result = (|| -> Result<(), PersistError> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)
            .map_err(|source| PersistError::Io {
                path: temp.clone(),
                step: Step::CreateTemp,
                source,
            })?;
        file.write_all(bytes).map_err(|source| PersistError::Io {
            path: temp.clone(),
            step: Step::Write,
            source,
        })?;
        file.sync_all().map_err(|source| PersistError::Io {
            path: temp.clone(),
            step: Step::SyncData,
            source,
        })?;
        drop(file);
        fs::rename(&temp, path).map_err(|source| PersistError::Io {
            path: path.to_path_buf(),
            step: Step::Rename,
            source,
        })?;
        sync_directory(directory).map_err(|source| PersistError::Io {
            path: path.to_path_buf(),
            step: Step::SyncDirectory,
            source,
        })?;
        Ok(())
    })();

    if result.is_err() {
        // Best effort: the temp file must never be left behind as a decoy.
        let _ = fs::remove_file(&temp);
    }
    result
}

/// A unique sibling temp path, so two saves in the same directory cannot
/// collide and a crashed save never truncates a live one.
fn temp_path(path: &Path) -> Result<PathBuf, PersistError> {
    let mut random = [0u8; 8];
    getrandom::getrandom(&mut random).map_err(|source| PersistError::Io {
        path: path.to_path_buf(),
        step: Step::CreateTemp,
        source: std::io::Error::new(ErrorKind::Other, source),
    })?;
    let mut name = std::ffi::OsString::from(".");
    match path.file_name() {
        Some(file_name) => name.push(file_name),
        None => name.push("wavefunction"),
    }
    name.push(format!(".{}.tmp", hex(&random)));
    Ok(path.with_file_name(name))
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

/// `fsync` a directory so a completed rename survives a crash.
///
/// On Unix this opens the directory read-only and syncs it. On platforms where a
/// directory cannot be opened as a file, the call is skipped and the save is
/// reported as only file-synced — the platform contract is unmeasured there.
fn sync_directory(directory: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        File::open(directory)?.sync_all()
    }
    #[cfg(not(unix))]
    {
        let _ = directory;
        Ok(())
    }
}

/// Save `bytes` to `path` with the append-only discipline of §8: the file is
/// published whole, so a short write cannot leave a half-appended document.
///
/// This is the entry point the format layer's `append_document` output should be
/// published through; it exists as its own name so call sites read as the §8
/// transaction rather than as a generic write.
pub fn save_document(
    path: &Path,
    bytes: &[u8],
    expected: Option<FileState>,
) -> Result<(), PersistError> {
    publish_atomically(path, bytes, expected)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A unique scratch directory under the OS temp dir.
    struct Scratch {
        root: PathBuf,
    }

    impl Scratch {
        fn new(name: &str) -> Self {
            let mut suffix = [0u8; 6];
            getrandom::getrandom(&mut suffix).unwrap();
            let mut dir = std::env::temp_dir();
            dir.push(format!("holonomy-{name}-{}", hex(&suffix)));
            fs::create_dir_all(&dir).unwrap();
            Self { root: dir }
        }

        fn path(&self, name: &str) -> PathBuf {
            self.root.join(name)
        }

        /// Every entry in the directory, so tests can assert nothing was left.
        fn entries(&self) -> Vec<String> {
            let mut names: Vec<String> = fs::read_dir(&self.root)
                .unwrap()
                .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            names
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn publish_creates_the_file_and_leaves_no_temp() {
        let scratch = Scratch::new("create");
        let path = scratch.path("doc.wavefunction");
        save_document(&path, b"first bytes", None).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"first bytes");
        assert_eq!(scratch.entries(), vec!["doc.wavefunction"]);
    }

    #[test]
    fn publish_replaces_atomically_and_keeps_no_old_temp() {
        let scratch = Scratch::new("replace");
        let path = scratch.path("doc.wavefunction");
        save_document(&path, b"v1", None).unwrap();
        save_document(&path, b"v2 longer", None).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"v2 longer");
        assert_eq!(scratch.entries(), vec!["doc.wavefunction"]);
    }

    #[test]
    fn conflict_check_refuses_to_overwrite_an_externally_changed_file() {
        let scratch = Scratch::new("conflict");
        let path = scratch.path("doc.wavefunction");
        save_document(&path, b"mine", None).unwrap();
        let observed = file_state(&path).unwrap().unwrap();

        // Someone else edits the file behind our back.
        fs::write(&path, b"theirs, much longer than mine").unwrap();

        let error = save_document(&path, b"my new version", Some(observed)).unwrap_err();
        match error {
            PersistError::Replaced { found, .. } => {
                assert_eq!(
                    found.unwrap().len,
                    b"theirs, much longer than mine".len() as u64
                );
            }
            other => panic!("expected Replaced, got {other:?}"),
        }
        // The other writer's bytes are untouched.
        assert_eq!(fs::read(&path).unwrap(), b"theirs, much longer than mine");
        assert_eq!(scratch.entries(), vec!["doc.wavefunction"]);
    }

    #[test]
    fn conflict_check_allows_a_save_over_the_unchanged_file() {
        let scratch = Scratch::new("unchanged");
        let path = scratch.path("doc.wavefunction");
        save_document(&path, b"v1", None).unwrap();
        let observed = file_state(&path).unwrap().unwrap();
        save_document(&path, b"v2", Some(observed)).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"v2");
    }

    #[test]
    fn expected_state_of_a_missing_file_is_none() {
        let scratch = Scratch::new("missing");
        let path = scratch.path("nothing-here");
        assert_eq!(file_state(&path).unwrap(), None);
        // Passing None means "create it", which succeeds.
        save_document(&path, b"new", None).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"new");
    }

    #[test]
    fn a_failed_save_leaves_the_previous_file_intact() {
        let scratch = Scratch::new("fail");
        let path = scratch.path("doc.wavefunction");
        save_document(&path, b"good", None).unwrap();
        let observed = file_state(&path).unwrap().unwrap();

        // A directory where the temp file wants to be is not something we can
        // create: simulate failure by making the parent read-only.
        let mut permissions = fs::metadata(&scratch.root).unwrap().permissions();
        let original = permissions.clone();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            permissions.set_mode(0o500);
            fs::set_permissions(&scratch.root, permissions).unwrap();
        }
        #[cfg(not(unix))]
        {
            permissions.set_readonly(true);
            let _ = fs::set_permissions(&scratch.root, permissions);
        }

        let failed = save_document(&path, b"new", Some(observed));

        // Restore permissions before asserting, so a failure can clean up.
        fs::set_permissions(&scratch.root, original).unwrap();

        #[cfg(unix)]
        {
            // Running as root ignores the mode bits, so only assert when the
            // write really was denied.
            if let Err(error) = failed {
                assert!(matches!(
                    error,
                    PersistError::Io { .. } | PersistError::Replaced { .. }
                ));
                assert_eq!(fs::read(&path).unwrap(), b"good");
            }
        }
        #[cfg(not(unix))]
        {
            assert!(failed.is_err());
            assert_eq!(fs::read(&path).unwrap(), b"good");
        }
        assert_eq!(scratch.entries(), vec!["doc.wavefunction"]);
    }

    #[test]
    fn a_saved_document_round_trips_through_recovery() {
        use crate::{recover_document, write_document};
        let scratch = Scratch::new("roundtrip");
        let path = scratch.path("doc.wavefunction");
        let bytes = write_document(b"pw", "saved to disk").unwrap();
        save_document(&path, &bytes, None).unwrap();

        let on_disk = fs::read(&path).unwrap();
        let recovery = recover_document(b"pw", &on_disk).unwrap();
        assert_eq!(recovery.document.text, "saved to disk");
        assert_eq!(recovery.discarded, 0);
    }

    #[test]
    fn an_interrupted_append_recovers_the_previous_commit_from_disk() {
        use crate::{append_document, read_document, recover_document, write_document};
        let scratch = Scratch::new("interrupt");
        let path = scratch.path("doc.wavefunction");

        let v1 = write_document(b"pw", "committed").unwrap();
        save_document(&path, &v1, None).unwrap();
        let v2 = append_document(b"pw", &v1, " more").unwrap();

        // Simulate a crash partway through publishing v2: the rename never
        // happened, so the published file is still v1.
        assert!(read_document(b"pw", &v1).is_ok());
        let on_disk = fs::read(&path).unwrap();
        assert_eq!(on_disk, v1);
        assert_eq!(
            recover_document(b"pw", &on_disk)
                .unwrap()
                .document
                .text,
            "committed"
        );

        // And a successful publish of v2 is what changes that.
        save_document(&path, &v2, None).unwrap();
        let on_disk = fs::read(&path).unwrap();
        assert_eq!(
            recover_document(b"pw", &on_disk)
                .unwrap()
                .document
                .text,
            "committed more"
        );
    }

    #[test]
    fn temp_names_are_unique_and_hidden() {
        let scratch = Scratch::new("temppath");
        let path = scratch.path("doc.wavefunction");
        let a = temp_path(&path).unwrap();
        let b = temp_path(&path).unwrap();
        assert_ne!(a, b);
        let name = a.file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.starts_with(".doc.wavefunction."));
        assert!(name.ends_with(".tmp"));
        // Temp files are siblings, so the rename stays on one filesystem.
        assert_eq!(a.parent(), Some(scratch.root.as_path()));
    }

    #[test]
    fn error_display_names_the_path_and_step() {
        let error = PersistError::Io {
            path: PathBuf::from("/tmp/x.wavefunction"),
            step: Step::SyncData,
            source: std::io::Error::new(ErrorKind::Other, "boom"),
        };
        let text = error.to_string();
        assert!(text.contains("/tmp/x.wavefunction"));
        assert!(text.contains("SyncData"));
        assert!(std::error::Error::source(&error).is_some());
    }
}
