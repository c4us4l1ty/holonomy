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

- Pinned revision: `draft-connolly-cfrg-xwing-kem-11` (23 September 2026 text),
  label `5c2e2f2f5e5c`, `ss = SHA3-256(ss_M ‖ ss_X ‖ ct_X ‖ pk_X ‖ label)`,
  sizes pk 1216 / ct 1120 / ss 32 (draft §5.1, §5.3, §5.4).
- Vector source 1: Appendix C of the draft text fetched 2026-12-12 from
  `https://www.ietf.org/archive/id/draft-connolly-cfrg-xwing-kem-11.txt`
  (3 vectors with seed/sk/pk/eseed/ct/ss).
- Vector source 2 (cross-check): the datatracker copy of the same draft
  revision (`datatracker.ietf.org/doc/draft-connolly-cfrg-xwing-kem/11/`),
  fetched the same day; every `ss`/`sk` value and the pk/ct chunks are
  present verbatim in both. The extracted values were additionally produced
  by two independent parses of Appendix C (page-header-stripped re-parse)
  with identical results — a transcription guard against the page-break
  headers interleaved in the txt.
- **`sk` size correction vs the runbook:** the runbook quoted 2464 bytes.
  Draft-11 §5.1/§5.2 defines the packed decapsulation key as a **32-byte
  seed** (`sk == seed` in Appendix C), expanded with `SHAKE256(sk, 96)`
  into ML-KEM `KeyGen_internal` material and the X25519 secret. 2464 is
  the expanded ML-KEM-768 decapsulation-key size — a different object.
  The fixture/harness now carry `sk` at the draft's 32 bytes
  (`XWING_SK_LEN`), preferred option from runbook §4 step 4.
