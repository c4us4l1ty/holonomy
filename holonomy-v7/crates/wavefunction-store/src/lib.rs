//! Open, save, and recover `.wavefunction` documents through a filesystem path.
//!
//! This is the layer an editor actually calls. It joins the format crate's
//! [`Session`] (unlock once, then write without re-running Argon2id) to the
//! format crate's `persist` module (temp file, `fsync`, atomic rename,
//! directory `fsync`, external-modification check).
//!
//! **Scope.** Open an existing file, create a new one, append text, save, force a
//! rekey, and recover after an interrupted write. Nothing here decides *what* to
//! save or when — that is the editor's draft logic — and nothing here writes
//! plaintext to disk.
//!
//! **What is not claimed.** `fsync` gives software-level atomicity on the
//! filesystem CI exercises; it does **not** establish power-loss durability,
//! which is unmeasured per filesystem and device (design §8 item 7, PRD FILE-4).
//! There is no file locking, so two processes saving the same path still race
//! between the stat and the rename; the conflict check narrows that window but
//! cannot close it. No confidentiality, durability, or release claim is made.

use std::path::{Path, PathBuf};

use holonomy_v7_wavefunction_format as format;
use holonomy_v7_wavefunction_format::persist::{self, FileState, PersistError};

/// Why an open, save, or recovery failed.
#[derive(Debug)]
pub enum StoreError {
    /// The file could not be read or written.
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    /// The §8 save transaction refused to publish.
    Publish(PersistError),
    /// The document could not be parsed or authenticated.
    Format(format::FormatError),
    /// The document was recoverable only up to an earlier commit; the caller must
    /// decide whether to accept the truncation before saving.
    NeedsRecovery {
        /// How many bytes after the last verified commit would be discarded.
        discarded: usize,
    },
    /// The file changed on disk since it was opened (design §8 item 6).
    Conflict {
        /// The file as this store last saw it.
        expected: Option<FileState>,
        /// The file as it is now.
        found: Option<FileState>,
    },
    /// Another process is actively editing this document.
    Locked {
        /// The file that is locked.
        path: PathBuf,
    },
    /// A save was attempted on a document that was never opened or created.
    NoDocument,
    /// The file was written by a newer build. Distinguishes "too new to open
    /// safely" from "corrupt", so the UI can say "update the app" and, above
    /// all, never rewrite the file (design §9, PRD upgrade invariance).
    NewerVersion {
        /// The version found in the header.
        version: u16,
        /// The newest version this build understands.
        supported: u16,
    },
    /// The file is larger than this build will open. Bounds memory before any
    /// read, so a very large (or hostile) file cannot exhaust the process.
    TooLarge {
        /// The file's size on disk.
        size: u64,
        /// The largest file this build accepts.
        limit: u64,
    },
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StoreError::Io { path, source } => {
                write!(f, "could not access {}: {source}", path.display())
            }
            StoreError::Publish(error) => write!(f, "{error}"),
            StoreError::Format(error) => write!(f, "{error}"),
            StoreError::NeedsRecovery { discarded } => write!(
                f,
                "{discarded} bytes after the last save cannot be authenticated"
            ),
            StoreError::Conflict { .. } => {
                write!(f, "the file changed on disk since it was opened")
            }
            StoreError::Locked { path } => {
                write!(f, "{} is locked by another process", path.display())
            }
            StoreError::NoDocument => write!(f, "no document is open"),
            StoreError::NewerVersion { version, supported } => write!(
                f,
                "file is format version {version}; this build understands up to {supported}",
            )
            .and_then(|()| write!(f, ". Update the app; the file was not modified.")),
            StoreError::TooLarge { size, limit } => write!(
                f,
                "file is {size} bytes, larger than the {limit}-byte open limit"
            ),
        }
    }
}

impl std::error::Error for StoreError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            StoreError::Io { source, .. } => Some(source),
            StoreError::Publish(error) => Some(error),
            StoreError::Format(error) => Some(error),
            _ => None,
        }
    }
}

