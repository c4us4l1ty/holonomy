# Protected document core: `.wavefunction` format design (Block 4)

Status: **prototype implementation in progress.** Key schedule, AEAD, format, session and path-store operations exist, and the protected store is wired into the prototype GPUI shell. The X-Wing KEM is not implemented in the product path. Append/rekey/compaction use staged verified candidates; Unix stores use advisory persistent sidecar locks. This remains a prototype with unresolved code-review findings, no independent human cryptographic review, no production KEM, and unmeasured power-loss durability and floor-device performance. CI and selected Linux smoke tests do not establish a security or release claim.

This document is the Block 4 exit prerequisite from `BUILD-PLAN.md`: "Design and independently review `.wavefunction` KEM/AEAD/PQC roles, Argon2id profile, record bounds, nonce/key epochs, and variable-length format **before implementation**." The cryptography is now *selected, not invented*: every primitive cites a normative source (RFC 9106, FIPS 203, draft-irtf-cfrg-xchacha, draft-connolly-cfrg-xwing-kem, RFC 5869). The remaining blockers are a handful of "confirm only" approvals and four measurements on real hardware — see §13. It does not claim confidentiality, durability, or release readiness. It must stay consistent with `PRD.md` sections 4.2, FILE-3, FILE-4, and 4.5; where they disagree, the PRD wins and this document is wrong.

**Implementation may now begin against the recorded decisions in §13.** The "confirm only" design questions are approved there. This is *not* an independent security review: the PRD's independent-review mandate is still unmet, and no confidentiality/durability/release claim is valid until that review and the §14 measurements land. Inventing cryptographic structure remains prohibited; every primitive is selected from a normative source, not designed here.

## 1. Goals and non-goals

Goals (from FILE-3):

- Variable-length, self-describing, versioned encrypted record stream — never a fixed-size container.
- Bounded records (target 16 KiB plaintext, hard max 64 KiB) so long documents need no whole-document decryption.
- Append-only committed segments with authenticated manifests/commit records and a witness/history chain.
- Detect corruption, reordering, truncation, incomplete commits, and malformed lengths **before** any text is exposed.
- A 1 KiB note fits in ≤64 KiB; larger compacted files add ≤5% + 64 KiB overhead.

Non-goals and explicit non-claims (from 4.5):

- Not rollback-proof: a byte-perfect revert to an older valid prefix cannot be detected without an external trusted monotonic anchor. Disclose this.
- Not a metadata-hiding format: file size and save-growth reveal approximate length and edit cadence.
- Not secure against a compromised OS/kernel/display stack or an unlocked, observed process.
- Compaction cannot erase ciphertext in external backups.

**Compaction (§9) is implemented** as `compact_document`: it re-reads and re-verifies every record, then writes a fresh file with a **new salt, new `file_id`, and new file key**, emitting a `COMPACTION` record that carries `previous_file_id` and `previous_commit_hash`, followed by the text and a closing `COMMIT`. Old ciphertext is never verified in place and never overwritten in place — the caller replaces the file only after the new bytes verify. Tests cover: text preserved, keys rotated, the compaction record chained to the old head, and a tampered source refusing to compact.

## 2. Cryptographic primitives (selected, referenced)

The PRD requires post-quantum confidentiality and mandates independent review of the exact envelope and algorithms. Each primitive below is a **named, externally specified construction** chosen verbatim, not invented. A reviewer should confirm the crate choices, not the constructions.

| Role | Selected primitive | Normative reference | Rationale |
| --- | --- | --- | --- |
| Content encryption (AEAD) | XChaCha20-Poly1305 | IRTF `draft-irtf-cfrg-xchacha-03`; builds on RFC 8439 ChaCha20-Poly1305 | 192-bit nonce makes random-nonce generation safe: ≈2^80 messages under one key at 2^-32 collision probability, so no per-record nonce counter is needed. Tag is the full 16 bytes; truncation is forbidden by the draft. |
| Hybrid PQ/traditional KEM | **X-Wing** (X25519 + ML-KEM-768, SHA3-256 combiner) | `draft-connolly-cfrg-xwing-kem`; ML-KEM-768 is FIPS 203 | X-Wing is a *fixed* construction, not a generic combiner: `ss = SHA3-256(ss_M ‖ ss_X ‖ ct_X ‖ pk_X ‖ label)`, label `0x5c2e2f2f5e5c`. It binds the X25519 ciphertext and public key (strongly binding, MAL-BIND-K-CT/PK), and is IND-CCA secure if *either* ML-KEM-768 or X25519 holds. |
| Passphrase → master key | **Argon2id** | RFC 9106 | RFC 9106 §4 recommends Argon2id as the default type. Parameters resolved in §4. |
| Subkey / KEM-secret derivation | HKDF-SHA-256 | RFC 5869 | Standard extract-then-expand for domain-separated subkeys. |
| Witness-chain hash | SHA-256 | FIPS 180-4 | Ubiquitous, reviewed. |
| Release authenticity (not the file format) | ML-DSA (FIPS 204) + Ed25519 hybrid | FIPS 204; RFC 8032 | Out of scope for the file format; belongs to the release gate. |

