# Independent cryptographic review packet

Prepared under `LOCAL-QUALIFICATION-RUNBOOK.md` Task D (§5), then refreshed
against the source snapshot in §1 after an AI adversarial pre-review. This packet
is a starting point for an independent human reviewer. **No independent human
cryptographic review has been performed.** An AI pre-review report supplied by
the owner is not an audit and does not satisfy that gate; its reproduced claims
and remediation status are summarized in §7. Design §14 must continue to state
the human review is outstanding.

## 1. Scope

| Item | Value |
| --- | --- |
| Repository | `c4us4l1ty/holonomy` |
| Commit under review | `bb75f2fe050b4451305ba018d751c60e67f5faea` (source snapshot for this packet refresh; review this immutable checkout, not a branch tip). |
| Crates in scope | `holonomy-v7/crates/wavefunction-crypto` (`lib.rs`, 475 lines), `holonomy-v7/crates/wavefunction-format` (`lib.rs`, 3415 lines, `persist.rs`, 473 lines), `holonomy-v7/crates/wavefunction-store` (`lib.rs`, 1388 lines) |
| Source SHA-256 | `wavefunction-crypto/src/lib.rs`: `615e378fa7b0fa5199ddde642d051e327ae9ce9a20b2c99f3fc367fa6d32ed6e`; `wavefunction-format/src/lib.rs`: `2485309eb8faad53e533361dff396a187b81daa4a39f33a92967aa565c4db60e`; `wavefunction-format/src/persist.rs`: `53565d5f9e7200677f452e66611dc7669d71b6e473fc9055e23e5e8170abd5e8`; `wavefunction-store/src/lib.rs`: `5c84a91cfb537f1a2c6baf212e9da060191eca1eab4b5309bd475bf6bc19b9a4`; KAT `backend_xwing.rs`: `a70f0f6685571395b8e7ebf28aa20b8ac2d6085a9ea11af82a374951f35c3765` |
| Workspace root | `holonomy-v7/` (Cargo package prefix `holonomy-v7-wavefunction-*`) |
| Design document | `holonomy-v7/PROTECTED-DOCUMENT-DESIGN.md` (cited as "design §N" below) |
| Qualification evidence so far | `holonomy-v7/LOCAL-QUALIFICATION.md` (Tasks A–C measured 2026-12-12; read it before forming conclusions about what is and is not yet measured) |

## 2. Primitive inventory

Every primitive, its normative reference, and the pinned implementing crate
(version from `holonomy-v7/Cargo.lock` at the scope commit).

| Primitive | Normative reference | Implementing crate (pinned) | Where used |
| --- | --- | --- | --- |
| HKDF-SHA-256 | RFC 5869 | `hkdf 0.12.4`, `sha2 0.10.9` | `wavefunction-crypto` key schedule: file-key wrap key, per-epoch record keys (design §3) |
| XChaCha20-Poly1305 AEAD | draft-irtf-cfrg-xchacha-03 (the crate documents that this is an IETF draft, not an RFC) | `chacha20poly1305 0.10.1` (with `aead 0.5.2`, `cipher 0.4.4`, `poly1305 0.8.0`, `inout 0.1.4`) | all record sealing; normative Appendix A.3 vector passes in crate tests |
| Argon2id v1.3 | RFC 9106 §4 second-recommended profile (design §4) | `argon2 0.5.3` (with `password-hash 0.5.0`, `blake2 0.10.6`, `cpufeatures 0.2.17`) | passphrase → master key, `m = 64 MiB, t = 3, p = 4`, 16-byte salt, 32-byte output |
| X-Wing KEM (ML-KEM-768 + X25519 hybrid) | draft-connolly-cfrg-xwing-kem-11 (pinned; label `5c2e2f2f5e5c`) | **none in the format crates — no KEM is implemented in the product path.** A feature-gated qualification backend exists in `wavefunction-kat` (`ml-kem 0.3.4`, whose README states ML-KEM as described in FIPS 203 final; `x25519-dalek 2.0.1`; `sha3 0.10.9`/`shake 0.1.0`/`keccak 0.1.6`; `digest 0.10.7`) and matches all three draft-11 Appendix C vectors | design §2/§3 recipient slots are **format-reserved only** (zero slots in v1); see `LOCAL-QUALIFICATION.md` §C |
| SHA-256 | FIPS 180-4 | `sha2 0.10.9` | header hash, commit/witness chain links (design §7) |
| SHAKE256 / SHA3-256 | FIPS 202 | `sha3`/`shake`/`keccak` above | X-Wing seed expansion and combiner — qualification backend only |
| CSPRNG | OS entropy via `getrandom 0.2.17` | `getrandom` | salts, file keys, AEAD nonces, `file_id` |