- Fixtures: `crates/wavefunction-kat/fixtures/xwing-draft-11-{1,2,3}.kat`
  (one vector per file — the existing fixture format is one vector per
  file, so the runbook's single suggested filename became three). Each
  fixture is **self-contained**: it carries `sk` and `eseed` as fields, so
  the file alone reproduces the KAT without a hardcoded test constant.
  `XWingVector::eseed` was added for this (shape-checked at 64 bytes even in
  CI's feature-less run, so a truncated seed cannot silently disable the
  encapsulation half).
- Backend (feature `xwing-backend`, test/qualification only; shipped
  harness links none of this): combiner written from draft §5 text;
  RustCrypto `ml-kem` 0.3.4 (its README states it implements ML-KEM as
  described in FIPS 203 final), `x25519-dalek` 2.0.1, `sha3` 0.10.x
  (0.12 removed SHAKE256), `chacha20poly1305` 0.10 for the AEAD trait
  methods, `getrandom` 0.2 for randomized encapsulation entropy in tests.
  No `x-wing` crate is used. `Cargo.lock` carries the new entries in this
  commit; `check_offline.py` passes with them present.
- Result JSON (`cargo run --release -p holonomy-v7-wavefunction-kat
  --features xwing-backend --bin wavefunction-kat-report --
  crates/wavefunction-kat/fixtures --pinned-draft 11`):

  ```json
  {"type":"vector","file":"crates/wavefunction-kat/fixtures/sample-aead-shapes.kat","kind":"aead","pt_len":100,"ct_len":116,"outcome":"shape_ok"}
  {"type":"vector","file":"crates/wavefunction-kat/fixtures/sample-shapes.kat","kind":"xwing","draft":11,"pinned_draft_ok":true,"pk_len":1216,"ct_len":1120,"ss_len":32,"outcome":"shape_ok"}
  {"type":"vector","file":"crates/wavefunction-kat/fixtures/xwing-draft-11-1.kat","kind":"xwing","draft":11,"pinned_draft_ok":true,"pk_len":1216,"ct_len":1120,"ss_len":32,"outcome":"match"}
  {"type":"vector","file":"crates/wavefunction-kat/fixtures/xwing-draft-11-2.kat","kind":"xwing","draft":11,"pinned_draft_ok":true,"pk_len":1216,"ct_len":1120,"ss_len":32,"outcome":"match"}
  {"type":"vector","file":"crates/wavefunction-kat/fixtures/xwing-draft-11-3.kat","kind":"xwing","draft":11,"pinned_draft_ok":true,"pk_len":1216,"ct_len":1120,"ss_len":32,"outcome":"match"}
  {"type":"result","fixtures":5,"checked":5,"failures":0,"backend":"xwing-draft11-rustcrypto"}
  ```

  The same command without `--features xwing-backend` reports
  `"outcome":"shape_ok"` for every fixture and `"backend":"none"` —
  that is CI's mode and must never be described as a KAT pass. The
  library test `backend_xwing::tests::draft11_vectors_match` additionally
  asserts, per vector: pk derivation from `sk`, decapsulation `Match`,
  and `EncapsulateDerand(pk, eseed)` reproducing `ct`/`ss` exactly.
- **CI now gates this KAT.** The workflow previously ran only the
  shape-only step, so the real crypto result existed only in this document
  and could regress silently. A second step ("Run the real draft-11 X-Wing
  KAT against the backend", `--features xwing-backend`) now fails the build
  on any `mismatch`, and the CLI additionally checks `EncapsulateDerand`
  per vector (`encapsulation: match|mismatch|not_checked`) rather than
  leaving that to the unit test alone. `not_checked` is not a pass.
- The existing AEAD KAT (XChaCha20-Poly1305 draft A.3) is unchanged and
  still passes in `wavefunction-crypto` tests; the shipped all-zero AEAD
  fixture still mismatches through the backend by design (shape-only
  placeholder, pinned by a test so the distinction cannot blur).

Decision: **adopt the draft-11 construction** as the pinned KEM design —
interoperability at the pinned revision is now proven against a backend
built from the draft text, not against a crate's own X-Wing type.
**Do not yet adopt any crate as the production KEM backend**: `ml-kem`
0.3.4 is pre-1.0 and unaudited, and independent review (Task D) is
outstanding. The format crates still implement no KEM slot.

## D. Independent review packet

Path: `holonomy-v7/REVIEW-PACKET.md` — written 2026-12-12, commit-scoped to
`d7da580` (in-scope library sources unchanged through `55e80fc`). Contains
scope, primitive inventory with pinned versions, construction summary citing
design §§3–9, our own weakness/non-claim list, the attack list, out-of-scope
items, and an uncontacted candidate-reviewer table (no quotes obtained; the
runbook forbids contacting anyone and no cost/lead-time figures are invented).
Design §14 was checked: it states the independent review is outstanding, and
§13 explicitly disclaims audit status — no drift found, so no design wording
was changed for Task D. **Review itself: not performed** — it needs a human
reviewer and budget, which this packet cannot self-supply.

## E. App wiring

Wired into `crates/gpui-core-check` (GPUI shell), alongside — not instead of —
the existing `.md` import/export. Operations, mapped 1:1 onto
`wavefunction-store` as the runbook requires:

- **Open** → `Lock::try_exclusive` then `Store::open` (lock kept with the store
  for the shell's lifetime); on `NeedsRecovery`, `Store::open_recovering` and
  the status line reports the discarded byte count. The editor draft is
  replaced only after the store authenticates the file.
- **Create** → `prompt_for_new_path` + `Store::create` (refuses to clobber;
  the refusal is shown), lock taken immediately after and kept. Passphrase is
  entered twice through the bounded `text-window` draft and must match;
  mismatches create nothing.
- **Unsaved indicator** → `Store::set_draft` synced from the editor buffer;
  dirty state is what `save_compacted` refuses on.
- **Save** → `Store::save_appended` with only the appended suffix
  (= draft minus `saved_text` prefix). **Append-only limitation:** an edit
  *before* the last saved text cannot be represented by the append-only store
  without rewriting history, so it is refused with an explicit status and the
  on-disk document is left unchanged (pinned by
  `protected_save_without_document_and_mid_text_edit_are_refused_honestly`).
- **Compact** → `Store::save_compacted` (refuses while dirty; surfaced).
- **Rotate keys** → `Store::save_rekeyed` (epoch rotation under the same
  passphrase). **Passphrase change** is now implemented as its own operation
  (`Session::change_passphrase` / `Store::save_passphrase_changed`, shell
  button + `Ctrl+Shift+P`, confirm-twice prompt): fresh salt and master key,
  file key re-wrapped, and *every record re-sealed* under the new header
  hash with fresh nonces — a header-only rewrite would break every record's
  AAD. The earlier discrepancy note (the runbook mapped passphrase change to
  `save_rekeyed`, which only rotates epochs) is resolved by this operation
  existing separately; history, epochs, and `file_id` are preserved.
- **Errors** → distinct statuses: `Conflict` ("changed outside the app"),
  `NewerVersion` ("written by a newer version — update the app"), `Locked`
  ("Another window has this open"), `UnsavedChanges`, `NoDocument`,
  `TooLarge`, `NeedsRecovery` (recovered wording with count), and
  `Io`/`Format`/`Publish` as one generic-but-honest failure. No status ever
  says "Encrypted", "durable across power loss", or "post-quantum".
- **Cap decision (runbook §6):** `.wavefunction` open does not inherit the
  `.md` path's rules; the store's `TooLarge` (64 MiB) governs file size.
  However the shell's editor draft is hard-bounded at 64 KiB, so a document
  whose text exceeds the draft is **refused whole, never truncated into the
  draft** (pinned by `protected_document_larger_than_the_draft_is_refused_not_truncated`).

Passphrase prompt: bounded `text-window` draft, masked rendering (bullet
count only, never an accessibility value), cleared on submit/cancel, owns the
keyboard while pending (Esc cancels, Enter submits). Entry runs synchronously
on submission (Argon2id cost on the UI thread in this prototype — recorded,
not hidden).

Tests (`cargo test -p holonomy-v7-gpui-core-check`, 53 passed / 0 failed,
2026-12-12): the 13 new protected tests
(`protected_create_type_save_reopen_round_trips`,
`protected_open_wrong_passphrase_and_missing_file_leave_draft_unchanged`,
`protected_second_open_reports_locked`,
`protected_external_change_is_refused_on_save`,
`protected_newer_version_says_update_and_leaves_file_untouched`,
`protected_open_recovers_and_reports_discarded_bytes`,
`protected_document_larger_than_the_draft_is_refused_not_truncated`,
`protected_compact_refuses_unsaved_then_succeeds_after_save`,
`protected_save_without_document_and_mid_text_edit_are_refused_honestly`,
`protected_rekey_rotates_epoch_and_reopens`,
`passphrase_prompt_create_requires_matching_twice_and_clears_input`,
`store_error_status_wording_matches_the_runbook_table`,
`wavefunction_path_policy_requires_extension_for_create`) plus all 40
pre-existing shell tests unchanged. `check_offline.py` passes with the store
dependency added.

Environment note: this machine has no root and lacks the GPUI system `-devel`
packages, so the shell was built/tested here against a sysroot assembled in
`/tmp` from `dnf download`ed devel RPMs plus local `.so` symlinks and two
stub `.pc` files — none of that is committed. CI installs the real packages
(`.github/workflows/holonomy-v7.yml` apt step) and remains the build of
record; the stub `.pc` files only satisfied `pkg-config` resolution for
libraries the shell does not link through them.

Not run: native portal/file-picker smoke for `.wavefunction` (the existing
smoke scripts cover `.md`); the picker→passphrase→open path is covered at
the TestPlatform/state-machine level, not by a native X11/Wayland drive.

## Post-merge protected-document measurements (2026-12-13)

Follow-up measurement pass on current `main` (`7e5fecf` plus the bench
example below; measured crates unchanged since `55c15bb`). Method:
`crates/wavefunction-store/examples/protected_bench.rs`, one operation per
process so `/usr/bin/time -v` peak RSS is attributable per operation;
release build (`cargo +1.99.1 build --release`), deterministic generated
text (paragraphs with mixed-width Unicode + CRLF, one 8 KiB unbroken line,
ASCII end-padding to the exact byte length). Sizes are plaintext text
bytes; file bytes are the encrypted record stream. `edit` = in-memory
`Session::append("x")` only (no publish) — the protected-save path's
in-memory component, **not** a UI keystroke (draft-model edits are
measured separately in the corrected Reading below); `save` = `Store::save_appended`
(append + whole-file atomic publish); `compact`/`passphrase` are medians
of 3 on one open store; `save`/`edit` medians of 5.

Hardware: 13th Gen Intel Core i5-13420H (12 threads), 16 GiB RAM, Fedora
Linux 45, kernel 7.3.4-300.fc45.x86_64, Micron 512 GB NVMe (native btrfs
rootfs; `/tmp` is tmpfs). Governor `powersave`, battery discharging, load
average 2.4–2.8 at start and variable during the runs — treat timings as
same-machine observations under a powersave governor on battery, not
quiet-machine figures. `/bin/true` peak RSS baseline: 1,492 KiB.

### tmpfs (`/tmp`)

| text bytes | op | median ms | max ms | peak RSS KiB |
| --- | --- | --- | --- | --- |
| 65,536 | create | 596.9 | 596.9 | 67,596 |
| 65,536 | open | 593.6 | 593.6 | 67,928 |
| 65,536 | edit | 0.34 | 0.40 | 67,724 |
| 65,536 | save | 0.45 | 0.67 | 67,848 |
| 65,536 | compact | 0.38 | 0.50 | 67,972 |
| 65,536 | passphrase | 252.4 | 302.1 | 68,164 |
| 1,048,576 | create | 639.2 | 639.2 | 69,728 |
| 1,048,576 | open | 482.7 | 482.7 | 68,772 |
| 1,048,576 | edit | 4.59 | 4.95 | 68,856 |
| 1,048,576 | save | 3.97 | 4.85 | 69,000 |
| 1,048,576 | compact | 4.04 | 4.68 | 69,192 |
| 1,048,576 | passphrase | 198.8 | 240.2 | 73,976 |
| 10,444,864 | create | 535.4 | 535.4 | 88,320 |
| 10,444,864 | open | 591.5 | 591.5 | 78,036 |
| 10,444,864 | edit | 47.1 (repeat 41.2) | 50.0 | 77,412 |
| 10,444,864 | save | 39.7 (repeat 38.7) | 62.0 | 78,184 |
| 10,444,864 | compact | 55.8 | 60.1 | 78,056 |
| 10,444,864 | passphrase | 315.9 | 382.6 | 108,720 |

File sizes: 65,536 → 65,909 bytes; 1,048,576 → 1,049,939; 10,444,864 →
10,455,731 (record/commit overhead ≈0.1%).

### btrfs (native NVMe rootfs, real fsync)

| text bytes | op | median ms | peak RSS KiB |
| --- | --- | --- | --- |
| 1,048,576 | create | 597.2 | 70,080 |
| 1,048,576 | save | 16.5 | 68,764 |
| 1,048,576 | compact | 9.2 | 68,844 |
| 10,444,864 | create | 644.8 | 88,120 |
| 10,444,864 | save | 58.2 | 77,828 |
| 10,444,864 | compact | 89.3 | 77,912 |

### Reading (corrected 2026-12-13, same day, after review)

The first version of this section overclaimed in four places. Corrected
statements, with the additional measurements taken to support them:

- **"Edit" is the protected-save path, not a keystroke.** The `edit` op
  times in-memory `Session::append` in the format crate. It says nothing
  directly about editor input latency. Measured separately with the
  existing draft baseline (`cargo bench -p holonomy-v7-text-window
  --bench draft_baseline`, 200 iterations after warmup, same machine,
  release): `single_byte_edit` on `MarkdownDraft` at 10 MiB is
  **p50 0.183 ms / p95 0.254 ms**, and at 16 KiB p50 0.0013 ms — inside
  the design's provisional ≤8 ms budget by a wide margin. So ordinary
  editor input is *not* shown to miss any budget; the 41–47 ms figure
  belongs to the save path (deferred to explicit save/autosave), and
  the earlier "misses by ~5×" sentence is withdrawn.
- **The scan is a measured component estimate, not an isolated proof.**
  Component ops added to `protected_bench` (same machine, release):
  Argon2id derive alone 225–264 ms median; `publish_atomically` of the
  whole file 5.3 ms (tmpfs) / 44.9 ms (btrfs) at 10 MiB; one-byte
  `seal_record` 0.004 ms; whole-file `Vec` clone 1.05 ms at 10 MiB.
  `Session::append` (41–47 ms at 10 MiB) is layout walk + 2 seals +
  `commit_appended`'s full `scan_with_key`. Sealing (~0.01 ms) and
  cloning (~1 ms, and current code no longer clones in
  `commit_appended`) cannot explain the remainder, so a whole-file
  decrypt-and-authenticate scan is the plausible major cost — by
  subtraction, not by direct isolation. Cross-check by subtraction:
  `Store::open` (591 ms, single sample) pays Argon2 twice
  (recover scan, then unlock) plus two scans; (591 − 2×~240)/2 ≈
  55 ms per scan, the same order as the append remainder. The
  previously claimed "~5× payoff from incremental verification" is
  **withdrawn as unestablished**: it assumed the scan is the whole
  remainder and that incremental verification would cost ~0. Neither
  is measured. What is established: publish (directly measured) is
  5 ms tmpfs / 45 ms btrfs at 10 MiB, so `save` ≈ append-path +
  publish within cross-process noise, and any optimization decision
  needs the scan isolated (e.g. an instrumented build) first.
- **RSS is a process-lifetime high-water mark.** Every op process here
  opens the document first, so the 64 MiB Argon2 arena peak is already
  in the high-water mark before any later phase runs, and allocator
  retention means later phases may reuse that heap without raising
  RSS. Per-op RSS above therefore bounds, but does not attribute,
  phase memory. In particular the passphrase-change peak (108,720 KiB
  at 10 MiB) shows the process *reached* that high-water mark during
  the run; how much of the excess over the ~78 MiB open/edit/save
  peaks is old+new bytes coexisting vs. arena retention is **not**
  separated by this experiment. The earlier "removing the copies
  saves ≤20 MiB" was an arithmetic bound from buffer sizes, not a
  measurement; a direct comparison (same op with/without the copy) or
  phase-specific RSS sampling would be needed to claim a saving.
- **Argon2id dominates fixed cost** (unchanged): create/open ~0.5–0.65 s
  at every size; create pays it twice (write + unlock), open pays it
  twice (recover scan + unlock) — see breakdown above. Passphrase
  change includes one derivation plus a full decrypt/re-seal pass.
- **Compact** re-encrypts from resident text without the per-append
  scan: 56 ms tmpfs / 89 ms btrfs at 10 MiB. Its cost is seal-all +
  publish, both now measured components above.
- **Passphrase change** at 10 MiB: 316 ms median incl. one Argon2id
  derivation. Fine as an explicit rare action; not a per-save path
  (it never was one).

### Transfer-boundary recommendation (LONG-DOCUMENT-DESIGN §5, option (a) vs (b))

Structural materializations at 10 MiB (by construction, not RSS
measurement): session text (~10 MiB) + session file bytes (~10 MiB)
resident in the store; shell-side `flatten_for_transfer` adds one full
`String` (~10 MiB) transiently on create/save/sync. Whether removing
them lowers *peak RSS* by that amount is unproven for the high-water
reasons above; what is proven is that the flatten is one bounded copy
on an explicit transfer path, while the measured save-path costs are
the Argon2 derivations, the per-append scan (estimated, above), and
whole-file publish (measured: 5 ms tmpfs / 45 ms btrfs at 10 MiB).

**Recommendation: keep Part B parked.** The deferral no longer rests
on a quantified "~5×" or "~20 MiB saved" claim — those are withdrawn.
It rests on: (1) UI draft edits measure 0.18 ms p50 at 10 MiB, so no
interactive-latency problem is demonstrated; (2) the dominant measured
save costs are Argon2id, publish, and (by subtraction) the append scan,
none of which option (a) removes; (3) option (a) is a
correctness-sensitive change to the crypto-adjacent write path
(design §5 sequencing item 3). Before choosing any optimization, in
order: isolate the scan cost directly, measure actual UI-path edits
end-to-end in the shell (draft baseline covers the model op only),
and only then decide. Option (b) (declared `flatten_for_transfer` +
`transfer_boundary_tests` guard) stands meanwhile.

### Accessibility 4 KiB limit: intentional bound; boundary typing now tested

`MAX_NATIVE_TEXT_QUERY_BYTES` (4 KiB) in `gpui-core-check` is the native
text-query bound by design (design §5 budget: every payload handed to
GPUI/AccessKit ≤4 KiB). The AT-SPI value is `accessibility_preview_value`
= `preview_window.text(draft)` — the current ≤4 KiB preview window, with
window-local selection offsets — never the whole document. The limit
smoke's fixture (4,095 bytes + caret at end) fits exactly one preview
window, so the AT-SPI value equals the whole fixture and an
over-window keystroke is refused by the native replacement window
checks; that is why the script reads like a "4 KiB editor limit". It
is not the draft cap (10 MiB).

The earlier "not a defect" dismissal was stronger than the evidence:
a refusal at the preview-window boundary *could* be a user-visible
limitation even with a correct bound. Two focused tests now cover the
keystroke level (review follow-up, 2026-12-13):

- `typing_across_the_4k_preview_boundary_inserts_and_advances_the_caret`:
  dispatched keystrokes at a >8 KiB draft insert across global byte
  4096, the caret advances past it, the window contains the caret, and
  **two** backspaces cross back below 4096 (one backspace alone only
  reaches exactly 4096 — the first version of this test claimed more
  than it asserted; corrected).
- `typing_at_a_full_preview_windows_end_matches_the_smoke_scenario`:
  the smoke's exact fixture (4,095 bytes, caret at the end, window
  exactly full). Dispatched `q` fills the window to 4,096; dispatched
  `z` at the full window's end is **accepted** — text grows to 4,097,
  caret to 4097, the window shifts by one, and the accessibility
  payload stays ≤4 KiB window-local text.

So the smoke's refusal does **not** reproduce through dispatched
keystrokes/TestPlatform input. Whether it reproduces on the native
X11 path (xdotool → IME commit → `replace_and_mark_text_in_range`)
was not determinable on this machine (no Xvfb/xdotool; CI verdict was
still pending at review time). If the native path also accepts, the
smoke's "value unchanged" expectation is wrong and should assert the
window-shifted value instead; if it refuses, the restriction is
specific to that path and remains a potential user-facing limitation
to investigate there. No claim is made here about a real screen
reader beyond the existing smoke.

## Open findings

Nothing found by Tasks A–E is a code defect in the measured paths: Task B
produced 0 unreadable and 0 mixed recoveries, and Task C matched at the
pinned draft. The following remain open qualifications, not findings against
the code as measured:

- **Power-loss durability unmeasured everywhere.** SIGKILL injection (§B) is
  software-level only; power-cut mode, ext4/xfs loopback, and Windows
  (`sync_directory` no-op off Unix) are blocked/unrun here.
- **Argon2id on the lowest supported device unmeasured** (§A; laptop-only,
  under load; ~10% median-stability criterion not met on this busy machine).
- **Independent cryptographic review not performed** (§D packet written;
  needs a human reviewer and budget).
- **No production KEM backend adopted** (§C decision): draft-11 construction
  proven interoperable; `ml-kem` 0.3.4 remains pre-1.0/unaudited and the
  format crates implement no KEM slot.
- ~~Runbook/API discrepancy (§E): passphrase change mapped to
  `save_rekeyed`~~ — resolved: `save_passphrase_changed` now exists as its
  own operation (see §E); `save_rekeyed` remains epoch rotation only.
- **Shell limitations (§E):** protected saves are append-only (mid-text
  edits refused honestly); documents larger than the 10 MiB editor draft are
  refused whole; native `.wavefunction` picker smoke not run (TestPlatform
  coverage only); passphrase submission runs Argon2id on the UI thread.
- **Long documents are a larger cap, not chunked editing.** The draft holds the
  whole document in one `String` and reserves its capacity up front, so the
  ceiling is now 10 MiB at a permanent ~10 MiB reservation, not a piece table.
  `chunked_source.rs` / `viewport_adapter.rs` remain unwired prototypes. The
  preview is still a 4 KiB moving window, and every edit is O(document).
  Measured: a 3-record document round-trips through create/open, appending past
  a record boundary preserves text, and a text past the store's 64 MiB open
  bound is refused before sealing. Not measured: editing latency or RSS at 10 MiB.
- **Screen-reader qualification pending:** the AT-SPI smoke now runs in CI
  (`scripts/native_x11_accessibility_smoke.sh`), but it inspects the
  accessibility tree and bounded value only. It launches no screen reader and
  captures no speech, so no announcement or usability claim is made. The Orca
  procedure is `SCREEN-READER-QUALIFICATION.md`; that gate stays open.
- **Local build environment:** the GPUI shell built here only against a
  `/tmp` sysroot assembled from downloaded devel RPMs (no root available);
  CI's apt-installed packages remain the build of record.
