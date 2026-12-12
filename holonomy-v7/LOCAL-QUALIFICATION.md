# Local qualification results

Hardware: 13th Gen Intel Core i5-13420H (12 threads), 16 GiB RAM, Fedora Linux 45
Workstation, kernel 7.3.4-300.fc45.x86_64, Micron MTFDKCD512QGN-1BN1AABLA 512 GB NVMe
(drive write-cache setting not queried). CPU governor `powersave`; battery `Charging`
(plugged in). The machine was **not idle** during Task A: load average 5.6–10.3 on
12 threads (owner's desktop/Firefox). Numbers below are therefore an upper-bound
characterisation on a busy laptop, not a quiet-machine measurement.
Date: 2026-12-12    Commit under test: `d7da580` (origin/main tip; branch
`local-qualification` cut from it)

## Preflight

- Toolchain: `rustc +1.99.1` used explicitly (the default `rustc` on PATH is 1.98.1,
  below the workspace `rust-version = "1.99"`; 1.99.1 is the workflow-pinned toolchain).
- `cargo +1.99.1 fmt` over the seven CI-formatted packages: clean.
- `python3 scripts/check_offline.py`: PASS (static tripwire only; not proof of no
  network capability).
- `cargo +1.99.1 test --locked --workspace`: **does not build on this machine** —
  `yeslogic-fontconfig-sys` (GPUI dependency) fails because the system `fontconfig`
  pkg-config package is absent (`libfontconfig1-dev` not installed; installing it
  needs sudo, which is unavailable non-interactively). This is an environment gap in
  the GPUI crates, not a code failure of the `wavefunction-*` crates.
- Same command restricted to the five `wavefunction-{size,kat,crypto,format,store}`
  packages: **117 passed, 0 failed**. Tasks A–D below are therefore measured against a
  green baseline for the crates they touch; Task E (GPUI shell) is blocked by the
  missing system libraries above until they are installed.
- Pre-existing warning noted, not fixed under Task A: `unused import: AeadCore` in
  `wavefunction-crypto/src/lib.rs:18` (release build).

## A. Argon2id profile (m=64MiB t=3 p=4)

Example: `crates/wavefunction-crypto/examples/argon2_profile.rs` — 15 timed
`argon2id_derive` calls per run with a fresh 16-byte salt each, plus one untimed
warm-up. Key material is never printed. Three runs were taken through
`cargo run --release` (run 1's peak RSS, 220,140 KiB, includes compilation and is
discarded); three further runs timed the built binary directly, which is the RSS
figure to use. `/bin/true` peak RSS on the same machine: 1,428–1,492 KiB.

| run | min ms | median ms | p95 ms | max ms | peak RSS |
| --- | --- | --- | --- | --- | --- |
| cargo 1 | 200.347 | 210.288 | 378.349 | 378.349 | (discarded: build included) |
| cargo 2 | 198.104 | 211.849 | 270.789 | 270.789 | 70,144 KiB (cargo wrapper) |
| cargo 3 | 232.372 | 265.799 | 316.221 | 316.221 | 70,356 KiB (cargo wrapper) |
| binary 1 | 267.492 | 322.945 | 397.436 | 397.436 | 67,540 KiB |
| binary 2 | 207.451 | 288.119 | 361.046 | 361.046 | 67,448 KiB |
| binary 3 | 231.179 | 294.345 | 373.410 | 373.410 | 67,472 KiB |

- Peak RSS (binary): 67,448–67,540 KiB ≈ 65.9 MiB, i.e. ≈ 64.5 MiB above the
  `/bin/true` baseline — consistent with the 64 MiB Argon2id arena plus process
  overhead. The ≥ 64 MiB-above-baseline check passes, narrowly.
- Stability: the two quietest runs agree (medians 210–212 ms), but across all six
  runs medians span 210–323 ms. The runbook's ~10% median-stability acceptance is
  **not** met on this machine as-is; the spread tracks the machine's load
  (5.6–10.3) and `powersave` governor. Read every figure above as "≤ this, on a
  busy laptop", not as the profile's cost on an idle machine.
- Lowest supported device (Android floor / confined Linux target): **not measured**.
  That measurement is still owed before any unlock-latency promise.

Verdict: acceptable for unlock UX on this class of CPU — median ≈ 0.21–0.32 s and
p95 ≤ ≈ 0.40 s even under load, well under the ~1 s line in the runbook — **if**
re-confirmed on the slowest supported device. Constants unchanged (changing them
is a format change; the header records and range-checks `kdf_m/kdf_t/kdf_p`).

## B. Durability, per filesystem

Test: `crates/wavefunction-store/tests/durability.rs`
(`random_kill_never_yields_mixed_or_unreadable_document`, `#[ignore]`d for CI speed;
run locally with `--ignored --nocapture`). A child process loops `save_appended("x")`
on a real file; the parent `SIGKILL`s it after a pseudo-random 0–50 ms, then reopens
and checks the recovered text is the seed followed by `x`s only (every save is one
commit), accepting `NeedsRecovery` only if `open_recovering` returns a complete
committed prefix and the same discarded count. 100 iterations per filesystem,
release build, 2026-12-12, same machine as §A.

| filesystem | mode | iterations | unreadable | mixed | worst save latency |
| --- | --- | --- | --- | --- | --- |
| tmpfs (`/tmp`, RAM) | SIGKILL | 100 | 0 | 0 | 0.362 ms max (median 0.252 ms, release, 30 saves) |
| btrfs (native NVMe, `target/durability-tmp-btrfs`) | SIGKILL | 100 | 0 | 0 | 4.887 ms max (median 2.819 ms, release, 30 saves) |
| ext4 | — | 0 | — | — | not measured: loopback mount denied (no sudo; `losetup` in a user namespace returns Permission denied) |
| xfs | — | 0 | — | — | not measured: same loopback block as ext4 |

- All 100 iterations on each filesystem reopened cleanly via `Store::open`
  (100 opened_clean, 0 needed_recovery, 0 unreadable, 0 mixed). No iteration left a
  temp sibling behind (`leftover_temp_iterations=0` on both; the temp file appears
  to be consumed by the rename or removed before the kill windows landed — recorded
  as observed, not explained further).
- **Power-cut mode: not run.** It needs a VM or rebootable machine and write-cache
  control; none is available here. SIGKILL leaves the OS page cache intact, so
  these results are software-level atomicity evidence only. They do not show that
  a completed `fsync` survives a power cut on either filesystem.
- Windows: not measured (this is a Linux machine). `sync_directory` is a no-op off
  Unix (`persist.rs`), so Windows durability remains unproven by construction.
- Debug-build tmpfs latency was also seen (median 4.656 ms / max 8.697 ms); the
  release figures in the table are the ones to quote.

Verdict: on tmpfs and btrfs, the strongest sentence the product may use is
"interrupting a save (process kill) leaves either the previous or the new complete
document, never a mixture" — software atomicity on those two filesystems, at the
process-kill level only. No power-loss sentence for any filesystem.

## C. X-Wing KAT at draft 11

Not run yet.

## D. Independent review packet

Not written yet.

## E. App wiring

Not run yet. Blocked on the missing GPUI system libraries recorded under Preflight.

## Open findings

- Workspace `cargo test --locked --workspace` cannot build on this machine
  (missing `libfontconfig1-dev` for `yeslogic-fontconfig-sys`). Environment gap,
  not a code finding; blocks Task E.
- Task A median stability (~10%) not met under local load; see §A.