Supporting crates in the lockfile that touch key material paths include
`zeroize 1.9.2`, `subtle 2.6.1`, `rand_core 0.6.4`, and (Unix-only) `libc 0.2.191`
for `flock`/`fsync` directory handling in `persist.rs`.

## 3. Construction summary

Full text: design §§3–9. Headlines only; cite the design, do not re-derive here.

- **Key hierarchy (implementation, current source):** `MK = Argon2id(passphrase, salt)`;
  the random 32-byte file key `FK` is wrapped directly under `MK` with
  XChaCha20-Poly1305 using the fixed `wavefunction/v1/file-key-wrap` AAD
  (`wrap_file_key` in `wavefunction-format`). There is no additional HKDF on
  the passphrase-wrap path. Optional X-Wing recipient slots are reserved but
  not implemented in the product path. Record keys are
  epoch-separated: `record_key(epoch) = HKDF-SHA-256(FK, "wavefunction/v1/record-key" ‖ epoch)`.
- **AAD layout (design §5; `build_aad`, `crates/wavefunction-format/src/lib.rs:306-339`):**
  fixed 84-byte struct, little-endian, no separators:
  `file_id[32] @0 ‖ format_version u16 @32 ‖ seq u64 @34 ‖ type u8 @42 ‖ epoch u32 @43 ‖ plain_len u32 @47 ‖ header_hash[32] @51 ‖ aad_reserved u8 @83 (=0)`.
  Offsets are defined once in `crates/wavefunction-size` (`AAD_*_OFFSET`, `AAD_LEN`)
  and asserted by `aad_layout_is_84_bytes_and_offset_correct`.
- **Record framing (design §5/§6):** cleartext `seq(8) ‖ epoch(4) ‖ type(1) ‖ plain_len(4)`
  then `nonce(24) ‖ ciphertext(plain_len+16)`; `plain_len ≤ 64 KiB` enforced before
  allocation. Unknown record types are a hard error for the file's format version.
- **Commit/witness chain (design §7):** each save appends staged records then a
  `COMMIT` record binding the ordered covered `(seq, type)` set and
  `previous_commit_hash`; the witness link is SHA-256 over the full commit
  record. All commit records are retained (history is storage).
- **Epochs (design §3/§9):** a new record-key epoch begins only on explicit
  rekey (`REKEY` marker sealed under the outgoing epoch, commit sealed under the
  new epoch) or compaction; never periodically.
- **File-key wrap / passphrase change (current implementation):** the initial
  wrap uses `MK` directly (not `HKDF(MK)`). `prepare_passphrase_change` keeps the
  same `FK`, generates a fresh salt/master key, and re-seals every record because
  the header hash is AAD-bound; it does **not** revoke a party holding an old
  copy plus the old passphrase, since that party can recover the unchanged `FK`.
  Compaction is the operation that generates a new `FK`. `Session::unlock` pays
  Argon2id once for normal appends/rekeys.
- **Compaction (design §9):** writes a fresh file (new `file_id`, new `FK`, new
  salt on the passphrase-confirmed path; retained salt on the session path)
  containing only the active text, with a `COMPACTION` lineage record naming the
  predecessor; the old file is replaced atomically only after the new file
  verifies.
- **Save transaction:** temp sibling → write → `fsync` file → `rename` →
  `fsync` parent directory (`persist::publish_atomically`). The expected-state
  comparison is a `(len, modified_nanos)` heuristic performed before rename,
  not a race-free compare-and-swap against non-cooperating writers. A directory
  sync error can be returned after rename, so callers must reconcile visible
  disk state with the session. Store append/rekey/compaction candidates are now
  prepared before publication and adopted only after success or confirmation
  that those exact bytes became visible.
- **Store layer:** `Store::create` refuses to clobber; open/recovery perform a
  post-authentication snapshot check. `Lock` uses an advisory persistent sibling
  sidecar on Unix (not the replaceable document inode); it is not a security
  boundary against writers that ignore the lock. Non-Unix remains unlocked.

## 4. Known weaknesses and non-claims (stated by us, not for the reviewer to discover)

1. **No KEM in the product path.** X-Wing exists only as reserved header space
   and a qualification backend. There is no confidentiality claim that depends
   on it, and none should be inferred.
2. **No external monotonic anchor.** A byte-perfect revert to an earlier valid
   committed prefix is undetectable from the file alone (design §7). Detection
   requires comparing `commit_hash` against a head persisted elsewhere.
