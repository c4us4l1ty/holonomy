# Protected document core: `.wavefunction` format design (Block 4)

Status: **proposal for independent review. Not implemented. No cryptographic code exists in `holonomy-v7/`.**

This document is the Block 4 exit prerequisite from `BUILD-PLAN.md`: "Design and independently review `.wavefunction` KEM/AEAD/PQC roles, Argon2id profile, record bounds, nonce/key epochs, and variable-length format **before implementation**." It proposes a construction, states the residual risks it cannot remove, and lists the questions a reviewer must answer before any code is written. It does not claim confidentiality, durability, or release readiness. It must stay consistent with `PRD.md` sections 4.2, FILE-3, FILE-4, and 4.5; where they disagree, the PRD wins and this document is wrong.

**Do not implement from this document until each `REVIEW:` item is resolved in writing.** Inventing a cryptographic construction is prohibited by the PRD; every primitive below is an attempt to *select standard, reviewed algorithms and compose them with a documented, reviewed envelope*, not to design new cryptography.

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

## 2. Cryptographic primitives (proposed; subject to review)

The PRD requires post-quantum confidentiality and mandates independent review of the exact envelope and algorithms. The proposal below chooses current, standardized or standardization-track primitives and relies on libraries rather than hand-rolled code.

| Role | Proposed primitive | Rationale | REVIEW |
| --- | --- | --- | --- |
| Content encryption (AEAD) | XChaCha20-Poly1305 (`chacha20poly1305` crate) | 192-bit nonce removes nonce-reuse risk under random generation; widely reviewed; constant-time in RustCrypto | Confirm crate, version pinning, and that a 24-byte random nonce per record satisfies the nonce budget |
| Post-quantum KEM | ML-KEM-768 (FIPS 203) via a reviewed crate | Standardized; hybrid for key establishment | Confirm crate/license/constant-time posture; confirm parameter set |
| Classical KEM (hybrid) | X25519 | Hybrid PQ+classical is defense-in-depth against both | Confirm hybrid combiner (e.g. §3) is an accepted construction, not invented |
| Key derivation | HKDF-SHA-256 for subkeys; **Argon2id** for passphrase→master key | Standard KDFs | Confirm Argon2id parameters (§4) meet the resource budget while resisting offline attack |
| Hashing / transcript | SHA-256 / SHA-512 | Ubiquitous, reviewed | Confirm witness-chain hash choice |
| Digital signature (release authenticity) | ML-DSA (FIPS 204) + Ed25519 hybrid | PQC mandate | Out of scope for the file format proper; belongs to the release gate |

**Construction-safety rule:** if a reviewer cannot cite a standard, reviewed composition for §3 padding/combiner, the design is rejected and re-scoped — it must not be implemented informally.

## 3. Envelope / key hierarchy (proposed)

```
passphrase ──Argon2id(salt, params)──► master key (MK)
random 32B file key (FK)  ── wrapped by hybrid KEM (ML-KEM-768 + X25519) to a
                            per-file recipient, and/or by MK-derived KEK
HKDF(MK, "wavefunction/v1/record-key", epoch) ──► record key per key-epoch
record_key + random 24B nonce ──XChaCha20-Poly1305──► ciphertext of one record
```

Open questions the reviewer must settle:

- `REVIEW:` Is the primary user-facing key a **passphrase-derived MK** only, or MK *plus* a hybrid-KEM recipient (e.g. device key)? The PRD mentions KEM roles but the product story is passphrase-first; reconcile before coding.
- `REVIEW:` Hybrid combiner. A common accepted form is `K = HKDF(mlkem_shared || x25519_shared, transcript)`. Confirm this specific composition is standard enough to adopt verbatim, or name the reference construction to copy.
- `REVIEW:` Key epochs. Define when a new epoch begins (compaction, explicit rekey, periodic rotation?) and how records name their epoch without revealing key material. Confirm the epoch id is safe to store in cleartext authenticated metadata.

## 4. Argon2id profile (proposed; measured before freeze)

The PRD's resource ledger requires reporting peak Argon2id memory per release and failing a gate on regression. Proposed *starting* profile to be measured on the reference runner, not asserted here:

- Argon2id v1.3, `t` (iterations) ≥ 3, `m` (memory) ≥ 64 MiB, `p` (parallelism) = 4, 16-byte random salt stored in the header.
- Parameters are stored **in the authenticated header** so old files keep opening after defaults change; a migration re-wraps the file key under new parameters only on explicit user action.
- `REVIEW:` Choose the concrete `m`,`t`,`p` from measured offline-attack cost vs. the app's peak-memory budget on the lowest supported device (Android). Do not pick numbers without that measurement. Record them as a versioned "KDF profile id" in the header.

## 5. File layout (proposed; variable-length record stream)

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
- `REVIEW:` Confirm the exact AAD byte encoding (canonical, unambiguous, e.g. length-prefixed fields or a fixed struct) so it cannot be confused across fields.
- `REVIEW:` File id provenance: derive from header hash, random, or KEM transcript? It must be stable across saves and bound into every record.

## 6. Record types (proposed minimum set)

| type | payload | notes |
| --- | --- | --- |
| `0x01` manifest/body-start | logical document descriptor, body kind (Markdown vs rich XML) | identifies whether body is Markdown |
| `0x02` text segment | one bounded Markdown text chunk | appended on edit |
| `0x03` rich payload segment | Quiet MD rich/XML chunk, if adopted | gated on licensing/security review |
| `0x10` commit | manifest + witness link | terminal per save |
| `0x11` compaction marker | new-file provenance | records that this file re-keyed a prior one |

`REVIEW:` finalize type registry and reserved ranges; ensure unknown types are rejected, not silently skipped.

## 7. Commit and witness chain (proposed)

- A save writes staged records, `sync`s them, then appends a **commit** record binding the ordered set of `seq`s and their content hashes plus `previous_commit_hash`, then `sync`s the commit.
- Recovery scans for the last fully verified commit whose chain of `previous_commit_hash` links is intact and whose records all authenticate. Partially written tails after the last commit are discarded, never surfaced as text.
- The witness chain detects reordering and mid-file truncation. It **cannot** detect a byte-perfect revert to an earlier valid committed prefix without an external trusted monotonic anchor (disclosed, per PRD).
- `REVIEW:` Whether the witness link hashes the full commit record or a canonical subset; whether any external anchor (OS-level monotonic counter, remote notary) is ever in scope (currently assumed no).

## 8. Save transaction and durability (proposed)

Aligns with FILE-3/FILE-4:

1. Append new encrypted segment records; `fsync`.
2. Append the authenticated commit record; `fsync`.
3. Only then report success.
4. On any short write / disk-full / permission / replacement failure: keep the old committed file intact and the in-memory edit state, mark **unsaved**.
5. Never stage decrypted document text to disk on this path.
6. Detect external modification before append; offer a safe conflict path.
7. Keep software-level atomicity tests distinct from power-loss/device-cache claims (PRD FILE-4).

`REVIEW:` Exact `fsync`/`fdatasync` discipline per supported filesystem and the wording for what durability is actually proven (software atomicity vs. power-loss) — this must be a measured, platform-specific claim, not a blanket promise.

## 9. Compaction and rekey (proposed)

- Compaction writes a **new** `.wavefunction` with a fresh file key/epoch, verifying every record during the copy, then atomically replaces only after the new file fully verifies. Never compact destructively in place.
- Old ciphertext may persist in backups; the UI must say so.
- Edited/deleted text remains in older encrypted records until compaction; disclose.

## 10. Size budgets (targets to measure, not claims)

- 1 KiB note → ≤64 KiB file (incl. PQC envelope + witness). `REVIEW:` with a real ML-KEM-768 ciphertext + XChaCha20 record + manifest, confirm the envelope fits well under this; record measured numbers.
- Larger files → ≤5% + 64 KiB overhead beyond payload. Save appends ≤64 KiB of commit/index metadata. These are **gates to measure** once implemented, not current facts.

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

## 13. Open review questions (blocking)

1. Hybrid KEM combiner (§3) — adopt a named standard construction verbatim; which one?
2. Argon2id concrete parameters backed by a same-device measurement (§4).
3. Primary key model: passphrase-only vs. passphrase + device recipient (§3).
4. Exact AAD canonical encoding and `file_id` provenance (§5).
5. Record-type registry and unknown-type policy (§6).
6. `fsync` discipline and the precise durability claim per platform (§8).
7. Whether any external monotonic anchor is ever in scope (§7).
8. Crate selection, licenses, pinning, and constant-time/`no_std` posture for every primitive (§2).

Until 1–8 are answered and recorded, Block 4 stays "design in review" and **no cryptographic code is written**.