**Why not the TLS `X25519MLKEM768` variant.** TLS group 0x11EC uses plain concatenation `ss_MLKEM ‖ ss_X25519` and is only binding because the TLS 1.3 transcript hash surrounds it. A standalone file format has no such transcript, so X-Wing's self-contained SHA3-256 combiner is the correct choice here, not the TLS variant.

**Construction-safety rule (satisfied).** No construction is composed ad hoc: X-Wing is adopted verbatim from the draft, AEAD and Argon2id from their specs. If a future reviewer replaces any row, the replacement must likewise cite a normative reference.

### 2.1 Library and supply-chain findings (blocking for implementation)

Verified against current crates as of this writing; these are the real risks, not the constructions:

- **All PQ crates are pre-1.0 and unaudited.** RustCrypto `ml-kem` (FIPS 203) and `x-wing` state in their own docs that they "ha[ve] never been independently audited". Treat unaudited PQ code as a known, disclosed risk, not a solved one.
- **Draft-version mismatch.** RustCrypto `x-wing` currently "matches the draft RFC version 06"; the current draft is **-11** (Sept 2026). The combiner label and ML-KEM finalization shifted across early revisions, so **test vectors only compare at a matched draft version.** Pin the crate, pin the draft revision, and verify against that revision's KAT vectors — see §13 Q8.
- **Licensing** is Apache-2.0 OR MIT across the RustCrypto stack, compatible with the project's retained MIT notices.
- **Alternative to consider:** a validated, independently-audited implementation family (e.g. a formally-specified C/asm library with its own audit) may be preferred over unaudited pure-Rust PQ for the envelope. `REVIEW:` decide audited-vs-pure-Rust, and if audited, resolve cross-compilation to Android.

## 3. Envelope / key hierarchy (resolved)

```
passphrase ──Argon2id(salt, params, §4)──► master key MK (32 B)
random 32B file key FK
   FK ──XChaCha20-Poly1305 keyed directly by MK──► "passphrase slot" in the header
   FK ──X-Wing encapsulate to a recipient public key──► optional "recipient slots"
record_key(epoch) = HKDF-SHA-256(ikm = FK, info = "wavefunction/v1/record-key" ‖ epoch)
record_key + random 24B nonce ──XChaCha20-Poly1305──► ciphertext of one record
```

**Implementation note — current passphrase slot and change semantics.** The prototype wraps `FK` directly under `MK` with XChaCha20-Poly1305 and fixed wrap AAD; there is no HKDF step on this path. Because the header hash is authenticated in every record's AAD, a passphrase change currently re-seals every record under the unchanged `FK` with a new salt/master key. This is not revocation: anyone holding an old file copy and old passphrase can recover that same `FK` and decrypt the new copy. Compaction is the operation that creates a fresh `FK`. The original cheaper re-wrap-only proposal is not what the implementation does and requires a separately designed format change if desired. X-Wing recipient slots remain reserved only; no KEM recipient slot is implemented.

**Decision — combiner is X-Wing, adopted verbatim.** §2's X-Wing construction replaces the earlier "invent a hybrid combiner" placeholder. There is no free-form combiner decision left; the only open item is the crate/draft pin (§2.1).

**Decision — key epochs.** A new epoch begins *only* on explicit rekey or on compaction, never periodically (periodic rotation would create unbounded re-encryption work on large append-only files and is not required by the PRD). The record's `epoch` is a `u32` stored in cleartext **authenticated** metadata (it is bound into the AEAD AAD, §5). It reveals only which key generation encrypted a record — it does not reveal key material and has negligible confidentiality impact. Records from an older epoch stay decryptable via `record_key(old_epoch)` until compaction rewrites the file under a new `FK`/epoch.

## 4. Argon2id profile (resolved from RFC 9106; one measurement remains)

RFC 9106 §4 defines two uniformly-safe options. Select the **second recommended option** as the v1 default:

- **Argon2id v1.3, `t = 3` iterations, `p = 4` lanes, `m = 2^16 KiB = 64 MiB`, 16-byte (128-bit) random salt, 32-byte (256-bit) tag.** This is RFC 9106's "SECOND RECOMMENDED option … for memory-constrained environments". The first recommended option (`t = 1`, `p = 4`, `m = 2^21 KiB = 2 GiB`) is rejected for v1 because a 2 GiB transient allocation is not acceptable on the lowest supported Android device or in a confined Linux process; Argon2id memory is the product's stated peak-memory budget line.
- The header carries `kdf_profile` and explicit `m,t,p,salt`. Current code accepts only the exact `m=65536 KiB, t=3, p=4` values for profile 1; unsupported values are rejected before deriving. A future profile must use a distinct identifier and explicitly supported parameters.
- Salt is 128-bit per RFC 9106 (sufficient for all applications).
- **Open implementation gap:** the current Argon2id call does not explicitly enable/document Argon2's memory-wiping option. Confirm the library's actual behavior and configure/qualify memory clearing before claiming that RFC 9106 §4 step 9 is met.

`REVIEW:` (measurement, not design) Confirm 64 MiB × t=3 completes within the accepted unlock latency budget on the lowest supported Android device and the confined Linux target, and record the measured wall time and peak RSS in the release ledger. If 64 MiB is too much on the floor device, the RFC's selection method (fix p=4, take the largest affordable m, then raise t) governs the fallback — do not invent a third parameter set.

## 5. File layout (variable-length record stream)

Self-describing, versioned, independent of app release numbers. All integers little-endian. Lengths validated and bounded **before** allocation.

```
┌──────────────────────────────────────────────────────────────┐
│ Header (cleartext, authenticated by the manifest later)      │
│  magic "WAVEFN" (6) │ format_version (u16) │ kdf_profile (u16)│
│  salt (16) │ header_len (u32) │ flags (u32) │                   │
│  recipient/envelope block (variable, KEM ciphertext + wrap)  │
├──────────────────────────────────────────────────────────────┤
│ Record 0..n (each):                                          │
│  seq (u64) │ epoch (u32) │ type (u8) │ plain_len (u32) │      │
│  nonce (24) │ ciphertext (plain_len + 16 tag) │               │
│  └─ authenticated metadata = {file_id, format_version, seq,  │
│     type, epoch, plain_len, header_hash} as AEAD AAD          │
├──────────────────────────────────────────────────────────────┤
│ Manifest / commit record (encrypted + authenticated):         │
│  list of (seq, type, plaintext_len, content-hash) above,     │
│  previous_commit_hash │ witness/history chain link            │
├──────────────────────────────────────────────────────────────┤
│ Witness chain: hash-linked commit records (see §7)            │
└──────────────────────────────────────────────────────────────┘
```

Rules:

- Each record's AAD binds `file_id`, `format_version`, `seq`, `type`, `epoch`, `plain_len`, and `header_hash`. A record removed, reordered, retyped, or truncated fails authentication.
- Record `plain_len` ≤ 64 KiB hard, target 16 KiB. Reject oversize before allocating.
- A save appends only changed segments plus a new commit record; it does not overwrite committed records in place.
- **AAD is a fixed-layout, fixed-length struct — not a serialization.** All fields are fixed-width and concatenated little-endian in a fixed order with no varints and no separators, so there is nothing to parse and no length ambiguity: `file_id` 32 B, `format_version` u16 (2), `seq` u64 (8), `type` u8 (1), `epoch` u32 (4), `plain_len` u32 (4), `header_hash` 32 B, `aad_reserved` u8 (1, MUST be 0). The listed authenticated fields sum to **83** bytes; the explicit reserved byte brings the struct to a round **84** bytes and leaves room for a future flag without a layout break. (An earlier revision of this document said "84-byte concatenation" of the fields without the reserved byte; that was an arithmetic error — 32+2+8+1+4+4+32 = 83 — now corrected.) Offsets are defined once as `const`s in `crates/wavefunction-size` and the byte layout is asserted by a test. `REVIEW:` (confirm only) approve the 84-byte layout with the reserved byte and field order.
- **`file_id` is a random 32-byte value generated once when the file is created** and stored in the header. It is *not* derived from content or the KEM transcript, so it stays stable across every append and re-key of the same file and never changes when content changes. It is bound into every record's AAD, so records transplanted between two files (even with the same passphrase and epoch) fail authentication. Compaction mints a **new** `file_id` for the new file (it is a new file); the compaction marker records the predecessor's `file_id`+`header_hash` for provenance. `REVIEW:` (confirm only) approve random-`file_id`-per-file rather than a deterministic derivation.