3. **Advisory locking only.** Current code locks a persistent sibling sidecar on
   Unix, avoiding lock loss when the document inode is atomically replaced.
   Writers that ignore it can still race the pre-rename `(len, mtime)` conflict
   heuristic; network filesystems may ignore `flock`. Off Unix, no lock is taken.
   The sidecar's permissions, symlink behavior, and lifecycle need platform review.
4. **Power-loss durability unmeasured** on every filesystem/device (design §8
   item 7). Process-kill (SIGKILL) fault injection has run on tmpfs and btrfs
   (100 iterations each, 0 unreadable/mixed — `LOCAL-QUALIFICATION.md` §B);
   that is software atomicity with the page cache intact, not a power-cut
   result. ext4/xfs loopback and VM power-cut modes are blocked/unrun.
   `sync_directory` is a no-op off Unix (`persist.rs` `#[cfg]`), so Windows
   durability is unproven by construction.
5. **Pre-1.0, unaudited PQ crates.** `ml-kem 0.3.4` (qualification backend only)
   is pre-1.0 and unaudited; the `x-wing` crate on crates.io targets draft-06,
   not the pinned draft-11, and is deliberately not used.
6. **Argon2id floor-device cost unmeasured.** Measured on the owner's laptop
   (median ≈0.21–0.32 s, peak RSS ≈65.9 MiB — `LOCAL-QUALIFICATION.md` §A);
   the lowest supported device and the confined Linux target are still owed.
7. **No confidentiality/integrity/release claim.** This is a format prototype.
   Independent review (this packet) is a PRD mandate and is outstanding;
   design §13's approvals are design decisions, explicitly not an audit.
8. **Deleted text persists as ciphertext** in the append-only log until explicit
   compaction (design §9); external backups may retain pre-compaction copies.
9. **Prototype status:** no application calls the store yet (Task E unrun);
   `Store`/`Session` deliberately do not implement `Debug`/`Clone`.

## 5. What we most want attacked

1. **AAD field layout:** is every security-relevant field authenticated? In
   particular: nonce (not in AAD — is nonce uniqueness per record key/epoch
   actually guaranteed by construction?), `plain_len` vs ciphertext length
   handling, the reserved byte, and whether `format_version` binding interacts
   correctly with the header's own authentication (header is cleartext;
   `header_hash` binds it into every record — check for circularity or gaps,
   e.g. fields in the header *not* covered by `header_hash`).
2. **Commit-chain coverage rule:** does the commit payload cover exactly the
   records it must (ordered `(seq, type)` pairs and `previous_commit_hash`), with
   content integrity supplied by per-record AEAD, and can a record be
   added/reordered/retyped/dropped while still passing a full read or recovery?
3. **Nonce handling per epoch:** random 24-byte nonces per record under
   per-epoch keys — birthday honesty for very large/long-lived files, and
   whether any path (append after recovery, rekey, compaction, session reuse)
   can ever reuse a `(record_key, nonce)` pair.
4. **Passphrase-slot wrap:** code wraps `FK` directly under `MK` with fixed
   AAD (not HKDF-derived) — assess domain separation, wrong-passphrase behavior,
   header/slot transplant resistance, and whether retaining the same `FK` across
   passphrase changes meets the intended revocation semantics.
5. **Recovery scan's stop-at-first-fault rule:** `recover_document` discards
   everything after the first record that fails to parse/authenticate/fit the
   sequence. Can an attacker use a crafted fault to make recovery accept a
   state the strict reader would refuse (or vice versa), or to hide a later
   valid commit?
6. **Retained-commit size growth:** every commit is kept forever (until
   compaction). Does file growth leak anything beyond length (commit cadence,
   plaintext-length patterns via `plain_len` in cleartext framing), and is the
   growth bound honest for a 60-year document?
7. **Epoch transitions:** `REKEY` marker authentication under the outgoing
   epoch; can a stale-epoch record be replayed into a later epoch, or an epoch
   skipped/rolled back?
8. **Compaction lineage:** can the `COMPACTION` marker's provenance claims be
   forged or omitted in a way a reader would accept?
9. **Length/allocations before authentication:** every length is checked before
   allocation in principle — verify there is no path (header parse, record
   framing, manifest/commit payloads, size-limit checks) where attacker-controlled
   lengths drive allocation or panic before authentication.
10. **Argon2id parameter handling:** header-recorded `kdf_m/t/p` are
    range-checked before derivation — can a crafted header force excessive
    memory/time or a weak derivation that still opens?
11. **X-Wing qualification backend** (`crates/wavefunction-kat/src/backend_xwing.rs`,
    feature-gated): combiner/label/expansion fidelity to draft-11 §5 beyond the
    three Appendix C vectors, and whether `ml-kem 0.3.4`'s FIPS 203 tracking
    claim holds for the `KeyGen_internal`/`EncapsulateDerand` paths used.
