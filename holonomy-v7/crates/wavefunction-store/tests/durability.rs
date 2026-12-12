//! Task B (`LOCAL-QUALIFICATION-RUNBOOK.md` §3): interruption durability.
//!
//! The claim under test, precisely: after an interruption at any point, reopening the
//! path yields either the previous complete document or the new complete document —
//! never a mixture — and `Store::open` succeeds. `StoreError::NeedsRecovery` is
//! allowed only when `Store::open_recovering` on the same bytes returns a complete
//! committed document and a finite discarded-byte count. `Io`, `Format`, or
//! `TooLarge` on reopen is a failure of the claim.
//!
//! Two modes were specified:
//!
//! - **Random-kill mode (implemented here):** a child process loops `save_appended`
//!   on a real file and is `SIGKILL`ed at randomised 0–50 ms intervals; the parent
//!   reopens and classifies every outcome. This is software-level interruption
//!   testing: the OS page cache survives the kill, so it says nothing about
//!   unflushed bytes after a power cut.
//! - **Power-cut mode (not implemented):** the same loop on a loopback filesystem
//!   inside a VM, cutting power instead of killing the process. That needs a VM /
//!   rebootable machine and device write-cache control; it is recorded as blocked
//!   in `LOCAL-QUALIFICATION.md`, not faked here.
//!
//! The random-kill test is `#[ignore]`d because each iteration pays several
//! Argon2id derivations (profile `m = 64 MiB, t = 3`) and 100 iterations take
//! minutes; CI must stay fast. Run it deliberately with:
//!
//! ```text
//! cargo test --release -p holonomy-v7-wavefunction-store --test durability \
//!     -- --ignored --nocapture
//! HOLONOMY_DURABILITY_ITERATIONS=100 TMPDIR=<dir-on-target-fs> \
//! cargo test --release -p holonomy-v7-wavefunction-store --test durability \
//!     -- --ignored --nocapture
//! ```

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use holonomy_v7_wavefunction_store::{Store, StoreError};

const PASSPHRASE: &[u8] = b"durability-qualification-pw";
const SEED: &str = "seed";
const CHILD_PATH_ENV: &str = "HOLONOMY_DURABILITY_CHILD_PATH";
const ITERATIONS_ENV: &str = "HOLONOMY_DURABILITY_ITERATIONS";

struct Scratch {
    root: PathBuf,
}