impl From<PersistError> for StoreError {
    fn from(error: PersistError) -> Self {
        match error {
            PersistError::Replaced {
                expected, found, ..
            } => StoreError::Conflict {
                expected: Some(expected),
                found,
            },
            other => StoreError::Publish(other),
        }
    }
}

impl From<format::FormatError> for StoreError {
    fn from(error: format::FormatError) -> Self {
        match error {
            // A newer file is the one case where the caller must be told, in its
            // own terms, that the fix is to update rather than to repair.
            format::FormatError::UnsupportedVersion {
                version,
                supported,
                newer: true,
            } => StoreError::NewerVersion { version, supported },
            other => StoreError::Format(other),
        }
    }
}

/// An exclusive advisory lock on a document, held for as long as the value lives.
///
/// On Unix this is `flock(LOCK_EX | LOCK_NB)` on the file itself: a second
/// process cannot take it, so two editors cannot interleave a save. The lock is
/// released when the value is dropped, or by the kernel if the process dies —
/// there is no stale-lock file to clean up, which is why the lock lives on the
/// document rather than on a sidecar.
///
/// **Limits.** `flock` is advisory: a process that does not take the lock can
/// still write the file, and network filesystems may not honour it. It closes the
/// race between two *cooperating* editors, not against arbitrary writers — the
/// content and conflict checks remain the real defence. On non-Unix targets no
/// lock is taken and [`Lock::try_exclusive`] always succeeds, which is recorded
/// here rather than silently claimed.
pub struct Lock {
    #[cfg(unix)]
    file: std::fs::File,
    path: PathBuf,
}

impl Lock {
    /// Try to take the exclusive lock for `path`, without blocking.
    ///
    /// Fails with [`StoreError::Locked`] if another process holds it.
    pub fn try_exclusive(path: impl Into<PathBuf>) -> Result<Self, StoreError> {
        let path = path.into();
        #[cfg(unix)]
        {
            use std::os::unix::io::AsRawFd;
            let file = std::fs::OpenOptions::new()
                .read(true)
                .open(&path)
                .map_err(|source| StoreError::Io {
                    path: path.clone(),
                    source,
                })?;
            // SAFETY: `file` outlives the call, and the fd is valid for its life.
            let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
            if rc != 0 {
                let source = std::io::Error::last_os_error();
                return if source.raw_os_error() == Some(libc::EWOULDBLOCK) {
                    Err(StoreError::Locked { path })
                } else {
                    Err(StoreError::Io { path, source })
                };
            }
            Ok(Self { file, path })
        }
        #[cfg(not(unix))]
        {
            Ok(Self { path })
        }
    }

    /// The path this lock guards.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            use std::os::unix::io::AsRawFd;
            // Best effort: closing the fd releases the lock anyway (and does so
            // even if the process dies), so an error here is not actionable and
            // dropping must not panic.
            unsafe {
                libc::flock(self.file.as_raw_fd(), libc::LOCK_UN);
            }
        }
    }
}

impl std::fmt::Debug for Lock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Lock").field("path", &self.path).finish()
    }
}

/// An open document bound to a path.
///
/// The unlocked [`Session`] holds the file key, so only the *first* open pays the
/// Argon2id cost; each subsequent [`Store::save_appended`] is bounded by the new
/// text, not by the document or the KDF.
pub struct Store {
    path: PathBuf,
    session: format::Session,
    /// The file as this store last observed it, for conflict detection.
    state: Option<FileState>,
    /// Text is dirty when the draft differs from the last saved text.
    saved_text: String,
}

impl Store {
    /// Create a new document at `path` with `text`, then save it.
    ///
    /// Fails if the path already exists: creating a document must never clobber
    /// one, and the caller can [`Store::open`] instead.
    pub fn create(
        path: impl Into<PathBuf>,
        passphrase: &[u8],
        text: &str,
    ) -> Result<Self, StoreError> {
        let path = path.into();
        // Refuse to clobber: `expected: None` at this layer means "the file must
        // not exist", so creating over an existing document is a conflict.
        let existing = persist::file_state(&path)?;
        if existing.is_some() {
            return Err(StoreError::Conflict {
                expected: None,
                found: existing,
            });
        }
        let bytes = format::write_document(passphrase, text)?;
        persist::publish_atomically(&path, &bytes, None)?;
        let session = format::Session::unlock(passphrase, &bytes)?;
        let state = persist::file_state(&path)?;
        Ok(Self {
            path,
            session,
            state,
            saved_text: text.to_string(),
        })
    }