## 6. Record types (minimum set; unknown types rejected)

| type | payload | notes |
| --- | --- | --- |
| `0x01` manifest/body-start | logical document descriptor, body kind (Markdown vs rich XML) | identifies whether body is Markdown |
| `0x02` text segment | one bounded Markdown text chunk | appended on edit |
| `0x03` rich payload segment | Quiet MD rich/XML chunk, if adopted | gated on licensing/security review |
| `0x10` commit | manifest + witness link | terminal per save |
| `0x11` compaction marker | new-file provenance | records that this file re-keyed a prior one |

**Decision — unknown types are a hard error.** A reader rejects any record whose `type` is not in its compiled-in registry for the file's `format_version`; it never skips or passes through an unknown type, because silently ignoring a record could drop committed content or bypass a future integrity control. New types require a `format_version` bump and a migration fixture. `REVIEW:` (confirm only) approve reject-unknown-types and the reserved layout: `0x01–0x0F` structural, `0x10–0x1F` commit/witness, `0x20–0x7F` content, `0x80–0xFF` reserved/rejected.

## 7. Commit and witness chain

- A save writes staged records, then a **commit** record binding the ordered covered `(seq, type)` pairs plus `previous_commit_hash`. The payload does not contain plaintext content hashes; per-record AEAD authenticates each record's contents, and the commit hash is a SHA-256 link over the complete commit record.
- Recovery scans for the last fully verified commit whose chain of `previous_commit_hash` links is intact and whose records all authenticate. Partially written tails after the last commit are discarded, never surfaced as text.
- The witness chain detects reordering and mid-file truncation. It **cannot** detect a byte-perfect revert to an earlier valid committed prefix without an external trusted monotonic anchor (disclosed, per PRD).
- **Witness link = SHA-256 over the full commit record's canonical bytes** (its AAD-bound ciphertext plus its cleartext `seq`), not a subset. Hashing the whole record is simplest to reason about and leaves nothing unauthenticated. Implemented as `commit_hash`; each commit record stays in the file so the next commit can link to it.
- **No external monotonic anchor is in scope** for v1: no OS counter, no remote notary, no network service (consistent with the offline mandate). Therefore a byte-perfect rollback to an older valid committed prefix is **undetectable from the file alone** and is disclosed as a residual risk (PRD FILE-3). If a future product needs rollback detection, it is a separate, explicitly networked feature and must not be smuggled into the file format.

## 8. Save transaction and durability

Aligns with FILE-3/FILE-4:

1. Append new encrypted segment records; `fsync`.
2. Append the authenticated commit record; `fsync`.
3. Only then report success.
4. On any short write / disk-full / permission / replacement failure: keep the old committed file intact and the in-memory edit state, mark **unsaved**.
5. Never stage decrypted document text to disk on this path.
6. Detect external modification before append; offer a safe conflict path.
7. Keep software-level atomicity tests distinct from power-loss/device-cache claims (PRD FILE-4).

**Implemented in `wavefunction_format::persist`.** `publish_atomically(path, bytes, expected)` creates a uniquely named sibling temp file, writes every byte, `fsync`s it, renames over the target, then `fsync`s the parent directory. A failure before rename leaves the old path in place; a directory-sync failure can occur after rename and therefore may return an error with the new file already visible. Store callers prepare and verify candidate state before publication, then reconcile in-memory state if the exact candidate bytes are visible after an error. `expected: FileState` is only a pre-rename `(length, mtime)` heuristic; it does not provide compare-and-swap against uncooperative writers that race between check and rename. Callers hand it ciphertext, not plaintext.

**Measured on CI, on one filesystem.** Tests exercise the real transaction: create, atomic replace, conflict refusal, temp-file cleanup, and a save→read→recovery round trip against the runner's temp directory. That qualifies the *mechanism*, not a per-filesystem durability claim — CI runs one filesystem per platform, so the item 7 obligation below still stands.

**Decision — what is and is not claimed.** The implementation publishes with `fsync` on the temp file and then `fsync` on the parent directory before reporting success (POSIX `fsync`, or the platform equivalent). This establishes **software-level atomicity**: after a process crash or a clean interruption, recovery yields either the previous or the new commit, never a half-written one. It does **not** by itself establish **power-loss / device-cache durability**, because some filesystems may not persist `fsync`-completed data across a sudden power loss. `REVIEW:` (measurement) qualify the exact durability claim per supported filesystem and storage (ext4/btrfs/xfs, Android SAF): run power-loss/interruption fault injection, and word the user-facing promise to match what the tests actually prove. Until measured, the product says "the previous commit is preserved on interruption," not "durable across power loss."