12. **Side channels in scope:** passphrase handling (password-hash crate +
    zeroization — `Session`/`Store` deliberately lack `Debug`), and the
    `flock`/rename observable surface in `persist.rs`.

## 6. Explicitly out of scope

- The GPUI prototype shell/UI (`crates/gpui-core-check`, `crates/text-window`)
  and all editor behaviour, IME, accessibility, and platform window code.
- The vendored GPUI (`holonomy-v7/vendor/zed`) and `vendor/xim-ctext`.
- `wavefunction-size` and `wavefunction-kat` *harness* code, except item 11
  above for the backend module.
- Android SAF behaviour (different API, different guarantees — design §8).
- Anything requiring network services (there are none by design), accounts,
  sync, or sharing UI.
- Performance benchmarking beyond the measurements already recorded in
  `LOCAL-QUALIFICATION.md` (Argon2id laptop timing; SIGKILL save latencies).

## 7. Prior AI pre-review and remediation status (not independent audit)

An owner-provided local AI review of an earlier source snapshot reported
candidate findings in recovery accounting, session/publish transactionality,
locking across atomic replacement, KDF metadata handling, passphrase-change
semantics, and documentation drift. Its report included reproduction claims;
those are leads, not independently verified audit conclusions. The current
source snapshot in §1 includes changes since that report:

- Recovery now counts parsed fault records after the last verified commit as
  discarded and restores the checkpoint sequence; `Session::recover` rejects
  rollback/divergent input. Regression tests were added.
- Store append, rekey, and compaction prepare/self-verify before publication;
  append/rekey/compaction reconcile session state if the new complete bytes are
  visible after a post-rename error. Passphrase change has corresponding
  prepare/adopt behavior.
- Unix locking now uses a persistent sibling sidecar created mode `0600` with
  `O_NOFOLLOW`, survives atomic rename, and has a symlink-refusal regression
  test. It remains advisory; non-Unix remains unlocked.
- Open/recovery compare the authenticated byte snapshot with the path after KDF
  work. The publish conflict check remains a pre-rename `(length, mtime)`
  heuristic and is not a CAS against uncooperative writers.
- KDF profile ID now requires exact supported `m/t/p` values, rather than
  accepting a broad range while deriving with constants.

These changes have CI coverage but have not received an independent human
cryptographic review. Re-review the current source from scratch and verify each
remediation directly. Unresolved AI-review leads include sidecar lock-file lifecycle and hostile
parent-directory behavior, non-cooperating writer races, rollback without an
external monotonic anchor, retained `FK` on passphrase change (so old copies are
not revoked), direct-MK wrapping vs stale design prose, commit payload semantics,
zeroization/memory-wiping configuration, and performance/DoS behavior. See the
owner's original AI report for its test IDs and line references; do not rely on
those old line numbers or assume its severity ratings are authoritative.

## 8. Candidate reviewers (no one has been contacted)

Per runbook §5 step 3: candidates are listed for the owner to decide; **none
has been contacted, and no cost or lead time below is a quote** — obtaining
them is the owner's next step, not this packet's claim.

| Candidate | Why plausible for this scope | Cost | Lead time |
| --- | --- | --- | --- |
| Trail of Bits | Custom cryptography + Rust review track record | Not quoted — request scoping quote | Not quoted |
| Cure53 | Independent crypto/code audits, adversarial testing style | Not quoted — request scoping quote | Not quoted |
| NCC Group | Large-firm cryptography assessment capacity | Not quoted — request scoping quote | Not quoted |
| Zellic | Younger audit firm, Rust/crypto focus | Not quoted — request scoping quote | Not quoted |
| OSTIF (broker) | Brokers individual researchers; can suit a small prototype budget | Not quoted — request scoping quote | Not quoted |
| Individual academic cryptographer (via OSTIF or direct) | Cheapest credible option for a 3-crate, ~4.8k-line scope; availability varies | Not quoted — request scoping quote | Not quoted |

Realistic scoping input for whoever enquotes: approximately 5,751 lines across
crypto, format, persistence, and store sources at the §1 snapshot, plus 275 lines
of feature-gated X-Wing qualification backend for the specific item 11; this
excludes tests and vendored dependencies. Use the immutable commit and hashes in
§1 when requesting a quote, then re-pin if the source changes before kickoff.

## 9. How to report back

Findings should be filed as issues against `c4us4l1ty/holonomy` with: the
claim attacked, the mechanism of failure, and the smallest demonstration
(a failing test is ideal — the repository's rule is that a finding keeps its
test red rather than being argued away).