    /// Open and authenticate an existing document.
    ///
    /// **Opening never writes.** The file's bytes, length, and mtime are
    /// untouched, so an open/close cycle is hash-invariant (Block 5's
    /// non-destructive rule). A file written by a newer build returns
    /// [`StoreError::NewerVersion`] and is likewise left exactly as it was.
    ///
    /// A file with an uncommitted tail is **not** opened: it returns
    /// [`StoreError::NeedsRecovery`] so the caller asks before discarding bytes.
    pub fn open(path: impl Into<PathBuf>, passphrase: &[u8]) -> Result<Self, StoreError> {
        let path = path.into();
        let bytes = read(&path)?;
        // Report a recoverable tail as a decision the caller must make, rather
        // than silently dropping it on the next save.
        match format::recover_document(passphrase, &bytes) {
            Ok(recovery) if recovery.discarded > 0 => {
                return Err(StoreError::NeedsRecovery {
                    discarded: recovery.discarded,
                });
            }
            Ok(_) => {}
            // Go through `From` so a newer-version file surfaces as
            // `NewerVersion` rather than a generic format error.
            Err(error) => return Err(error.into()),
        }
        let session = format::Session::unlock(passphrase, &bytes)?;
        let saved_text = session.text().to_string();
        let state = persist::file_state(&path)?;
        Ok(Self {
            path,
            session,
            state,
            saved_text,
        })
    }

    /// Open a document, explicitly accepting loss of an uncommitted tail.
    ///
    /// Returns the number of bytes that will be dropped the next time this store
    /// saves. The file on disk is untouched until then.
    pub fn open_recovering(
        path: impl Into<PathBuf>,
        passphrase: &[u8],
    ) -> Result<(Self, usize), StoreError> {
        let path = path.into();
        let bytes = read(&path)?;
        let recovery = format::recover_document(passphrase, &bytes)?;
        let discarded = recovery.discarded;
        // Rebuild a clean file from the recovered state so the session's saved
        // bytes match what the path will hold after the next save.
        let clean = format::write_document(passphrase, &recovery.document.text)?;
        let session = format::Session::unlock(passphrase, &clean)?;
        let state = persist::file_state(&path)?;
        Ok((
            Self {
                path,
                session,
                state,
                saved_text: recovery.document.text,
            },
            discarded,
        ))
    }

    /// Open a document and take its exclusive lock in one step.
    ///
    /// The lock is held for the life of the store, so a second process editing
    /// the same file fails at open rather than at save.
    pub fn open_locked(
        path: impl Into<PathBuf>,
        passphrase: &[u8],
    ) -> Result<(Self, Lock), StoreError> {
        let path = path.into();
        let lock = Lock::try_exclusive(&path)?;
        let store = Self::open(path, passphrase)?;
        Ok((store, lock))
    }

    /// The document's path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The last saved text.
    pub fn text(&self) -> &str {
        self.session.text()
    }

    /// Whether the draft differs from what is on disk.
    pub fn is_dirty(&self) -> bool {
        self.session.text() != self.saved_text
    }

    /// Append `more` to the document and publish it.
    ///
    /// Refuses to publish when the file changed since this store last saw it, so
    /// a concurrent editor cannot be silently overwritten. On success the store
    /// records the new on-disk state and text as saved.
    pub fn save_appended(&mut self, more: &str) -> Result<(), StoreError> {
        let bytes = self.session.append(more)?;
        persist::publish_atomically(&self.path, &bytes, self.state)?;
        self.state = persist::file_state(&self.path)?;
        self.saved_text = self.session.text().to_string();
        Ok(())
    }

    /// Advance the record-key epoch and publish (design §3).
    pub fn save_rekeyed(&mut self) -> Result<(), StoreError> {
        let bytes = self.session.rekey()?;
        persist::publish_atomically(&self.path, &bytes, self.state)?;
        self.state = persist::file_state(&self.path)?;
        self.saved_text = self.session.text().to_string();
        Ok(())
    }