## 9. Compaction and rekey

- Compaction writes a **new** `.wavefunction` with a fresh file key/epoch, verifying every record during the copy, then atomically replaces only after the new file fully verifies. Never compact destructively in place.
- Old ciphertext may persist in backups; the UI must say so.
- Edited/deleted text remains in older encrypted records until compaction; disclose.

## 10. Size budgets (CI-measured from the format accounting)

A non-cryptographic crate `crates/wavefunction-size` encodes the byte accounting below and asserts every budget in CI (the §13 "envelope size" measurement). It uses the *normative* primitive sizes (X-Wing ciphertext 1120 B, nonce 24 B, tag 16 B, hashes 32 B) and the §5 framing; it exercises **no** cryptography. A real implementation must reproduce these sizes exactly — divergence is the signal that this accounting (or the implementation) is wrong.

Measured accounting (per-file numbers emitted as the `wavefunction-size` CI artifact):

- Fixed header = 78 B; passphrase slot = 72 B; each X-Wing recipient slot = 1192 B.
- Record frame = 41 B (seq 8 + epoch 4 + type 1 + plain_len 4 + nonce 24); per-record ciphertext adds `plain + 16` tag; AAD is recomputed, not stored.
- **1 KiB note → ≤64 KiB** holds comfortably, including up to 4 X-Wing recipient slots. This resolves the earlier "confirm with a real envelope" review item *at the framing level*; the remaining work is a real-crypto cross-check once code exists.
- **Larger files → ≤5% + 64 KiB overhead** holds for 64 KiB / 1 MiB / 10 MiB payloads, with and without a recipient slot.
- **A normal save appends ≤64 KiB** of commit/index metadata (a small segment record plus the manifest-bearing commit), never the whole document.

These are budgeting facts about the *format*, not encryption guarantees. The proof that ciphertext is exactly `plain+16` and the envelope exactly these sizes comes only when the real primitives are wired in; this crate keeps the budget a gate in the meantime.

## 11. Threat model summary (explicit)

Detected: bit-flips, trunk, reorder, retype, record swap between files, forged/truncated commits, malformed lengths, unknown versions.
**Not** detected: byte-perfect rollback to an older valid prefix (no external anchor); metadata inference from size/growth; compromise of the running OS/display/keylogger; copies in backups; a user who exports plaintext `.md`.

## 12. Test plan (before code merges)

- Known-answer/differential tests against the chosen crates for AEAD, KEM, HKDF, Argon2id.
- Adversarial file fixtures: flip a byte, drop a record, swap two records, truncate mid-record, truncate at a commit boundary, corrupt a length, bump `format_version`, replay an old record sequence.
- Round-trip: Unicode, CRLF/LF, empty, very long lines, nested Markdown, malformed-but-recoverable input (PRD FILE-6), comparing decrypted bytes to source.
- Interop: encrypt with version N, reopen with a later app that must not rewrite the file (hash unchanged on open/close).
- Resource: peak plaintext owned, peak Argon2id memory, encrypted bytes per save, save-growth, all reported in the release ledger.
- Fuzz the parser/envelope with bounded inputs; no panic on malformed input.

## 13. Recorded confirmations

The "`REVIEW:` (confirm only)" items below have been **approved** and are now binding decisions. Approval here means "the stated decision is correct and may be implemented"; it is *not* an independent security audit of the cryptographic implementation, which remains required separately (§2.1, §13).

| Item | Decision approved | Rationale | Recorded |
| --- | --- | --- | --- |
| AAD layout (§5) | 84-byte fixed layout with `aad_reserved` byte; field order `file_id, format_version, seq, type, epoch, plain_len, header_hash, aad_reserved` | Fixed-width, no serialization ambiguity; reserved byte leaves room without a break | `wavefunction-size` asserts offsets/length in tests |
| `file_id` provenance (§5) | Random 32-byte value minted once per file; new on compaction | Stable across appends; binds records to one file; no determinism preimage | `wavefunction-size` `FILE_ID_LEN` |
| Unknown record types (§6) | Hard error; reserved ranges `0x01–0x0F` structural, `0x10–0x1F` commit/witness, `0x20–0x7F` content, `0x80–0xFF` reserved | Silent skip could drop committed content or bypass integrity | `wavefunction-size` registry test |
| Zero recipient slots in v1 (§3) | v1 ships passphrase-only; header carries zero X-Wing slots | Passphrase-first product; format carries slots for later without a break | §3 |
| Witness link (§7) | SHA-256 over the full commit record's canonical bytes | Nothing left unauthenticated; simplest to reason about | §7 |
| No external monotonic anchor (§7) | Out of scope for v1; rollback-to-prefix disclosed as residual risk | Offline mandate forbids network notary; OS counters not portable | §7, PRD FILE-3 |

