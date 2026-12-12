# Local qualification runbook

**Audience:** a coding agent running on the owner's own hardware, told only "follow this file".

**Purpose:** finish the five qualifications that cannot be done in the hosted CI sandbox, and
**record the evidence into the repository** so the design document and `BUILD-PLAN.md` can stop
saying "unmeasured".

Read this whole file before running anything. Sections 0 and 1 are non-negotiable rules;
Sections 2–6 are the five tasks, cheapest first. Section 7 is how to report.

| # | Task | Effort | Needs a human? | Why it is here and not in CI |
| --- | --- | --- | --- | --- |
| A | Argon2id timing + peak memory | ~1 h | no | wall-clock on *your* CPU, not a shared runner |
| B | Power-loss durability per filesystem | 1–2 days | no | needs reboots/VMs and a filesystem you own |
| C | X-Wing KAT at the pinned draft | ~1 day | no | needs a dependency decision and real vectors |
| D | Independent review packet | ~1 day | **yes** (budget + a reviewer) | independence cannot be self-supplied |
| E | Wire the store into the app | 2–3 days | no | happens *after* A–C, so the UI text can be honest |

Do them in that order. **A and C change what D's packet says**, so do not send the packet to a
reviewer before A and C are recorded. E last: it is the only task whose user-visible wording
("saved", "recovered", "protected") depends on the other four.

---

## 0. Ground truth you must not contradict

The current implementation is a **format prototype**, not protected storage. It makes **no
confidentiality, durability, or release claim**, and nothing you do here authorises one.

- Repository: `c4us4l1ty/holonomy`. Everything referenced here is already merged to `main`;
  branch from `main`, not from whatever branch the repository happens to be on.
- Workspace root for all Rust work: `holonomy-v7/`.
- Crates that exist:

  | Crate | What it is |
  | --- | --- |
  | `wavefunction-size` | Non-crypto byte accounting, §10 budgets |
  | `wavefunction-kat` | KAT fixture format + `Implementation` trait + runner |
  | `wavefunction-crypto` | HKDF-SHA-256, XChaCha20-Poly1305, Argon2id |
  | `wavefunction-format` | `.wavefunction` header, records, commits, epochs, `Session`, `persist` |
  | `wavefunction-store` | Path-level `Store`, `Lock`, recovery |

- Cargo package names are prefixed: `holonomy-v7-wavefunction-{size,kat,crypto,format,store}`.
  Use `-p holonomy-v7-wavefunction-store`, not `-p wavefunction-store`.
- There is **no X-Wing KEM implementation** anywhere in this repo, deliberately (see Task C).
- There is **no app wiring**: no UI opens a `.wavefunction` file. Task E (§6) covers that.
- CI runs `cargo fmt`, `cargo test --locked --workspace`, `check_offline.py`, and a
  network-namespace assertion. Anything you add must survive all four. Only `vendor/zed` (the
  pinned GPUI) and `vendor/xim-ctext` are vendored; **any other dependency is a new decision**
  that must be justified in the commit and must pass `check_offline.py` (no network clients, no
  SVG parsers) — for the KAT backend, prefer a `cfg(test)`/feature-gated dependency so the
  shipped binary does not link it at all.
- `expect`, `unwrap` and hand-written crypto are fine in **tests**; never in non-test code.

**Do not** invent test vectors, round timing numbers, or "it works" claims. If a measurement is
noisy or a check cannot run, say so and record why. A recorded "not measured, because X" is
worth more than a fabricated number — the whole project's docs work this way.

---

## 1. Rules of engagement

1. **Work on a branch**, never directly on `main`. Name it `local-qualification`.
2. **One task per commit** (or per small group). Commit messages must state what was measured
   and on what hardware.
3. **`cargo fmt` before every commit.** CI enforces it and it is the single most common
   red build in this repo's history.
4. **Every claim gets a file.** Numbers go into `holonomy-v7/LOCAL-QUALIFICATION.md`
   (create it, template in §7), not only into a commit message.
5. **Do not "fix" a failing check by loosening it.** If a KAT fails or a durability test shows
   data loss, that is a *finding*: record it, open an issue, keep the test red. That is the
   entire point of running these locally.
6. **Never delete or weaken an existing test** to make a task pass.

