//! Post-merge protected-document measurements (see `LOCAL-QUALIFICATION.md`,
//! "Post-merge measurements 2026-12-13").
//!
//! One operation per process invocation so peak RSS (measured outside with
//! `/usr/bin/time -v`) is attributable to that operation:
//!
//! ```text
//! protected_bench <create|open|edit|save|compact|passphrase> <text_bytes> <path>
//! ```
//!
//! - `create`: `Store::create_locked` over freshly generated text (includes
//!   Argon2id derivation, sealing every segment, atomic publish, unlock scan).
//! - `open`: `Store::open_locked` (Argon2id + full authentication scan).
//! - `edit`: in-memory `Session::append("x")` only (sealing + session
//!   bookkeeping, no publish/IO), after an untimed unlock. Median of 5.
//! - `save`: `Store::save_appended("x")` (in-memory append *plus* whole-file
//!   atomic publish: temp write + fsync + rename + directory fsync). Median of 5.
//! - `compact`: `Store::save_compacted`, median of 3 on the same open store.
//! - `passphrase`: `Store::save_passphrase_changed`, median of 3 alternating
//!   passphrases on the same open store (full re-seal each time).
//!
//! The generated text is deterministic: paragraphs with mixed-width Unicode
//! and a CRLF paragraph, plus one very long unbroken line, repeated and
//! end-padded with ASCII to the exact requested byte length. The file and
//! passphrase (`bench-pw`) are throwaway local measurement artifacts.

use std::path::PathBuf;
use std::time::Instant;

use holonomy_v7_wavefunction_store::Store;

const PASSPHRASE: &[u8] = b"bench-pw";
const PASSPHRASE_ALT: &[u8] = b"bench-pw-alt";

fn generated_text(target_bytes: usize) -> String {
    let unit = "The quick brown fox jumps over the lazy dog. \
                \u{00E9}\u{20AC}\u{6F22}\u{1F642} caf\u{00E9} na\u{00EF}ve r\u{00E9}sum\u{00E9}.\r\n\
                A second paragraph with ordinary short lines\n\
                and a i\u{0301} combining sequence for good measure.\n";
    let long_line: String = "L".repeat(8 * 1024);
    let block = format!("{unit}{long_line}\n");
    let mut text = String::with_capacity(target_bytes + block.len());
    while text.len() < target_bytes {
        text.push_str(&block);
    }
    text.truncate(target_bytes);
    while !text.is_char_boundary(text.len()) {
        text.pop();
    }
    while text.len() < target_bytes {
        text.push('x');
    }
    debug_assert_eq!(text.len(), target_bytes);
    text
}

fn median_ms(samples_ms: &[f64]) -> f64 {
    let mut sorted = samples_ms.to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).expect("finite"));
    sorted[sorted.len() / 2]
}

fn report(op: &str, text_bytes: usize, path: &std::path::Path, samples_ms: &[f64]) {
    let file_bytes = std::fs::metadata(path).map_or(0, |m| m.len());
    println!(
        "RESULT op={op} text_bytes={text_bytes} file_bytes={file_bytes} n={} median_ms={:.3} max_ms={:.3}",
        samples_ms.len(),
        median_ms(samples_ms),
        samples_ms.iter().copied().fold(0.0f64, f64::max),
    );
}

fn time_each(n: usize, mut f: impl FnMut()) -> Vec<f64> {
    let mut samples = Vec::with_capacity(n);
    for _ in 0..n {
        let start = Instant::now();
        f();
        samples.push(start.elapsed().as_secs_f64() * 1_000.0);
    }
    samples
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    assert_eq!(
        args.len(),
        4,
        "usage: protected_bench <op> <text_bytes> <path>"
    );
    let op = args[1].as_str();
    let text_bytes: usize = args[2].parse().expect("text_bytes");
    let path = PathBuf::from(&args[3]);

    match op {
        "create" => {
            let text = generated_text(text_bytes);
            let samples = time_each(1, || {
                let (store, _lock) =
                    Store::create_locked(&path, PASSPHRASE, &text).expect("create_locked");
                std::hint::black_box(store.text().len());
            });
            report(op, text_bytes, &path, &samples);
        }
        "open" => {
            let samples = time_each(1, || {
                let (store, _lock) = Store::open_locked(&path, PASSPHRASE).expect("open_locked");
                std::hint::black_box(store.text().len());
            });
            report(op, text_bytes, &path, &samples);
        }
        "edit" => {
            let bytes = std::fs::read(&path).expect("read doc");
            let mut session = holonomy_v7_wavefunction_format::Session::unlock(PASSPHRASE, &bytes)
                .expect("unlock");
            let samples = time_each(5, || {
                std::hint::black_box(session.append("x").expect("append").len());
            });
            report(op, text_bytes, &path, &samples);
        }
        "save" => {
            let (mut store, _lock) = Store::open_locked(&path, PASSPHRASE).expect("open_locked");
            let samples = time_each(5, || {
                store.save_appended("x").expect("save_appended");
            });
            report(op, text_bytes, &path, &samples);
        }
        "compact" => {
            let (mut store, _lock) = Store::open_locked(&path, PASSPHRASE).expect("open_locked");
            let samples = time_each(3, || {
                store.save_compacted().expect("save_compacted");
            });
            report(op, text_bytes, &path, &samples);
        }
        "passphrase" => {
            let (mut store, _lock) = Store::open_locked(&path, PASSPHRASE).expect("open_locked");
            let mut use_alt = false;
            let samples = time_each(3, || {
                use_alt = !use_alt;
                let pw: &[u8] = if use_alt { PASSPHRASE_ALT } else { PASSPHRASE };
                store
                    .save_passphrase_changed(pw)
                    .expect("save_passphrase_changed");
            });
            report(op, text_bytes, &path, &samples);
        }
        other => panic!("unknown op {other}"),
    }
}