**Caveat recorded explicitly:** these approvals are *internal consistency confirmations*, not an independent cryptographic review. The PRD mandates independent review before release, and that has **not** happened. Implementation may now proceed against these decisions, but no confidentiality/durability/release claim may be made until (a) the §13 measurements land and (b) an independent reviewer signs off.

## 14. Review status

The eight questions in the first version of this document have been resolved or split into a *design decision* (now made, cited) plus a *measurement* (still required before claiming a number). Status:

| # | Question | Resolution | Remaining work |
| --- | --- | --- | --- |
| 1 | Hybrid KEM combiner | **X-Wing**, adopted verbatim (§2) | verdict on audited-vs-pure-Rust impl (§2.1) |
| 2 | Argon2id parameters | RFC 9106 second-recommended: t=3, p=4, m=64 MiB, 128-bit salt (§4) | owner-laptop latency/RSS measured 2026-12-12 (`LOCAL-QUALIFICATION.md` §A); measurement on the lowest supported device still owed |
| 3 | Primary key model | passphrase-first; KEM recipient slots optional, zero in v1 (§3) | confirm zero-recipient v1 is acceptable |
| 4 | AAD encoding & `file_id` | 84-byte fixed-layout AAD; random 32-byte per-file `file_id` (§5) | layout is now asserted in code (`crates/wavefunction-format` `aad_layout_is_84_bytes_and_offset_correct`); cross-impl KAT still open |
| 5 | Record-type registry | reject-unknown-types; reserved ranges (§6) | confirm ranges |
| 6 | Durability claim | software atomicity now; power-loss TBD (§8) | SIGKILL fault-injection run on tmpfs/btrfs 2026-12-12 (`LOCAL-QUALIFICATION.md` §B, 0 unreadable/mixed in 100 iterations each); power-cut mode and ext4/xfs still blocked |
| 7 | External monotonic anchor | none in v1; rollback-to-prefix disclosed (§7) | confirm out of scope |
| 8 | Crate selection & pinning | RustCrypto, Apache-2.0/MIT, but **pre-1.0 + unaudited**; `x-wing` on draft-06 vs pinned -11 (§2.1) | KAT at matched draft-11 now run and matching (2026-12-12, `LOCAL-QUALIFICATION.md` §C); production backend pinning still open pending independent review |

**Argon2id latency/RSS measured on the owner's laptop (2026-12-12).** Six 15-iteration runs of `crates/wavefunction-crypto/examples/argon2_profile.rs` on an i5-13420H laptop under load (load average 5.6–10.3, `powersave` governor) gave medians of 210–323 ms (p95 ≤ 397 ms) and a direct-binary peak RSS of 67,448–67,540 KiB (≈65.9 MiB, ≈64.5 MiB above a `/bin/true` baseline) — see `LOCAL-QUALIFICATION.md` §A for every run, including the discarded build-contaminated one. The ~10% run-to-run median stability criterion was not met under that load, so the figures are an upper bound for a busy laptop, not a quiet-machine cost. This retires the laptop half of question 2 only: the §4 measurement on the lowest supported Android device and the confined Linux target is still owed, and no parameter was changed.

**Envelope-size measurement is now CI-gated.** `crates/wavefunction-size` computes and asserts the §10 size budgets on every run (non-cryptographic framing accounting; see §10). This closes the "does a 1 KiB note fit in ≤64 KiB / is overhead ≤5%+64 KiB" question at the accounting level. The remaining real-crypto cross-check waits on implementation.

**The draft-11 X-Wing KAT now runs and matches.** `crates/wavefunction-kat` defines the fixture format, validates every shipped vector's byte shape against the fixed sizes and the pinned X-Wing draft revision, and provides an `Implementation` trait a real backend plugs into. Three real Appendix C vectors (`xwing-draft-11-{1,2,3}.kat`, each self-contained with `sk` and `eseed`) are checked by a feature-gated (`xwing-backend`) qualification backend that implements the draft §5 combiner directly rather than using a crate's X-Wing type; it reproduces pk derivation from `sk`, decapsulation, and `EncapsulateDerand` exactly (`LOCAL-QUALIFICATION.md` §C). CI runs that KAT as a gating step, so a combiner regression fails the build. What this does **not** establish: the backend is qualification code, not an adopted production KEM — the RustCrypto PQ stack is pre-1.0 and unaudited, and crate `x-wing` still targets draft-06 — and the shipped shape-only fixtures still report `shape_ok`, never a crypto pass. Item 8's remaining work is the production backend decision, not the KAT.