---

## 1a. Preflight — do this before any task

Run from `holonomy-v7/`:

```bash
rustc --version        # must be 1.99.1; the workspace sets rust-version = "1.99", edition 2024
cargo fmt -p holonomy-v7-text-window -p holonomy-v7-gpui-core-check \
          -p holonomy-v7-wavefunction-size -p holonomy-v7-wavefunction-kat \
          -p holonomy-v7-wavefunction-crypto -p holonomy-v7-wavefunction-format \
          -p holonomy-v7-wavefunction-store -- --check
cargo test --locked --workspace
python3 scripts/check_offline.py
```

That `-p` list is copied from the workflow on purpose: CI formats exactly those seven packages
and **not** a blanket `--all`, so `cargo fmt --all` locally can disagree with CI. `check_offline.py`
is a static tripwire (forbidden crates such as network clients and SVG parsers, plus forbidden
Rust constructs) — it is not proof the binary has no network capability, so do not upgrade its
pass into a claim.

If the baseline is not green on your machine, **stop and record that** — a red baseline makes
every later measurement unattributable. Note `Cargo.lock` is checked in and CI builds `--locked`,
so a dependency you add will change the lock file and that change must be in the same commit.

CI is `.github/workflows/holonomy-v7.yml` (toolchain pinned to 1.99.1). Two jobs are known
flaky (the GTK file-picker/portal smoke and IBus/XIM placement); a failure in exactly those is
not your regression, but say which job failed rather than assuming.

---

## 2. Task A — Argon2id cost on your hardware

**Why:** the design's §4 profile (RFC 9106 second-recommended: `m = 64 MiB`, `t = 3`, `p = 4`,
32-byte output) was chosen without ever being timed. The PRD requires a measured figure before
any user-facing promise about unlock latency.

**Where:** `holonomy-v7/crates/wavefunction-crypto/src/lib.rs`, constants around line 222:
`ARGON2_M_KIB = 64 * 1024`, `ARGON2_T = 3`, `ARGON2_P = 4`, `ARGON2_SALT_LEN = 16`,
`MASTER_KEY_LEN = 32`. The entry point is
`argon2id_derive(passphrase: &[u8], salt: &[u8]) -> Result<[u8; 32], CryptoError>`, which errors
(`CryptoError::WrongKeyLength`) on a salt that is not 16 bytes.

### Steps

1. Create `holonomy-v7/crates/wavefunction-crypto/examples/argon2_profile.rs`.
   It must, for **at least 10 iterations**:
   - derive a key with the real constants (`argon2id_derive`) and a fresh 16-byte salt;
   - time each derivation with `std::time::Instant`;
   - report **min / median / p95 / max** wall-clock milliseconds.
2. Measure **peak memory**, not just time. On Linux use
   `/usr/bin/time -v cargo run --release --example argon2_profile` and read
   "Maximum resident set size"; it must be ≥ 64 MiB above the baseline and you should record
   the actual number. On macOS use `/usr/bin/time -l` ("maximum resident set size").
3. Run it **three times** and record all three, so noise is visible.
4. Also record, in one line each: CPU model, RAM, OS + version, and whether the machine was
   on battery / thermally throttled.
5. Decide, and write down, whether the profile is acceptable for the product's unlock UX.
   If median > ~1 s on your hardware say so plainly and recommend a re-measurement on the
   slowest supported device — **do not silently change the constants**; changing them is a
   format change (the header records `kdf_m`/`kdf_t`/`kdf_p`, and readers range-check them).

### Acceptance

- Example runs in `--release`, medians are stable across the three runs (within ~10%),
  peak RSS ≥ 64 MiB, and every number is in `LOCAL-QUALIFICATION.md`.

---

## 3. Task B — power-loss / interruption durability, per filesystem

**Why:** `persist::publish_atomically` does temp-write → `fsync` file → `rename` →
`fsync` directory. CI proved the *mechanism* on one filesystem. Whether a **completed**
`fsync` survives a **power cut** depends on the filesystem and the drive's write cache, and
that has never been tested.

**Where:** `holonomy-v7/crates/wavefunction-format/src/persist.rs`
(`publish_atomically`, `save_document`), `holonomy-v7/crates/wavefunction-store/src/lib.rs`
(`Store::create`, `Store::open`, `Store::open_recovering`, `Store::save_appended`).

