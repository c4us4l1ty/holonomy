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
//! Cooperating sessions use a persistent sidecar advisory lock, but uncooperative
//! writers can still race the stat and rename conflict check. No confidentiality,
//! durability, or release claim is made.

use std::fs;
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
    /// An operation that would discard an unsaved edit was refused.
    UnsavedChanges,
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
        /// Observed size, or a lower bound when a bounded read stops at limit + 1.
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
            StoreError::UnsavedChanges => write!(f, "the document has unsaved changes"),
            StoreError::NoDocument => write!(f, "no document is open"),
            StoreError::NewerVersion { version, supported } => write!(
                f,
                "file is format version {version}; this build understands up to {supported}",
            )
            .and_then(|()| write!(f, ". Update the app; the file was not modified.")),
            StoreError::TooLarge { size, limit } => write!(
                f,
                "file is at least {size} bytes, larger than the {limit}-byte open limit"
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

/// An exclusive advisory lock for a document, held for as long as the value lives.
///
/// On Unix this is `flock(LOCK_EX | LOCK_NB)` on a persistent, empty sibling
/// lock file. Locking the document inode itself is incorrect because atomic
/// saves replace that inode and silently release the protection for later opens.
/// The sidecar is intentionally not deleted on drop: unlinking a locked file can
/// split concurrent processes across different inodes. The kernel releases the
/// advisory lock when the descriptor closes or the process exits.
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
            use std::os::unix::fs::OpenOptionsExt;
            use std::os::unix::io::AsRawFd;
            let lock_path = lock_path_for(&path);
            let file = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .mode(0o600)
                .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
                .open(&lock_path)
                .map_err(|source| StoreError::Io {
                    path: lock_path.clone(),
                    source,
                })?;
            // SAFETY: `file` outlives the call, and the fd is valid for its life.
            let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
            if rc != 0 {
                let source = std::io::Error::last_os_error();
                return if source.raw_os_error() == Some(libc::EWOULDBLOCK) {
                    Err(StoreError::Locked { path })
                } else {
                    Err(StoreError::Io {
                        path: lock_path,
                        source,
                    })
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

#[cfg(unix)]
fn lock_path_for(path: &Path) -> PathBuf {
    let mut name = std::ffi::OsString::from(".");
    match path.file_name() {
        Some(file_name) => name.push(file_name),
        None => name.push("wavefunction"),
    }
    name.push(".holonomy.lock");
    path.parent().unwrap_or_else(|| Path::new(".")).join(name)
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
    /// The editor's buffer when it has unsaved edits. `None` means the buffer is
    /// identical to the saved text.
    draft: Option<String>,
}

impl Store {
    /// Create a new document at `path` with `text`, then save it.
    ///
    /// Fails if the path already exists: creating a document must never clobber
    /// one, and the caller can [`Store::open`] instead.
    ///
    /// **Takes no lock.** A caller that locks afterwards leaves a
    /// create-create race window spanning the derivation and write; editors
    /// that hold a lock should use [`Store::create_locked`], which claims the
    /// path exclusively before any KDF work.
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
        ensure_text_fits(text)?;
        let bytes = format::write_document(passphrase, text)?;
        ensure_publishable(&bytes)?;
        persist::publish_atomically(&path, &bytes, None)?;
        let session = format::Session::unlock(passphrase, &bytes)?;
        let state = persist::file_state(&path)?;
        Ok(Self {
            path,
            session,
            state,
            draft: None,
        })
    }

    /// Create a new document at `path` and take its exclusive lock in one step.
    ///
    /// `Store::create` alone takes no lock, so a caller that locks afterwards
    /// leaves a window — spanning the whole Argon2id derivation and write —
    /// in which a second process can also create (both pass the
    /// must-not-exist check, and the later publish overwrites the earlier) or
    /// open the half-created path. This method closes that window from the
    /// caller's side: an exclusively-created placeholder is flocked *before*
    /// any KDF work, the document then publishes atomically over it, and the
    /// published path is locked before returning.
    ///
    /// Takes the persistent sidecar lock before claiming the path and retains
    /// it across atomic replacement, so cooperating openers cannot slip into a
    /// rename window. The lock is advisory; an uncooperative writer can still
    /// ignore it, and the expected-state check on save remains necessary.
    ///
    /// Fails with [`StoreError::Conflict`] if the path already exists
    /// (including a racing creator's placeholder), and with
    /// [`StoreError::Locked`] if the path is locked by another process. On
    /// lock failure after publication the created file is left in place and
    /// unlocked; the caller learns of the failure from the returned error.
    pub fn create_locked(
        path: impl Into<PathBuf>,
        passphrase: &[u8],
        text: &str,
    ) -> Result<(Self, Lock), StoreError> {
        let path = path.into();
        // Preserve the create API's no-clobber result for an already-present
        // document, even when this process also holds an editor lock on it.
        if let Some(found) = persist::file_state(&path)? {
            return Err(StoreError::Conflict {
                expected: None,
                found: Some(found),
            });
        }
        // Take the stable path lock before the document path can be atomically
        // replaced. The persistent sidecar keeps the lock identity unchanged.
        let lock = Lock::try_exclusive(&path)?;
        // Claim the path exclusively. `create_new` fails if anything — a
        // document or a racing creator's placeholder — is already there.
        let placeholder = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|source| {
                if source.kind() == std::io::ErrorKind::AlreadyExists {
                    StoreError::Conflict {
                        expected: None,
                        found: persist::file_state(&path).ok().flatten(),
                    }
                } else {
                    StoreError::Io {
                        path: path.clone(),
                        source,
                    }
                }
            })?;
        // The sidecar lock is already held before paying for Argon2id, so a
        // cooperating opener or creator cannot race this transaction.
        // Publish atomically over the placeholder (the placeholder made the
        // path exist; `expected: None` is publish_atomically's
        // overwrite-unconditionally mode, safe here because the placeholder
        // is ours and exclusively claimed).
        // Every failure from here on must remove the placeholder it owns.
        if let Err(error) = ensure_text_fits(text) {
            drop(placeholder);
            let _ = std::fs::remove_file(&path);
            return Err(error);
        }
        // Sealing can also fail (an unsupported encoding, or too many records),
        // and `?` here would leave the 0-byte placeholder behind — permanently
        // blocking the path with a `Conflict` on every later create.
        let bytes = match format::write_document(passphrase, text) {
            Ok(bytes) => bytes,
            Err(error) => {
                drop(placeholder);
                let _ = std::fs::remove_file(&path);
                return Err(error.into());
            }
        };
        // Check before publishing, and clean up the placeholder exactly as the
        // publish-failure path below does, so a refused create leaves nothing.
        if let Err(error) = ensure_publishable(&bytes) {
            drop(placeholder);
            let _ = std::fs::remove_file(&path);
            return Err(error);
        }
        if let Err(error) = persist::publish_atomically(&path, &bytes, None) {
            drop(placeholder);
            // Remove only a still-empty placeholder; if the rename already
            // landed (e.g. only the directory sync failed) the path holds a
            // complete document and must not be deleted on this error path.
            if std::fs::metadata(&path).is_ok_and(|m| m.len() == 0) {
                let _ = std::fs::remove_file(&path);
            }
            return Err(error.into());
        }
        let session = format::Session::unlock(passphrase, &bytes)?;
        let state = persist::file_state(&path)?;
        Ok((
            Self {
                path,
                session,
                state,
                draft: None,
            },
            lock,
        ))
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
        let state = persist::file_state(&path)?.ok_or_else(|| StoreError::Io {
            path: path.clone(),
            source: std::io::Error::new(std::io::ErrorKind::NotFound, "document disappeared"),
        })?;
        // One KDF-and-scan pass both authenticates the file and tells us whether
        // an uncommitted tail needs an explicit recovery decision.
        let session = format::Session::unlock_verifying(passphrase, &bytes)?;
        let discarded = session.discarded_tail_len();
        if discarded > 0 {
            return Err(StoreError::NeedsRecovery { discarded });
        }
        verify_open_snapshot(&path, &bytes, state)?;
        Ok(Self {
            path,
            session,
            state: Some(state),
            draft: None,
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
        let state = persist::file_state(&path)?.ok_or_else(|| StoreError::Io {
            path: path.clone(),
            source: std::io::Error::new(std::io::ErrorKind::NotFound, "document disappeared"),
        })?;
        let mut session = format::Session::unlock_verifying(passphrase, &bytes)?;
        // Adopt the committed prefix already on disk rather than rewriting the
        // file: rebuilding from text would silently drop history and rotate keys
        // just because a crash left a tail behind.
        let discarded = session.recover(&bytes)?;
        verify_open_snapshot(&path, &bytes, state)?;
        Ok((
            Self {
                path,
                session,
                state: Some(state),
                draft: None,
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

    /// The editor's current text: the unsaved draft when there is one,
    /// otherwise what is on disk.
    pub fn text(&self) -> &str {
        match &self.draft {
            Some(draft) => draft,
            None => self.session.text(),
        }
    }

    /// Whether the editor buffer differs from what is on disk.
    ///
    /// This was originally `session.text() != saved_text`, comparing the saved
    /// text with itself, so it could never be true. The draft is now held
    /// explicitly, as `Option<String>`, so "unsaved changes" is representable:
    /// `Some` means the buffer differs from the session's text and `None` means it
    /// matches.
    pub fn is_dirty(&self) -> bool {
        self.draft.is_some()
    }

    /// Replace the editor buffer without saving.
    pub fn set_draft(&mut self, draft: String) {
        if draft == self.session.text() {
            self.draft = None;
        } else {
            self.draft = Some(draft);
        }
    }

    /// Discard unsaved edits, returning to the last saved text.
    pub fn discard_draft(&mut self) {
        self.draft = None;
    }

    /// The text as it was last saved.
    ///
    /// Read from the session rather than from a second copy of the document. The
    /// store used to hold `saved_text` as its own `String` alongside
    /// `session.text()` and the draft, which is three full copies of one document
    /// in memory; every assignment to it was `session.text().to_string()`, so it
    /// could never disagree with the session.
    pub fn saved_text(&self) -> &str {
        self.session.text()
    }

    /// Append `more` to the document and publish it.
    ///
    /// Refuses to publish when the file changed since this store last saw it, so
    /// a concurrent editor cannot be silently overwritten. On success the store
    /// records the new on-disk state and text as saved.
    pub fn save_appended(&mut self, more: &str) -> Result<(), StoreError> {
        // The appended document is at least as long as what it holds.
        if (self.session.text().len() + more.len()) as u64 > MAX_OPEN_BYTES {
            return Err(StoreError::TooLarge {
                size: (self.session.text().len() + more.len()) as u64,
                limit: MAX_OPEN_BYTES,
            });
        }
        let bytes = self.session.prepare_append(more)?;
        ensure_publishable(&bytes)?;
        if let Err(error) = persist::publish_atomically(&self.path, &bytes, self.state) {
            // Directory fsync can fail after rename. If the candidate is in
            // fact now at the path, keep memory aligned with the visible file
            // even though durability confirmation failed.
            if fs::read(&self.path).is_ok_and(|on_disk| on_disk == bytes) {
                self.session.reload(&bytes)?;
                self.state = persist::file_state(&self.path)?;
            }
            return Err(error.into());
        }
        // Adopt only after publication succeeds. A refused pre-rename publish
        // leaves the in-memory session exactly aligned with the old file.
        self.session.reload(&bytes)?;
        self.state = persist::file_state(&self.path)?;
        // A draft that only added text is now on disk; anything else keeps the
        // store dirty, which is the honest answer for an unsupported edit.
        // The comparison and the draft are split across statements because the
        // match would otherwise hold a borrow of `self.draft` while reading
        // `self.session`.
        let draft_is_saved = self
            .draft
            .as_ref()
            .is_some_and(|draft| *draft == self.session.text());
        if draft_is_saved {
            self.draft = None;
        }
        Ok(())
    }

    /// Advance the record-key epoch and publish (design §3).
    ///
    /// Refuses to rotate while an unsaved draft exists; rekeying changes the
    /// saved file but cannot represent or safely discard draft edits.
    pub fn save_rekeyed(&mut self) -> Result<(), StoreError> {
        if self.is_dirty() {
            return Err(StoreError::UnsavedChanges);
        }
        let bytes = self.session.prepare_rekey()?;
        ensure_publishable(&bytes)?;
        if let Err(error) = persist::publish_atomically(&self.path, &bytes, self.state) {
            if fs::read(&self.path).is_ok_and(|on_disk| on_disk == bytes) {
                self.session.reload(&bytes)?;
                self.state = persist::file_state(&self.path)?;
            }
            return Err(error.into());
        }
        self.session.reload(&bytes)?;
        self.state = persist::file_state(&self.path)?;
        self.draft = None;
        Ok(())
    }

    /// Change the passphrase and publish (fresh salt; see
    /// `Session::change_passphrase` for why every record is re-sealed).
    ///
    /// An unsaved draft is preserved across the change: only the saved state
    /// is republished under the new passphrase, and the draft stays dirty
    /// against it. The session self-verifies its output before this returns
    /// `Ok`, and success is reported only after the atomic publish completes.
    ///
    /// The session adopts the new passphrase **only after** the publish
    /// succeeds, so a refused or failed publish leaves the store on the old
    /// passphrase — matching the file that is actually on disk.
    pub fn save_passphrase_changed(&mut self, new_passphrase: &[u8]) -> Result<(), StoreError> {
        let draft = self.draft.clone();
        // Prepare, publish, *then* adopt. `publish_atomically` can fail after the
        // rename (the directory sync is its own step), and it can refuse before
        // writing at all on a conflict; in either case the session must not be
        // left believing the passphrase changed when the file still has the old
        // one, because every later save would derive record keys the file does
        // not use.
        let prepared = self.session.prepare_passphrase_change(new_passphrase)?;
        ensure_publishable(&prepared.bytes)?;
        if let Err(error) = persist::publish_atomically(&self.path, &prepared.bytes, self.state) {
            // A directory-sync error may be reported after rename. If the new
            // complete file is already visible, adopt its credentials so the
            // live session does not remain on a passphrase that no longer opens
            // the path. Pre-rename failures leave the old session untouched.
            if fs::read(&self.path).is_ok_and(|on_disk| on_disk == prepared.bytes) {
                self.session.adopt_prepared_passphrase_change(prepared);
                self.state = persist::file_state(&self.path)?;
            }
            return Err(error.into());
        }
        self.session.adopt_prepared_passphrase_change(prepared);
        self.state = persist::file_state(&self.path)?;
        self.draft = draft;
        Ok(())
    }

    /// Compact the document into fresh keys and publish it (design §9).
    ///
    /// Compaction rewrites the whole file from the *saved* text, so an unsaved
    /// draft is refused rather than silently dropped.
    pub fn save_compacted(&mut self) -> Result<(), StoreError> {
        if self.is_dirty() {
            return Err(StoreError::UnsavedChanges);
        }
        let prepared = self.session.prepare_compaction()?;
        ensure_publishable(&prepared.bytes)?;
        if let Err(error) = persist::publish_atomically(&self.path, &prepared.bytes, self.state) {
            if fs::read(&self.path).is_ok_and(|on_disk| on_disk == prepared.bytes) {
                self.session.adopt_prepared_compaction(prepared);
                self.state = persist::file_state(&self.path)?;
            }
            return Err(error.into());
        }
        self.session.adopt_prepared_compaction(prepared);
        self.state = persist::file_state(&self.path)?;
        self.draft = None;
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

/// Refuse `text` before doing any sealing work if it alone already exceeds the
/// open bound.
///
/// [`ensure_publishable`] can only judge the finished file, and getting there
/// means sealing every record — minutes of work on a document this large. The
/// encoded file is always larger than its text, so a text that does not fit is
/// a safe early refusal.
fn ensure_text_fits(text: &str) -> Result<(), StoreError> {
    if text.len() as u64 > MAX_OPEN_BYTES {
        return Err(StoreError::TooLarge {
            size: text.len() as u64,
            limit: MAX_OPEN_BYTES,
        });
    }
    Ok(())
}

/// Refuse to publish `bytes` if this build could not read the result back.
///
/// [`MAX_OPEN_BYTES`] used to be enforced only in [`read`], which meant `create`
/// (and any save) would happily write a document larger than the open bound and
/// report success — leaving a file this build can never reopen, discovered only
/// when the user next tried to open it. Every publish goes through this check so
/// the write and read bounds cannot drift apart.
fn ensure_publishable(bytes: &[u8]) -> Result<(), StoreError> {
    let size = bytes.len() as u64;
    if size > MAX_OPEN_BYTES {
        return Err(StoreError::TooLarge {
            size,
            limit: MAX_OPEN_BYTES,
        });
    }
    Ok(())
}

/// Read at most `limit + 1` bytes from the already-open file handle. The extra
/// byte detects growth beyond the metadata length/limit without an unbounded
/// allocation if another writer races the read.
fn read_bounded<R: std::io::Read>(
    reader: R,
    path: &Path,
    observed_size: u64,
    limit: u64,
) -> Result<Vec<u8>, StoreError> {
    use std::io::Read;

    if observed_size > limit {
        return Err(StoreError::TooLarge {
            size: observed_size,
            limit,
        });
    }
    let capacity = usize::try_from(observed_size).map_err(|_| StoreError::TooLarge {
        size: observed_size,
        limit,
    })?;
    let mut bytes = Vec::with_capacity(capacity);
    reader
        .take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|source| StoreError::Io {
            path: path.to_path_buf(),
            source,
        })?;
    if bytes.len() as u64 > limit {
        return Err(StoreError::TooLarge {
            size: limit.saturating_add(1),
            limit,
        });
    }
    Ok(bytes)
}

/// Read a document, refusing anything over [`MAX_OPEN_BYTES`] before
/// allocating. Metadata and bytes come from the same open file description, and
/// the read remains capped if the file grows after the metadata check.
fn read(path: &Path) -> Result<Vec<u8>, StoreError> {
    let file = std::fs::File::open(path).map_err(|source| StoreError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let metadata = file.metadata().map_err(|source| StoreError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    read_bounded(file, path, metadata.len(), MAX_OPEN_BYTES)
}

/// Confirm that expensive authentication was performed over the file that is
/// still present at `path`, rather than an inode replaced during the KDF.
fn verify_open_snapshot(
    path: &Path,
    opened_bytes: &[u8],
    expected: FileState,
) -> Result<(), StoreError> {
    let current_bytes = read(path)?;
    let found = persist::file_state(path)?;
    if current_bytes != opened_bytes || found != Some(expected) {
        return Err(StoreError::Conflict {
            expected: Some(expected),
            found,
        });
    }
    Ok(())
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
    fn open_snapshot_check_detects_replacement_during_authentication() {
        let scratch = Scratch::new("open-snapshot");
        let path = scratch.path("note.wavefunction");
        let outsider = scratch.path("outsider.wavefunction");
        Store::create(&path, b"pw", "original").unwrap();
        Store::create(&outsider, b"pw", "external").unwrap();
        let bytes = read(&path).unwrap();
        let state = persist::file_state(&path).unwrap().unwrap();
        fs::copy(&outsider, &path).unwrap();

        assert!(matches!(
            verify_open_snapshot(&path, &bytes, state),
            Err(StoreError::Conflict { .. })
        ));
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

    #[cfg(unix)]
    #[test]
    fn create_locked_claims_the_path_and_blocks_a_second_creator() {
        let scratch = Scratch::new("createlock");
        let path = scratch.path("note.wavefunction");
        let (store, lock) = Store::create_locked(&path, b"pw", "first creator").unwrap();
        assert_eq!(store.text(), "first creator");
        assert_eq!(lock.path(), path.as_path());

        // A second creator sees the claimed path and is refused without
        // touching the first document.
        assert!(matches!(
            Store::create_locked(&path, b"pw", "second creator"),
            Err(StoreError::Conflict { expected: None, .. })
        ));
        // A second opener is refused by the lock the first creator holds.
        assert!(matches!(
            Store::open_locked(&path, b"pw"),
            Err(StoreError::Locked { .. })
        ));
        assert_eq!(Store::open(&path, b"pw").unwrap().text(), "first creator");

        // Releasing the lock makes the path openable again, still intact.
        drop(lock);
        drop(store);
        assert_eq!(Store::open(&path, b"pw").unwrap().text(), "first creator");
    }

    #[test]
    fn create_locked_refuses_an_existing_path_without_clobbering() {
        let scratch = Scratch::new("createexists");
        let path = scratch.path("note.wavefunction");
        Store::create(&path, b"pw", "already here").unwrap();
        assert!(matches!(
            Store::create_locked(&path, b"pw", "replacement"),
            Err(StoreError::Conflict { expected: None, .. })
        ));
        assert_eq!(Store::open(&path, b"pw").unwrap().text(), "already here");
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
    fn lock_refuses_a_symlinked_sidecar() {
        use std::os::unix::fs::symlink;

        let scratch = Scratch::new("lock-symlink");
        let path = scratch.path("note.wavefunction");
        Store::create(&path, b"pw", "body").unwrap();
        let target = scratch.path("other-target");
        fs::write(&target, b"do not lock through this link").unwrap();
        symlink(&target, lock_path_for(&path)).unwrap();

        assert!(matches!(
            Lock::try_exclusive(&path),
            Err(StoreError::Io { .. })
        ));
    }

    #[cfg(unix)]
    #[test]
    fn lock_survives_atomic_document_replacement() {
        let scratch = Scratch::new("lock-replace");
        let path = scratch.path("note.wavefunction");
        Store::create(&path, b"pw", "before").unwrap();

        let (mut store, lock) = Store::open_locked(&path, b"pw").unwrap();
        store.save_appended(" after").unwrap();
        assert!(matches!(
            Lock::try_exclusive(&path),
            Err(StoreError::Locked { .. })
        ));
        assert_eq!(Store::open(&path, b"pw").unwrap().text(), "before after");

        drop(lock);
        assert!(Lock::try_exclusive(&path).is_ok());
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
        // The persistent sidecar is stable even though the document itself is
        // atomically replaced by future saves.
        assert_eq!(
            scratch.entries(),
            vec![".note.wavefunction.holonomy.lock", "note.wavefunction"]
        );
    }

    #[test]
    fn a_staged_draft_makes_the_store_dirty() {
        // Regression: `is_dirty` compared the saved text with itself and could
        // never be true.
        let scratch = Scratch::new("dirty");
        let path = scratch.path("note.wavefunction");
        let mut store = Store::create(&path, b"pw", "saved").unwrap();
        assert!(!store.is_dirty());

        store.set_draft("saved and edited".to_string());
        assert!(store.is_dirty());
        assert_eq!(store.text(), "saved and edited");
        assert_eq!(store.saved_text(), "saved");

        // Setting the draft back to the saved text clears the flag.
        store.set_draft("saved".to_string());
        assert!(!store.is_dirty());
        assert_eq!(store.text(), "saved");

        store.set_draft("thrown away".to_string());
        assert!(store.is_dirty());
        store.discard_draft();
        assert!(!store.is_dirty());
        assert_eq!(store.text(), "saved");
    }

    #[test]
    fn compaction_refuses_to_drop_an_unsaved_draft() {
        let scratch = Scratch::new("compactdirty");
        let path = scratch.path("note.wavefunction");
        let mut store = Store::create(&path, b"pw", "saved").unwrap();
        store.set_draft("unsaved".to_string());
        assert!(matches!(
            store.save_compacted(),
            Err(StoreError::UnsavedChanges)
        ));
        // Nothing was published, so the file still holds the saved text.
        assert_eq!(Store::open(&path, b"pw").unwrap().text(), "saved");

        store.discard_draft();
        store.save_compacted().unwrap();
        assert_eq!(Store::open(&path, b"pw").unwrap().text(), "saved");
        assert!(!store.is_dirty());
    }

    #[test]
    fn recovering_a_tail_keeps_history_instead_of_rewriting() {
        // Regression: recovery rebuilt the file from text, silently dropping the
        // witness history and rotating keys.
        let scratch = Scratch::new("rechist");
        let path = scratch.path("note.wavefunction");
        let mut store = Store::create(&path, b"pw", "one").unwrap();
        store.save_appended(" two").unwrap();
        let good = fs::read(&path).unwrap();
        let before = Store::open(&path, b"pw").unwrap();

        let mut damaged = good.clone();
        damaged.extend_from_slice(b"garbage-after-the-commit");
        fs::write(&path, &damaged).unwrap();

        let (mut recovered, discarded) = Store::open_recovering(&path, b"pw").unwrap();
        assert!(discarded > 0);
        assert_eq!(recovered.text(), "one two");
        // The recovered session still knows the real chain head.
        assert_eq!(recovered.commit_hash(), before.commit_hash());
        assert!(!recovered.is_dirty());

        // Saving drops the tail but keeps every earlier byte identical.
        recovered.save_appended(" three").unwrap();
        let after = fs::read(&path).unwrap();
        assert!(after.starts_with(&good), "history must be preserved");
        assert_eq!(Store::open(&path, b"pw").unwrap().text(), "one two three");
    }

    #[test]
    fn bounded_reader_detects_growth_after_the_metadata_snapshot() {
        let path = Path::new("raced.wavefunction");
        // Metadata reported three bytes, but the same opened handle yields five.
        // The bounded read must stop at limit + 1 rather than allocate to EOF.
        let error = read_bounded(std::io::Cursor::new(b"abcde"), path, 3, 4).unwrap_err();
        assert!(matches!(error, StoreError::TooLarge { size: 5, limit: 4 }));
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
    fn passphrase_change_switches_the_passphrase_and_keeps_editing() {
        let scratch = Scratch::new("pwchange");
        let path = scratch.path("note.wavefunction");
        let mut store = Store::create(&path, b"old pw", "body").unwrap();
        store.save_appended(" plus").unwrap();
        store.save_passphrase_changed(b"new pw").unwrap();

        // Old passphrase is refused; new one opens the same text.
        assert!(matches!(
            Store::open(&path, b"old pw"),
            Err(StoreError::Format(_))
        ));
        assert_eq!(Store::open(&path, b"new pw").unwrap().text(), "body plus");

        // The same store keeps appending under the new passphrase.
        store.save_appended(" more").unwrap();
        assert_eq!(
            Store::open(&path, b"new pw").unwrap().text(),
            "body plus more"
        );
    }

    #[test]
    fn passphrase_change_preserves_an_unsaved_draft() {
        let scratch = Scratch::new("pwchange-draft");
        let path = scratch.path("note.wavefunction");
        let mut store = Store::create(&path, b"old pw", "saved").unwrap();
        store.set_draft("saved and edited".to_string());
        assert!(store.is_dirty());
        store.save_passphrase_changed(b"new pw").unwrap();
        // The draft was not silently saved or dropped.
        assert!(store.is_dirty());
        assert_eq!(store.text(), "saved and edited");
        assert_eq!(store.saved_text(), "saved");
        assert_eq!(Store::open(&path, b"new pw").unwrap().text(), "saved");
    }

    /// A refused publish must leave the store able to keep working under the
    /// passphrase the file actually still has.
    ///
    /// This is the regression guard for a real bug: the first version called
    /// `Session::change_passphrase` (which adopts immediately) and *then*
    /// published, so a publish that refused — a conflict, or a failed directory
    /// sync after the rename — left the session holding the new passphrase while
    /// the file still had the old one.
    #[test]
    fn a_refused_passphrase_publish_leaves_the_store_on_the_old_passphrase() {
        let scratch = Scratch::new("pwchange-refused");
        let path = scratch.path("note.wavefunction");
        let mut store = Store::create(&path, b"old pw", "body").unwrap();

        // An external writer replaces the file, so the next publish's
        // expected-state check refuses before writing anything.
        let outsider = scratch.path("outsider.wavefunction");
        Store::create(&outsider, b"old pw", "someone else").unwrap();
        fs::copy(&outsider, &path).unwrap();

        let error = store.save_passphrase_changed(b"new pw").unwrap_err();
        assert!(
            matches!(error, StoreError::Conflict { .. }),
            "expected the publish to refuse as a conflict, got {error}"
        );
        // Nothing on disk changed, and the old passphrase still opens it.
        assert_eq!(
            Store::open(&path, b"old pw").unwrap().text(),
            "someone else"
        );
        // The store still believes it is on the old passphrase: its saved text is
        // the pre-change text, and reading it back does not need the new one.
        assert_eq!(store.saved_text(), "body");
        assert!(Store::open(&path, b"new pw").is_err());
    }

    #[test]
    fn refused_append_publish_does_not_advance_the_session() {
        let scratch = Scratch::new("append-publish-refused");
        let path = scratch.path("note.wavefunction");
        let mut store = Store::create(&path, b"pw", "saved").unwrap();
        let outsider = scratch.path("outsider.wavefunction");
        Store::create(&outsider, b"pw", "external").unwrap();
        fs::copy(&outsider, &path).unwrap();

        assert!(matches!(
            store.save_appended(" appended"),
            Err(StoreError::Conflict { .. })
        ));
        assert_eq!(store.saved_text(), "saved");
        assert_eq!(store.text(), "saved");
    }

    #[test]
    fn refused_compaction_publish_does_not_advance_the_session() {
        let scratch = Scratch::new("compact-publish-refused");
        let path = scratch.path("note.wavefunction");
        let mut store = Store::create(&path, b"pw", "saved").unwrap();
        let outsider = scratch.path("outsider.wavefunction");
        Store::create(&outsider, b"pw", "external").unwrap();
        fs::copy(&outsider, &path).unwrap();

        assert!(matches!(
            store.save_compacted(),
            Err(StoreError::Conflict { .. })
        ));
        assert_eq!(store.saved_text(), "saved");
    }

    #[test]
    fn refused_rekey_publish_does_not_advance_the_session() {
        let scratch = Scratch::new("rekey-publish-refused");
        let path = scratch.path("note.wavefunction");
        let mut store = Store::create(&path, b"pw", "saved").unwrap();
        let outsider = scratch.path("outsider.wavefunction");
        Store::create(&outsider, b"pw", "external").unwrap();
        fs::copy(&outsider, &path).unwrap();

        assert!(matches!(
            store.save_rekeyed(),
            Err(StoreError::Conflict { .. })
        ));
        assert_eq!(store.saved_text(), "saved");
    }

    #[test]
    fn rekey_refuses_to_discard_an_unsaved_draft() {
        let scratch = Scratch::new("rekey-dirty");
        let path = scratch.path("note.wavefunction");
        let mut store = Store::create(&path, b"pw", "saved").unwrap();
        store.set_draft("unsaved edit".to_owned());

        assert!(matches!(
            store.save_rekeyed(),
            Err(StoreError::UnsavedChanges)
        ));
        assert_eq!(store.text(), "unsaved edit");
        assert!(store.is_dirty());
        assert_eq!(Store::open(&path, b"pw").unwrap().text(), "saved");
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