**File writer/reader and append path exist.** `crates/wavefunction-format` implements §5's header layout and record framing plus `write_document`/`read_document`. The writer emits `MANIFEST(seq 0)`, then one `TEXT_SEGMENT` per ≤64 KiB chunk (`MAX_TEXT_SEGMENT`), then a closing `COMMIT` naming every covered `(seq, type)`. Chunking is at `char` boundaries, so a multi-byte character is never split across records. The reader enforces structure before exposing text: contiguous sequence numbers, manifest only at seq 0, nothing after the commit, and a commit payload equal to the covered list — so a dropped, reordered, duplicated, trailing, or replay-appended record fails with `BadSequence`.

At the framing level this covers the §12 items for byte-flip, wrong-AAD, truncated header/record, truncation at a commit boundary (no commit ⇒ `BadLength`), unknown record type hard-error, oversize plaintext rejection, empty documents, and Unicode/CRLF round-trip spanning several records.

**Append-only saves and a chained witness history are implemented.** `append_document` authenticates the whole existing file first (a corrupt or truncated file is never extended), then appends only new `TEXT_SEGMENT` records under continuing sequence numbers plus a new `COMMIT`. Earlier records — including **earlier commit records** — are never rewritten, so the old file is an exact byte prefix of the new one and a save costs O(new text) in ciphertext.

Committing therefore keeps history in the file: a file after two saves holds `MANIFEST, TEXT, COMMIT, TEXT, COMMIT`. The latest commit's plaintext is the cumulative content list plus `previous_commit_hash`, so each commit chains to its predecessor and the reader verifies the whole chain. `Document::commit_hash` exposes the chain head for the app to persist.

**This closes the revert-to-previous-commit gap, but only against a stored head.** Because history is retained, rolling back to an earlier save produces a file that is a *prefix* of the newer one and still verifies on its own — the format alone cannot tell it is stale. What detects it is comparing the file's `commit_hash` against a previously persisted head; a test asserts the two heads differ while both files parse. The residual "byte-perfect revert to an earlier valid prefix is undetectable without an external anchor" risk in §7 and the PRD therefore still stands, unchanged.

Note the trade-off this creates: the file grows with the number of saves, not just with the text, because no commit is ever dropped. Compaction (§9) is what reclaims it.

**Recovery is implemented as a scan, not a repair.** `recover_document` returns the last state whose commit chain verified plus the number of bytes discarded after it (§7, FILE-6). A partial write — records past the last commit, or half a record — is discarded rather than surfaced as text, and the strict `read_document` still refuses such a file with the precise error. Recovery is deliberately conservative: it stops at the first record that fails to parse, authenticate, or fit the sequence, and never skips ahead to find later valid data. If nothing verified, it returns the underlying fault instead of inventing a document. It also writes nothing — rewriting the file without the tail is the caller's decision, so a truncated file stays truncated until an app or a human acts.

**Software-level interruption has now been fault-injected on two filesystems (2026-12-12).** `crates/wavefunction-store/tests/durability.rs` loops `save_appended` in a child process, `SIGKILL`s it at randomised 0–50 ms points, and reopens: 100 iterations on tmpfs and 100 on btrfs, 0 unreadable and 0 mixed in both, worst release save latencies 0.362 ms (tmpfs) and 4.887 ms (btrfs) — full evidence in `LOCAL-QUALIFICATION.md` §B. This is process-kill evidence with the OS page cache intact: it supports "interrupting a save leaves the previous or the new complete document" on those two filesystems, and nothing about power loss. The power-cut mode (VM/reboot, device write caches), ext4 and xfs (loopback mounts are privilege-blocked on the measuring machine), and Windows are all still unmeasured.

**The §8 save transaction exists, but power-loss durability is still unmeasured.** `persist::publish_atomically` does temp-write → `fsync` → `rename` → directory `fsync`, refuses a save when the file changed since the caller read it, and is covered by filesystem tests on the CI runner. That is *software-level atomicity on the filesystems CI exercised*; the per-filesystem/per-device power-loss qualification (ext4/btrfs/xfs/SAF, device write caches) required by §8 item 7 has **not** been run, so the product may say "the previous commit is preserved on interruption", not "durable across power loss".