### The claim under test, stated precisely

> After an interruption at any point, reopening the path yields **either** the previous
> complete document **or** the new complete document — never a mixture — and `Store::open`
> succeeds on it. If `Store::open` fails with `StoreError::NeedsRecovery`, that is allowed only
> when `Store::open_recovering` on the same bytes returns a *complete* committed document and a
> finite discarded-byte count. An `Io`, `Format`, or `TooLarge` error is a failure of the claim.

Note the strength of what that says: this is **software-level atomicity**. It is *not* a claim
that data survives a yanked power cable, and it is not a claim about *unflushed* bytes — that is
what the power-cut mode below measures. The `temp` sibling file may legitimately survive an
interruption; record whether it does and where, because a stale temp file next to the document is
a real thing the UI should eventually clean up.

### Filesystems to test

At minimum, on Linux: **ext4**, **btrfs**, and **xfs** (one loopback image per filesystem is
fine and is the recommended way to get all three without reinstalling). Also test any
filesystem you actually intend to ship on. On macOS test **APFS**; on Windows **NTFS** (note
that `sync_directory` is a no-op off Unix — see the `#[cfg]` at persist.rs ~229 — so Windows
durability is currently **unproven by construction**; record that, do not paper over it).

### Steps

1. Write `holonomy-v7/crates/wavefunction-store/tests/durability.rs` (an integration test, not
   a unit test) with two modes:
   - **Random-kill mode:** spawn a child process that loops `save_appended` forever on a real
     file, kill it with `SIGKILL` at randomised intervals (0–50 ms), then reopen the file and
     assert exactly the property above. Repeat ≥ 100 times.
   - **Power-cut mode:** run the same loop on a loopback filesystem inside a VM (or a machine
     you can reboot), cutting power rather than killing the process, at randomised points.
     ≥ 20 cuts per filesystem is a reasonable start.
2. For every iteration record: filesystem, iteration index, where the kill landed, which
   document state was recovered (previous / new / unreadable), and — if unreadable — the exact
   error and the byte offset where parsing stopped.
3. Also record the **worst-case save latency** per filesystem (the `fsync` cost), because that
   is the number the product's "saving…" indicator has to live with.

### Acceptance

- For each filesystem: 0 recoveries that are unreadable, and 0 mixtures.
- Any nonzero count of unreadable/mixed results is a **finding**: record it, leave the test
  failing (or `#[ignore]`d with a link to an issue and an explicit note), and state which
  filesystem and which step is at fault.
- `LOCAL-QUALIFICATION.md` states, per filesystem, exactly which sentence the product may use.

### Explicit non-goals

Do not claim Android SAF behaviour from this. It is a different API with different guarantees.

---

## 4. Task C — X-Wing KEM known-answer test at a pinned draft

**Why:** the format has no KEM slot implemented because the available Rust crates are pre-1.0,
unaudited, and target a **different draft** than the design pins. Item 8 of the design's review
table (= §14; cited as "§13 Q8" in §2.1) requires a KAT at a **matched** draft revision. This
task runs that comparison, and is allowed to conclude "do not adopt".

**Current state:** `holonomy-v7/crates/wavefunction-kat/` has the fixture format, shape
validation, an `Implementation` trait (`xwing_encapsulate`, `xwing_decapsulate`, `aead_seal`,
`aead_open`) and a runner. Fixtures under `fixtures/` are **shape-only placeholders** with an
explicit comment saying so. The binary is `wavefunction-kat-report`.

### Steps

1. **Pin the draft first.** The design pins `draft-connolly-cfrg-xwing-kem-11` with
   `label = 5c2e2f2f5e5c` and
   `ss = SHA3-256(ss_M ‖ ss_X ‖ ct_X ‖ pk_X ‖ label)`; sizes `pk` 1216 (ML-KEM-768 1184 +
   X25519 32), `ct` 1120 (1088 + 32), `sk` **32** (see the correction in step 3), `ss` 32 bytes.
   Record the exact draft revision, the source of the vectors, and the fetching date.