    /// Re-read the file and confirm it still matches what this store wrote.
    ///
    /// This is the check that catches an external writer between saves without
    /// paying for Argon2id again.
    pub fn verify_unchanged(&mut self) -> Result<(), StoreError> {
        let found = persist::file_state(&self.path)?;
        if found != self.state {
            return Err(StoreError::Conflict {
                expected: self.state,
                found,
            });
        }
        let bytes = read(&self.path)?;
        self.session.reload(&bytes)?;
        Ok(())
    }

    /// The document's last commit witness link, for rollback checks against a
    /// head the app persisted elsewhere (design §7).
    pub fn commit_hash(&self) -> [u8; 32] {
        self.session.commit_hash()
    }
}

/// Largest file this build will open.
///
/// A long document is many ≤64 KiB records; 64 MiB is far past any realistic
/// note while still keeping one open's memory bounded. Raise it deliberately
/// rather than by accident.
pub const MAX_OPEN_BYTES: u64 = 64 * 1024 * 1024;

/// Read a document, refusing anything over [`MAX_OPEN_BYTES`] **before**
/// allocating, so a huge or hostile file cannot exhaust memory.
fn read(path: &Path) -> Result<Vec<u8>, StoreError> {
    let metadata = std::fs::metadata(path).map_err(|source| StoreError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    if metadata.len() > MAX_OPEN_BYTES {
        return Err(StoreError::TooLarge {
            size: metadata.len(),
            limit: MAX_OPEN_BYTES,
        });
    }
    std::fs::read(path).map_err(|source| StoreError::Io {
        path: path.to_path_buf(),
        source,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    struct Scratch {
        root: PathBuf,
    }

    impl Scratch {
        fn new(name: &str) -> Self {
            let mut suffix = [0u8; 6];
            // Deterministic-enough uniqueness without pulling a rand crate in.
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            for (slot, byte) in suffix.iter_mut().enumerate() {
                *byte = (nanos >> (slot * 8)) as u8;
            }
            let hex: String = suffix.iter().map(|b| format!("{b:02x}")).collect();
            let mut dir = std::env::temp_dir();
            dir.push(format!("holonomy-store-{name}-{hex}"));
            fs::create_dir_all(&dir).unwrap();
            Self { root: dir }
        }

        fn path(&self, name: &str) -> PathBuf {
            self.root.join(name)
        }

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
    fn create_then_open_round_trips_through_the_filesystem() {
        let scratch = Scratch::new("roundtrip");
        let path = scratch.path("note.wavefunction");
        let store = Store::create(&path, b"pw", "hello disk").unwrap();
        assert_eq!(store.text(), "hello disk");
        assert!(!store.is_dirty());
        assert_eq!(scratch.entries(), vec!["note.wavefunction"]);

        let opened = Store::open(&path, b"pw").unwrap();
        assert_eq!(opened.text(), "hello disk");
        assert_eq!(opened.commit_hash(), store.commit_hash());
    }

    #[test]
    fn create_refuses_to_clobber_and_open_rejects_wrong_passphrase() {
        let scratch = Scratch::new("guard");
        let path = scratch.path("note.wavefunction");
        Store::create(&path, b"pw", "keep me").unwrap();
        // The second create fails, but the on-disk document is untouched.
        assert!(matches!(
            Store::create(&path, b"pw", "replacement"),
            Err(StoreError::Conflict { expected: None, .. })
        ));
        assert_eq!(Store::open(&path, b"pw").unwrap().text(), "keep me");
        assert!(matches!(
            Store::open(&path, b"wrong"),
            Err(StoreError::Format(_))
        ));
    }

    #[test]
    fn save_appended_publishes_and_tracks_dirty_state() {
        let scratch = Scratch::new("append");
        let path = scratch.path("note.wavefunction");
        let mut store = Store::create(&path, b"pw", "first").unwrap();
        store.save_appended(" second").unwrap();
        assert_eq!(store.text(), "first second");
        assert!(!store.is_dirty());
        // A fresh open sees the appended text, so the save really reached disk.
        assert_eq!(Store::open(&path, b"pw").unwrap().text(), "first second");
        // Nothing was left behind by the atomic publish.
        assert_eq!(scratch.entries(), vec!["note.wavefunction"]);
    }

    #[test]
    fn verify_unchanged_detects_an_external_writer() {
        let scratch = Scratch::new("conflict");
        let path = scratch.path("note.wavefunction");
        let mut store = Store::create(&path, b"pw", "mine").unwrap();
        store.verify_unchanged().unwrap();

        // Someone rewrites the file behind our back.
        let other = scratch.path("other.wavefunction");
        Store::create(&other, b"pw", "theirs, longer").unwrap();
        fs::copy(&other, &path).unwrap();

        assert!(matches!(
            store.verify_unchanged(),
            Err(StoreError::Conflict { .. })
        ));
    }

    #[test]
    fn save_refuses_to_overwrite_an_external_write() {
        let scratch = Scratch::new("noclobber");
        let path = scratch.path("note.wavefunction");
        let mut store = Store::create(&path, b"pw", "mine").unwrap();

        let other = scratch.path("other.wavefunction");
        Store::create(&other, b"pw", "their longer text").unwrap();
        fs::copy(&other, &path).unwrap();
        let external = fs::read(&path).unwrap();

        let error = store.save_appended(" my addition").unwrap_err();
        assert!(matches!(
            error,
            StoreError::Conflict { .. } | StoreError::Publish(_)
        ));
        // The external document survives untouched.
        assert_eq!(fs::read(&path).unwrap(), external);
    }

    #[test]
    fn open_reports_an_uncommitted_tail_instead_of_dropping_it() {
        let scratch = Scratch::new("tail");
        let path = scratch.path("note.wavefunction");
        let mut store = Store::create(&path, b"pw", "committed").unwrap();
        store.save_appended(" more").unwrap();
        let good = fs::read(&path).unwrap();

        // Append garbage: exactly what a crash mid-write leaves behind.
        let mut damaged = good.clone();
        damaged.extend_from_slice(b"\x00\x00\x00\x00not-a-record");
        fs::write(&path, &damaged).unwrap();

        assert!(matches!(
            Store::open(&path, b"pw"),
            Err(StoreError::NeedsRecovery { discarded }) if discarded > 0
        ));

        // Accepting recovery reports the loss and yields the committed text.
        let (recovered, discarded) = Store::open_recovering(&path, b"pw").unwrap();
        assert!(discarded > 0);
        assert_eq!(recovered.text(), "committed more");
        // The file is only repaired once the caller actually saves.
        assert_eq!(fs::read(&path).unwrap().len(), damaged.len());
    }

    /// A digest of a file's bytes plus its length, to prove a cycle did not
    /// touch it. (`DefaultHasher` is not cryptographic; this is a test helper
    /// checking for *change*, not for authenticity.)
    fn file_digest(path: &Path) -> (Vec<u8>, u64) {
        use std::collections::hash_map::DefaultHasher;
        use std::hash::{Hash, Hasher};
        let bytes = fs::read(path).unwrap();
        let mut hasher = DefaultHasher::new();
        bytes.hash(&mut hasher);
        (hasher.finish().to_le_bytes().to_vec(), bytes.len() as u64)
    }

    #[test]
    fn open_and_close_does_not_rewrite_the_file() {
        // Block 5's non-destructive rule: opening a document must not modify it.
        // Content, length, *and* modification time are checked, because a
        // rewrite that preserved content would still churn the file.
        let scratch = Scratch::new("invariant");
        let path = scratch.path("note.wavefunction");
        Store::create(&path, b"pw", "unchanged by opening").unwrap();

        let before_bytes = fs::read(&path).unwrap();
        let before_digest = file_digest(&path);
        let before_mtime = fs::metadata(&path).unwrap().modified().unwrap();

        {
            let store = Store::open(&path, b"pw").unwrap();
            assert_eq!(store.text(), "unchanged by opening");
            assert!(!store.is_dirty());
            // Dropping the store is the "close".
        }

        assert_eq!(fs::read(&path).unwrap(), before_bytes);
        assert_eq!(file_digest(&path), before_digest);
        assert_eq!(
            fs::metadata(&path).unwrap().modified().unwrap(),
            before_mtime
        );
        // Opening creates no temp file either.
        assert_eq!(scratch.entries(), vec!["note.wavefunction"]);
    }

    #[test]
    fn a_newer_version_file_is_refused_and_left_byte_identical() {
        let scratch = Scratch::new("newer");
        let path = scratch.path("future.wavefunction");
        Store::create(&path, b"pw", "written by a later build").unwrap();

        // Bump the header's format version, as a newer build would have.
        let mut bytes = fs::read(&path).unwrap();
        bytes[6..8].copy_from_slice(&2u16.to_le_bytes());
        fs::write(&path, &bytes).unwrap();
        let damaged = fs::read(&path).unwrap();

        match Store::open(&path, b"pw") {
            Err(StoreError::NewerVersion { version, supported }) => {
                assert_eq!(version, 2);
                assert_eq!(supported, 1);
            }
            Ok(_) => panic!("a newer-version file must not open"),
            Err(other) => panic!("expected NewerVersion, got {other}"),
        }
        // Crucially: untouched, so an older build cannot destroy a newer file.
        assert_eq!(fs::read(&path).unwrap(), damaged);

        // Recovery must not "repair" it either.
        assert!(Store::open_recovering(&path, b"pw").is_err());
        assert_eq!(fs::read(&path).unwrap(), damaged);
    }

    #[cfg(unix)]
    #[test]
    fn a_second_lock_on_the_same_file_is_refused() {
        let scratch = Scratch::new("lock");
        let path = scratch.path("note.wavefunction");
        Store::create(&path, b"pw", "shared").unwrap();

        let (store, lock) = Store::open_locked(&path, b"pw").unwrap();
        assert_eq!(store.text(), "shared");
        assert_eq!(lock.path(), path.as_path());

        // `flock` is per open file description, so a second open in this same
        // process is refused exactly as another process's would be.
        assert!(matches!(
            Lock::try_exclusive(&path),
            Err(StoreError::Locked { .. })
        ));
        // Releasing the first lock makes the file available again.
        drop(lock);
        let again = Lock::try_exclusive(&path).unwrap();
        drop(again);
    }

    #[cfg(unix)]
    #[test]
    fn taking_a_lock_does_not_modify_the_document() {
        let scratch = Scratch::new("lockclean");
        let path = scratch.path("note.wavefunction");
        Store::create(&path, b"pw", "body").unwrap();
        let before = file_digest(&path);
        {
            let _lock = Lock::try_exclusive(&path).unwrap();
        }
        assert_eq!(file_digest(&path), before);
        // The lock is taken on the document itself, so no sidecar file appears.
        assert_eq!(scratch.entries(), vec!["note.wavefunction"]);
    }

    #[test]
    fn open_refuses_an_oversized_file_before_reading_it() {
        let scratch = Scratch::new("huge");
        let path = scratch.path("enormous.wavefunction");
        // A sparse file: claims a huge length without allocating the bytes, so
        // this proves the size check happens before any read.
        let file = fs::File::create(&path).unwrap();
        file.set_len(MAX_OPEN_BYTES + 1).unwrap();
        drop(file);

        match Store::open(&path, b"pw") {
            Err(StoreError::TooLarge { size, limit }) => {
                assert_eq!(size, MAX_OPEN_BYTES + 1);
                assert_eq!(limit, MAX_OPEN_BYTES);
            }
            Ok(_) => panic!("expected TooLarge, got an open document"),
            Err(other) => panic!("expected TooLarge, got {other}"),
        }
    }

    #[test]
    fn a_store_survives_reopening_and_rekeys() {
        let scratch = Scratch::new("rekey");
        let path = scratch.path("note.wavefunction");
        let mut store = Store::create(&path, b"pw", "text").unwrap();
        store.save_rekeyed().unwrap();
        store.save_appended(" more").unwrap();
        assert_eq!(Store::open(&path, b"pw").unwrap().text(), "text more");
        assert_eq!(scratch.entries(), vec!["note.wavefunction"]);
    }
}