**Record-key epochs are implemented.** `rekey_document` appends a `REKEY` marker sealed under the outgoing epoch whose authenticated plaintext is the new epoch number, then a closing `COMMIT` sealed under the new epoch. The reader derives the record key from each record's AAD-bound `epoch`, rejects a marker that does not advance exactly one step, and rejects any record whose epoch is not the one in force — so a record sealed under an old key cannot be replayed into a later epoch. Old records keep their old epoch and stay readable until compaction rewrites the file (design §3's decision: new epochs on explicit rekey or compaction only, never periodically).

**A session layer and a path-level store exist.** `format::Session::unlock` pays Argon2id once and then holds the file key, so `Session::append` and `Session::rekey` cost only the new text plus HKDF — this is the app-layer fix the earlier revision of this document said was missing. `Session` is deliberately not `Clone` and its `Debug` prints lengths and `file_id`, never the key; each write re-verifies its own output before returning, and `Session::reload` checks an on-disk file against the held key without re-deriving it.

On top of that, the `wavefunction-store` crate joins format and `persist` at a path: `Store::create` (refusing to clobber), `Store::open` (refusing a file with an uncommitted tail, reporting it as `NeedsRecovery` instead), `Store::open_recovering` (accepting that loss and reporting the byte count), `save_appended`, `save_rekeyed`, and `verify_unchanged`. Saves go through `persist::publish_atomically`, so the ordering "append → publish atomically" now has one implementation rather than a documented convention.

**Compaction is now passphrase-free too.** `Session::compact` mints a new `file_id` and file key and re-encrypts the current text, dropping history and stale epochs, using the master key the session already holds. It **retains the salt** deliberately: the file-key wrap is `Argon2id(passphrase, salt)`, so rotating the salt without the passphrase would produce a file nobody could open. `compact_document` still exists for the caller who has a passphrase and wants a new salt.

**Concurrent edits are guarded for cooperating Unix processes.** `wavefunction_store::Lock` uses `flock(LOCK_EX | LOCK_NB)` on a persistent sibling sidecar, not the document inode; this identity survives atomic replacement. New sidecars request mode `0600` and use `O_NOFOLLOW`; a regression test refuses a symlinked sidecar. The sidecar is intentionally not unlinked on drop (unlinking can split lock domains). The lock is advisory; hostile parent-directory behavior still needs platform review, and a writer ignoring it can race the heuristic pre-rename conflict check. Network filesystems may ignore `flock`; non-Unix takes no lock.

**Upgrade invariance is enforced, not just intended.** A file whose `format_version` is *newer* than this build returns `FormatError::UnsupportedVersion { newer: true }`, surfaced in the store as `StoreError::NewerVersion`. Because opening never writes, an older build cannot damage a newer file: a test bumps the version, confirms the refusal, confirms recovery refuses too, and confirms the bytes are unchanged.

**Not yet covered:** delete/truncate-tail *repair* on disk (the store reports recoverable bytes and only rewrites when the caller saves); no file locking against *non-cooperating* writers, and no locking at all off Unix; and no size or latency measurement of any path on device.

## 15. References

- **RFC 9106** — Argon2 Memory-Hard Function (Argon2id, parameter recommendations). <https://www.rfc-editor.org/rfc/rfc9106>
- **FIPS 203** — ML-KEM (Module-Lattice-Based Key-Encapsulation Mechanism Standard).
- **draft-connolly-cfrg-xwing-kem** (current revision -11) — X-Wing hybrid KEM, combiner and KAT vectors. <https://datatracker.ietf.org/doc/draft-connolly-cfrg-xwing-kem/>
- **draft-irtf-cfrg-xchacha-03** — XChaCha20-Poly1305 AEAD (192-bit nonce; expired but widely implemented). <https://datatracker.ietf.org/doc/html/draft-irtf-cfrg-xchacha-03>
- **RFC 8439** — ChaCha20-Poly1305 AEAD (base construction under XChaCha).
- **RFC 5869** — HKDF (subkey derivation).
- **RFC 8032** — EdDSA / Ed25519 (release signing, out of file-format scope).
- **FIPS 204** — ML-DSA (release signing, out of file-format scope).
- RustCrypto crates: `argon2`, `chacha20poly1305`, `hkdf`, `sha2`/`sha3`, `ml-kem`, `x-wing` (Apache-2.0 OR MIT; PQ crates pre-1.0 and unaudited — see §2.1).
