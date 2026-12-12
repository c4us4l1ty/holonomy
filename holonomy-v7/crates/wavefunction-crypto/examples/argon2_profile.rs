//! Times `argon2id_derive` at the design §4 profile (RFC 9106 second-recommended:
//! `m = 64 MiB`, `t = 3`, `p = 4`, 32-byte output) on the local machine.
//!
//! Runbook Task A (`LOCAL-QUALIFICATION-RUNBOOK.md` §2): at least 10 iterations, a fresh
//! 16-byte salt per derivation, `min / median / p95 / max` wall-clock statistics. Peak
//! memory is measured outside the process with `/usr/bin/time -v`, not here. Derived key
//! material is never printed.

use std::hint::black_box;
use std::time::Instant;

use holonomy_v7_wavefunction_crypto::{ARGON2_SALT_LEN, argon2id_derive};

const ITERATIONS: usize = 15;
const PASSPHRASE: &[u8] = b"local-qualification-timing-passphrase";

fn fresh_salt() -> [u8; ARGON2_SALT_LEN] {
    let nonce =
        holonomy_v7_wavefunction_crypto::random_nonce().expect("OS CSPRNG must be available");
    let mut salt = [0u8; ARGON2_SALT_LEN];
    salt.copy_from_slice(&nonce[..ARGON2_SALT_LEN]);
    salt
}

fn percentile(sorted: &[f64], pct: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let rank = (pct / 100.0 * sorted.len() as f64).ceil() as usize;
    let idx = rank.saturating_sub(1).min(sorted.len() - 1);
    sorted[idx]
}

fn main() {
    // One untimed warm-up so allocation/thread-pool first-use costs are not charged to the
    // first sample.
    let warm = argon2id_derive(PASSPHRASE, &fresh_salt()).expect("warm-up derivation");
    black_box(warm);

    let mut samples_ms: Vec<f64> = Vec::with_capacity(ITERATIONS);
    for i in 0..ITERATIONS {
        let start = Instant::now();
        let key = argon2id_derive(PASSPHRASE, &fresh_salt()).expect("timed derivation");
        let elapsed = start.elapsed();
        black_box(key);
        let ms = elapsed.as_secs_f64() * 1_000.0;
        samples_ms.push(ms);
        println!("iteration={} elapsed_ms={ms:.3}", i + 1);
    }

    let mut sorted = samples_ms.clone();
    sorted.sort_by(|a, b| a.partial_cmp(b).expect("finite durations"));
    let min = sorted.first().copied().unwrap_or(0.0);
    let max = sorted.last().copied().unwrap_or(0.0);
    let median = percentile(&sorted, 50.0);
    let p95 = percentile(&sorted, 95.0);
    println!(
        "iterations={} min_ms={min:.3} median_ms={median:.3} p95_ms={p95:.3} max_ms={max:.3}",
        samples_ms.len()
    );
}