2. **Get real vectors** for those sizes from a normative source (the IETF draft's test vectors,
   or a reference implementation's own published KATs). Do **not** type vectors from memory or
   from a blog post — this repository has already been burned twice by hand-copied vectors
   (an RFC 5869 case and an XChaCha nonce). Cross-check any vector against a second
   independent source, and say which two sources.
3. Add them as `fixtures/xwing-draft-11.kat` in the existing fixture format. One vector per
   block, `#` for comments, `key: <hex>` lines, and the fields the harness already enforces:
   ```
   kind: xwing
   draft: 11
   pk: <1216 bytes hex>
   ct: <1120 bytes hex>
   ss: <32 bytes hex>
   ```
   For AEAD vectors the required field is `ct` (ciphertext **including** the 16-byte tag) and
   the parser additionally requires `key` (32), `nonce` (24), `aad`, `pt`; `ct` must be
   `len(pt) + 16`, and a vector whose lengths disagree is a hard error, not a skip.

   **Correction (2026-12-12, measured):** the `sk` size quoted above is wrong for draft 11.
   `sk` is a **32-byte seed** (`XWING_SK_LEN`), expanded with `SHAKE256(sk, 96)`; 2464 is the
   *expanded ML-KEM-768 decapsulation key*, a different object. Add an optional 64-byte
   `eseed` field too (`XWING_ESEED_LEN`) — without it the `EncapsulateDerand` half of
   draft §5.4.1 cannot be checked from the fixture alone, and the KAT silently covers only
   decapsulation. Each real vector should therefore be self-contained:
   ```
   kind: xwing
   draft: 11
   sk: <32 bytes>
   pk: <1216 bytes>
   ct: <1120 bytes>
   ss: <32 bytes>
   eseed: <64 bytes>
   ```
4. **Expect a harness gap here and close it deliberately.** `Implementation::xwing_decapsulate`
   takes only `ct`: the trait has no secret-key parameter, and `XWingVector` carries only
   `pk`/`ct`/`ss` — no `sk`. So a decapsulation KAT can only work if the backend *value* holds
   the matching `sk` for the vector's `pk`. Two honest options, pick one and say which:
   - **Preferred:** extend the fixture format with an `sk` field (X-Wing `sk` is 2464 bytes;
     confirm the exact field order against the pinned draft text rather than from memory, since
     it is one of the things that moved between early revisions), shape-check it in `XWingVector`,
     and construct the backend from it per vector. This is a change to the KAT crate and its CI
     directory check, so it needs its own commit and a test.
   - **Acceptable but weaker:** keep `pk`/`ct`/`ss` only and construct the backend from an `sk`
     you obtain out-of-band, with a test that first asserts `sk`'s public half equals `pk`. If
     you do this, the vector file alone is not a reproducible KAT and `LOCAL-QUALIFICATION.md`
     must say so.
   Do not invent an `sk`, and do not quietly change the trait signature without noting that
   `run_xwing`'s contract changed.
5. Implement `Implementation` (`xwing_encapsulate`, `xwing_decapsulate`, `aead_seal`,
   `aead_open`) in a **test-only** module behind a feature flag, so the shipped crate keeps no
   PQ dependency. Back the ML-KEM-768 half with the newest RustCrypto `ml-kem` and an X25519
   implementation, and **record the exact versions and which FIPS 203 revision it tracks** —
   check its docs, do not assume, because this is precisely the kind of mismatch the KAT exists
   to catch. Write the combiner yourself exactly as the pinned draft states; do not lean on a
   crate's own X-Wing type even if it has one, because that is the thing known to be at the
   wrong draft.
   The harness compares `xwing_decapsulate(ct)` against `ss`, and checks `aead_seal` for
   byte-equality first, then `aead_open`. `VectorOutcome::ShapeOnly` means no backend was
   wired — it is a pass for shape, never a pass for crypto, so do not read a green run of the
   shipped fixtures as anything.
6. Run, from `holonomy-v7/`:
   ```
   cargo run --release -p holonomy-v7-wavefunction-kat --bin wavefunction-kat-report -- \
       crates/wavefunction-kat/fixtures --pinned-draft 11
   ```
   Note the binary name is `wavefunction-kat-report` and that the tool takes a directory (it
   walks every `.kat` file in it). Malformed fixtures make it exit non-zero on purpose. Paste
   the JSON into `LOCAL-QUALIFICATION.md`.
7. Record the decision: adopt, or do not adopt, with the reason.

**CI runs the directory twice — shape-only, then for real.** The step "Validate .wavefunction KAT
fixtures" executes the command without the feature and fails on any fixture that does not parse or
does not match the fixed sizes. The next step, "Run the real draft-11 X-Wing KAT against the
backend", re-runs it with `--features xwing-backend`, so a combiner or backend regression fails the
build. Both are gating. Do not describe the first step's output as a KAT pass; the second one is
the KAT.


### Acceptance

- Real vectors replace the placeholder fixtures (keep one placeholder for harness coverage if
  you like, clearly marked).
- `Match` on every vector, **or** a documented `Mismatch` that explains the draft divergence and
  concludes "blocked on a crate at the pinned draft".
- The existing AEAD KAT (XChaCha20-Poly1305, draft A.3) must still pass unchanged — it is the
  one thing here that is already normative.

### Do not

- Do not add `x-wing` from crates.io. It is known to target **draft-06**, not -11, and adopting
  it silently would produce a file format nobody else can interoperate with.
- Do not weaken the size checks in the fixtures to make a mismatched crate "fit".

---

## 5. Task D — independent cryptographic review (process, not code)

**Why:** the PRD mandates independent review before release. Nothing in this repo can substitute
for it, and no amount of local testing changes that. This task prepares the packet a reviewer
needs so the review can actually happen.

### Steps

1. Write `holonomy-v7/REVIEW-PACKET.md` containing, in this order:
   - **Scope:** the exact commit hash to review, and the crates in scope
     (`wavefunction-crypto`, `wavefunction-format`, `wavefunction-store`).
   - **Primitive inventory:** each primitive, its normative reference, and the crate + pinned
     version that implements it. (HKDF-SHA-256 / RFC 5869; XChaCha20-Poly1305 /
     draft-irtf-cfrg-xchacha-03 with the crate's own caveat that it is not an RFC;
     Argon2id / RFC 9106; X-Wing / the draft pinned in Task C.)
   - **Construction summary:** key hierarchy, the 84-byte AAD layout with its field offsets, the
     record framing, the commit/witness chain, epochs, the file-key wrap, and compaction. Cite
     `PROTECTED-DOCUMENT-DESIGN.md` section numbers rather than restating them.
   - **Known weaknesses and non-claims,** stated by us not by the reviewer: no KEM, no external
     monotonic anchor (so revert-to-earlier-commit is undetectable against a *newer* head),
     advisory-only locking, unmeasured power-loss durability, unaudited pre-1.0 PQ crates, and
     `sync_directory` being a no-op off Unix.
   - **What we most want attacked:** the AAD field layout and whether any field is
     unauthenticated; the commit chain's coverage rule; nonce handling per epoch; the
     passphrase-slot wrap; the recovery scan's "stop at first fault" rule; and whether the
     retained-commit design leaks anything through size growth.
   - **Explicit list of what is out of scope** so the reviewer does not spend budget on the
     prototype UI.
2. Confirm `PROTECTED-DOCUMENT-DESIGN.md` §14 states the review is outstanding, and that no doc
   claims otherwise. Fix any drift you find — that is a real bug in the docs.
3. List candidate reviewers/firms with cost and lead time, so the owner can decide. Do not
   contact anyone.

### Acceptance

- `REVIEW-PACKET.md` exists, cites file paths and line ranges, and contains no fabricated
  facts. Every primitive named has a normative reference.
- A reviewer could start from that file alone.

---

## 6. Task E — wire the store into the app

**Why:** none of the above matters to a user yet. `wavefunction-store` (`Store`, `Lock`,
`Session`) is complete enough to back real open/save/recover, and nothing calls it.

**Where:** the GPUI shell is `holonomy-v7/crates/gpui-core-check` (package
`holonomy-v7-gpui-core-check`, one 5,180-line `src/main.rs`). It already has **Import .md** /
**Export .md** (Ctrl/Command+O and S): the picker is opened in `begin_import`, the outcome is
applied by `apply_import_outcome`, errors come from `import_error_status`, and smoke runs print
marker lines like `HOLONOMY_FILE_PICKER_IMPORT result=imported bytes=…`. Add `.wavefunction`
next to the `.md` path; **do not replace it** — plain-text interchange is a documented prototype
feature with its own disclosure, and other work depends on it.

The shell's draft is a bounded 64 KiB `MarkdownDraft`, and the `.md` import enforces an extension
check in-app because GPUI's filter is macOS-only. A `.wavefunction` open must **not** inherit that
64 KiB cap: the store has its own `StoreError::TooLarge` limit. Decide explicitly which cap
applies and write the decision down, because silently truncating a document at 64 KiB would be a
data-loss bug that this repository would then have to report as a finding.

Note the shell crate does not yet depend on any `wavefunction-*` crate; adding
`holonomy-v7-wavefunction-store` to its `Cargo.toml` (and the path dep to the workspace) is
expected and `Cargo.lock` changes accordingly.

### Steps

1. Add a passphrase prompt on open/create. Use the existing bounded text input machinery in
   `crates/text-window`; do not add a new widget toolkit.
2. Map the operations 1:1 onto what exists — do not design new semantics:
   - create a document → `Store::create` (returns `Self` only, and refuses to clobber an
     existing file by returning `StoreError::Conflict { expected: None, .. }`; show that refusal
     rather than overwriting). It does **not** take the lock — take one yourself with
     `Lock::try_exclusive(path)` and keep it with the store, or the first save from a second
     window will race you;
   - open a document → `Store::open_locked`, which returns `(Self, Lock)`. Keep both: the lock is
     released when the `Lock` is dropped, so it must outlive the store in your state struct;
   - show the "recovered, N bytes discarded" case → `Store::open_recovering`'s count, surfaced
     in the status line, never silently;
   - unsaved indicator → `Store::set_draft` + `Store::is_dirty`;
   - save → `Store::save_appended` with only the appended text;
   - compact → `Store::save_compacted` (it will refuse while dirty — surface that, do not
     bypass it);
   - external change → map `StoreError::Conflict` / `NewerVersion` / `Locked` to three distinct,
     non-alarming messages. `NewerVersion` must say "update the app", never "corrupt".
   - passphrase change → `Store::save_rekeyed`, only after confirming the new passphrase twice
     and re-verifying the written file (the session does this itself; do not reimplement it).
3. **Never** show decrypted text before the file authenticates, and never report success before
   the save returns `Ok`.
4. Add a TestPlatform test for each mapped operation, in the style of the existing tests.
5. Keep `scripts/check_offline.py` passing: the shell must gain no network capability.

### Wording — the part most likely to go wrong

User-visible text is a claim. Ship only what the evidence supports:

| Say | Only when |
| --- | --- |
| "Saved" | `save_appended` returned `Ok` |
| "Recovered up to your last save; N bytes were discarded" | `open_recovering` returned N > 0 |
| "This file was written by a newer version — update the app" | `StoreError::NewerVersion` |
| "Another window has this open" | `StoreError::Locked` |
| "This document changed outside the app" | `StoreError::Conflict` |
| "Encrypted" | never, yet — no confidentiality claim is qualified |
| "Durable across power loss" | never, until Task B has a per-filesystem result |
| "Post-quantum" | never — no KEM is implemented |

Two practical traps: `Store` and `Session` deliberately do **not** implement `Debug` (so a stray
`{:?}` will not compile — do not add a derive to fix that), and `Session` is deliberately **not**
`Clone`; model them as a single owned value in the shell's state rather than reaching for `Rc`
or a clone.

### Acceptance

- Round trip through the real UI: create → type → save → reopen → text identical, and
  `git diff`-visible evidence of the tests.
- Each of these `StoreError` variants has a user-visible path and a test: `NeedsRecovery`,
  `Conflict`, `NewerVersion`, `Locked`, `UnsavedChanges`, `NoDocument`, `TooLarge`, and
  `Io`/`Format` as a generic-but-honest failure. Copy the variants from
  `crates/wavefunction-store/src/lib.rs` rather than from this sentence if they ever diverge.
- No new dependency that `check_offline.py` flags.

---

## 7. Reporting — `holonomy-v7/LOCAL-QUALIFICATION.md`

Create this file and keep it current. Template:

```markdown
# Local qualification results

Hardware: <CPU, RAM, OS + version, storage device and its write cache setting>
Date: <YYYY-MM-DD>    Commit under test: <sha>

## A. Argon2id profile (m=64MiB t=3 p=4)
| run | min ms | median ms | p95 ms | max ms | peak RSS |
| --- | --- | --- | --- | --- | --- |
| 1 | | | | | |
Verdict: <acceptable / too slow, and for which class of device>

## B. Durability, per filesystem
| filesystem | mode | iterations | unreadable | mixed | worst save latency |
| --- | --- | --- | --- | --- | --- |
Verdict: per filesystem, the strongest sentence the product may use.

## C. X-Wing KAT at draft 11
Vector source 1: <...>   source 2: <...> (cross-check)
Result: <Match / Mismatch / not run, because ...>
Decision: <adopt / do not adopt>

## D. Independent review packet
Path: holonomy-v7/REVIEW-PACKET.md — <status>

## E. App wiring
Operations wired: <list>   Tests added: <list>

## F. Accessibility and offline-guard smoke
Automated, no screen reader involved. Run from `holonomy-v7/`:

```sh
# seccomp launcher: denies AF_INET/AF_INET6 to its child, allows AF_UNIX.
python3 scripts/test_offline_socket_guard.py

# AT-SPI tree over a private D-Bus session (needs at-spi2-core, python3-pyatspi).
xvfb-run -a -s "-screen 0 1280x900x24" \
  bash scripts/native_x11_accessibility_smoke.sh \
  target/x86_64-unknown-linux-gnu/debug/holonomy-v7-gpui-core-check \
  /tmp/holonomy-native-accessibility.log normal

# Same, in `limit` mode: the value reaches the 4 KiB native query bound and an
# over-limit keystroke must not change it.
xvfb-run -a -s "-screen 0 1280x900x24" \
  bash scripts/native_x11_accessibility_smoke.sh \
  target/x86_64-unknown-linux-gnu/debug/holonomy-v7-gpui-core-check \
  /tmp/holonomy-native-accessibility-limit.log limit
```

Record the outcome as **structural AT-SPI evidence only**. It is not spoken-output or usability
evidence; `holonomy-v7/SCREEN-READER-QUALIFICATION.md` is the gate for that and stays open.

## Open findings
- <bullet per finding, with the failing test path and an issue link>
```

Then update the two documents that currently say these things are unmeasured — **only for the
rows you actually measured**:

- `holonomy-v7/PROTECTED-DOCUMENT-DESIGN.md` §14 — its table rows carry the exact wording
  ("same-device latency/RSS measurement", "per-filesystem fault-injection", "run KAT at matched
  revision"). Change a row only when you have the number that retires it, and move the reason
  into the prose below the table, which is where this document records evidence;
- `BUILD-PLAN.md` (repo root), state cells of **Block 4** (Protected document core) and
  **Block 5** (Save, recovery, and update invariance). Both currently say a variant of
  "implemented; qualification remains" and quote the open items verbatim — retire only those
  clauses you measured, and keep "qualification remains" until every clause is gone.

Leave every unmeasured row saying "unmeasured". Add the link to
`LOCAL-QUALIFICATION.md` next to each number you add.

---

## 8. Definition of done

- [ ] `cargo fmt --check` clean across every crate CI formats.
- [ ] `cargo test --locked` green; `python3 holonomy-v7/scripts/check_offline.py` passes.
- [ ] `LOCAL-QUALIFICATION.md` filled in with real numbers and a hardware line.
- [ ] Task C either passes at the pinned draft or records a reasoned "blocked".
- [ ] `REVIEW-PACKET.md` written and self-contained.
- [ ] App wiring tested through the UI path.
- [ ] Docs updated **only** where measured; nothing upgraded to a claim.
- [ ] PR opened against `main` titled `Local qualification: <what was measured>`, body linking
      `LOCAL-QUALIFICATION.md` and listing every open finding.

If you cannot complete a task, still push the branch with what you measured and mark the task
blocked in `LOCAL-QUALIFICATION.md` with the reason. Partial, honest evidence is the expected
outcome; silence is not.