impl Scratch {
    fn new(tag: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        let mut dir = std::env::temp_dir();
        dir.push(format!(
            "holonomy-durability-{tag}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("scratch dir");
        Self { root: dir }
    }

    fn entries(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(&self.root)
            .expect("read scratch")
            .map(|e| {
                e.expect("dir entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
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

/// A recovered text is a complete committed state iff it is the seed followed by
/// some number of appended `x`s — every save is one commit appending one `x`, so
/// any other shape is a mixture.
fn is_committed_prefix(text: &str) -> bool {
    text.strip_prefix(SEED)
        .is_some_and(|rest| rest.bytes().all(|b| b == b'x'))
}

/// Child-process entry point (see the module docs). When `CHILD_PATH_ENV` is unset
/// this returns immediately and passes as an ordinary empty test; when set it loops
/// `save_appended` forever until the parent kills it.
#[test]
fn durability_child_loop() {
    let Some(path) = std::env::var_os(CHILD_PATH_ENV) else {
        return;
    };
    let path = PathBuf::from(path);
    let mut store = Store::open(&path, PASSPHRASE).expect("child opens the document");
    loop {
        store.save_appended("x").expect("child appends");
    }
}

fn pseudo_random_ms(iteration: usize, nanos: u128) -> u64 {
    // Deterministic PRNG step (xorshift over the timestamp) so the kill points are
    // not correlated with the loop period; no rand dependency is pulled in for a test.
    let mut x = (nanos as u64) ^ ((iteration as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15));
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    x % 51
}

#[cfg(unix)]
#[test]
#[ignore = "local qualification only (minutes, Argon2id per iteration); see module docs"]
fn random_kill_never_yields_mixed_or_unreadable_document() {
    let iterations: usize = std::env::var(ITERATIONS_ENV)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(100);
    let exe = std::env::current_exe().expect("test binary path");

    let mut opened_clean = 0usize;
    let mut needed_recovery = 0usize;
    let mut unreadable = 0usize;
    let mut mixed = 0usize;
    let mut leftover_temp_iterations = 0usize;

    for iteration in 0..iterations {
        let scratch = Scratch::new(&format!("kill{iteration}"));
        let path = scratch.root.join("note.wavefunction");
        let _created = Store::create(&path, PASSPHRASE, SEED).expect("create seed document");

        let mut child = std::process::Command::new(&exe)
            .args(["--exact", "durability_child_loop", "--nocapture"])
            .env(CHILD_PATH_ENV, &path)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("spawn child");
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        std::thread::sleep(Duration::from_millis(pseudo_random_ms(iteration, nanos)));
        // SAFETY: `child.id()` is the live child's pid; SIGKILL cannot be caught.
        let rc = unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGKILL) };
        assert_eq!(rc, 0, "SIGKILL delivered to child");
        let _status = child.wait().expect("reap child");

        let entries = scratch.entries();
        if entries.iter().any(|name| name != "note.wavefunction") {
            leftover_temp_iterations += 1;
        }

        match Store::open(&path, PASSPHRASE) {
            Ok(store) => {
                if is_committed_prefix(store.text()) {
                    opened_clean += 1;
                } else {
                    mixed += 1;
                    eprintln!(
                        "HOLONOMY_DURABILITY iteration={iteration} MIXED text_len={} text_prefix_ok=false",
                        store.text().len()
                    );
                }
            }
            Err(StoreError::NeedsRecovery { discarded }) => {
                match Store::open_recovering(&path, PASSPHRASE) {
                    Ok((recovered, discarded2)) => {
                        if is_committed_prefix(recovered.text()) && discarded2 == discarded {
                            needed_recovery += 1;
                        } else {
                            mixed += 1;
                            eprintln!(
                                "HOLONOMY_DURABILITY iteration={iteration} MIXED_AFTER_RECOVERY discarded={discarded} discarded2={discarded2}"
                            );
                        }
                    }
                    Err(error) => {
                        unreadable += 1;
                        eprintln!(
                            "HOLONOMY_DURABILITY iteration={iteration} UNREADABLE after NeedsRecovery error={error}"
                        );
                    }
                }
            }
            Err(error) => {
                unreadable += 1;
                eprintln!("HOLONOMY_DURABILITY iteration={iteration} UNREADABLE error={error}");
            }
        }
    }

    eprintln!(
        "HOLONOMY_DURABILITY_SUMMARY iterations={iterations} opened_clean={opened_clean} \
         needed_recovery={needed_recovery} unreadable={unreadable} mixed={mixed} \
         leftover_temp_iterations={leftover_temp_iterations}"
    );
    assert_eq!(
        unreadable, 0,
        "unreadable recoveries are a finding, not a pass"
    );
    assert_eq!(mixed, 0, "mixed documents are a finding, not a pass");
    assert_eq!(
        opened_clean + needed_recovery,
        iterations,
        "every iteration must land in a complete committed state"
    );
}

/// Worst-case `save_appended` latency on the filesystem `TMPDIR` points at. Prints
/// its measurements; the numbers are evidence for `LOCAL-QUALIFICATION.md`, recorded
/// by whoever runs it with `--nocapture`.
#[test]
fn save_append_latency_on_current_filesystem() {
    let scratch = Scratch::new("latency");
    let path = scratch.root.join("note.wavefunction");
    let mut store = Store::create(&path, PASSPHRASE, SEED).expect("create seed document");

    let mut samples_ms: Vec<f64> = Vec::with_capacity(30);
    for _ in 0..samples_ms.capacity() {
        let start = Instant::now();
        store.save_appended("y").expect("timed append");
        samples_ms.push(start.elapsed().as_secs_f64() * 1_000.0);
    }
    let mut sorted = samples_ms.clone();
    sorted.sort_by(|a, b| a.partial_cmp(b).expect("finite durations"));
    let median = sorted[sorted.len() / 2];
    let max = sorted.last().copied().unwrap_or(0.0);
    eprintln!(
        "HOLONOMY_SAVE_LATENCY tmpdir={} median_ms={median:.3} max_ms={max:.3}",
        std::env::temp_dir().display()
    );
}
