# AI pre-review leads 1–6: source-triage log

**Status:** preliminary maintainer-side reproduction/triage, not independent review. This records source tracing and existing/new test evidence; it does not certify the format or cryptography. Rust cannot be executed in this workspace (`cargo`/`rustfmt` are not installed); hosted CI is the required execution environment.

- Initial leads 1–6 snapshot: `b1300afea94fab880f4da26d380c79ef66e6f5c2`.
- Extended leads 7–12 and bounded-read fix snapshot: `04564d70a3ad022f7eb42d54f773ae74d0fdf25d`.
- Scope: current format and crypto source, focused on review-packet leads 1–6.
- New regression test: `record_authentication_rejects_each_aad_field_and_nonce_tampering` in `crates/wavefunction-format/src/lib.rs`. It changes each variable AAD component and the nonce of an authenticated record and expects authentication failure. Hosted CI push run 49474766860 and PR run 49474773657 both passed, including formatting and workspace compile/tests.
- Source SHA-256 at initial leads 1–6 snapshot:
  - `wavefunction-crypto/src/lib.rs`: `7b3fc31627f4ce188df64d503ada8c1a15cd0288ecffdabf94752b16bd5b08f2`
  - `wavefunction-format/src/lib.rs`: `612ef22d0fa943068682b9e53cd5fa3cbb97d8e74d831f2b3cce8636e5ac02c1`
  - `wavefunction-format/src/persist.rs`: `53565d5f9e7200677f452e66611dc7669d71b6e473fc9055e23e5e8170abd5e8`
  - `wavefunction-store/src/lib.rs`: `89496797d046af9281ccbdedc4168710362504ea7b8d8579f903a9ad73a47b60`

| Lead | Source-triage result | Evidence / remaining work |
| --- | --- | --- |
| 1. AAD/header coverage | No bypass reproduced by source tracing. `Header::hash` hashes canonical serialized header bytes; `build_aad` includes file ID, version, sequence, type, epoch, plaintext length, and header hash. The nonce is passed as the AEAD nonce, not AAD. Reserved AAD byte is constant zero and has no independent serialized input. | Existing layout test pins offsets; new test mutates all seven variable AAD components and nonce. It does not establish correctness of every caller or prove cryptographic implementation security. Await CI for the new test. Header parser also rejects nonzero reserved flags. |
| 2. Commit coverage | No record insertion/reordering bypass reproduced by source tracing. Commit plaintext is the ordered `(seq, type)` list plus predecessor commit hash; every record's ciphertext is separately AEAD-authenticated, and `commit_hash` hashes the complete serialized commit record. | Existing tests cover predecessor-link chaining, maximum count, and recovery cases. No new crafted authenticated reordering test was added in this pass; a reviewer should still inspect all writer/reader paths. |
| 3. Nonce handling | No deterministic nonce reuse path identified in the inspected sealing code: record and passphrase-slot nonces come from `getrandom` as 24-byte values. This is probabilistic uniqueness, not a uniqueness invariant. | Repeated passphrase changes/rewrites add more nonce draws under the unchanged file key; the cumulative lifetime/version model is not directly tested. Birthday estimate depends on the number of encryptions under each key and should be documented against realistic rewrite counts. |
| 4. Passphrase slot | Current code wraps the file key directly under the Argon2id master key with fixed `FILE_KEY_AAD`. No exploit was reproduced from that choice alone. Confirmed semantic limitation: a passphrase change retains the same file key, so an old copy plus old passphrase still reveals that key; this is not revocation. | This limitation is documented. Whether direct-MK wrapping has adequate domain separation is a protocol-review question, not settled by this source pass. |
| 5. Recovery stop-at-first-fault | The scanner stops at the first parse/auth/sequence/semantic fault and, if a verified checkpoint exists, returns exactly that checkpoint and counts the remainder as discarded. No accept-beyond-fault path was reproduced. | Existing regression `recovery_counts_a_parsed_fault_record_after_a_commit_as_discarded` asserts strict-read rejection, recovery to committed text, exact discarded length, and mutation refusal before explicit recovery. This pass did not execute the test locally. |
| 6. Retained commit growth | **Confirmed scaling cost, not a cryptographic break:** commits include the cumulative covered-record list. With one new covered record per save, commit-list bytes grow quadratically with commit count. | `MAX_COMMITTED_RECORDS = 7,278`. Starting with two covered records in the initial commit and adding one per append gives at most 7,277 commits through 7,278 entries. The sum of entries is 26,488,280; at 9 bytes each that is 238,394,520 bytes. Adding 91 bytes per commit for count, predecessor hash, tag, and record frame yields about 239,056,727 bytes (about 228 MiB) of commit records alone, before content records. This is a conservative arithmetic bound for this save pattern; compaction is required before the count limit, and actual UX/DoS impact needs measurement. The cleartext framing also exposes record lengths and save cadence. |

## Reproduction arithmetic for lead 6

```python
limit = 7_278
commit_count = limit - 1
covered_entries = sum(range(2, limit + 1))
commit_bytes = covered_entries * 9 + commit_count * 91
# 239_056_727 bytes of commit records alone
```

## Conclusion

This pass found no confirmed cryptographic bypass in leads 1–5 from source inspection; that is not proof those paths are sound. Lead 6's quadratic retained-commit growth is confirmed by the format's cumulative-list encoding and merits explicit product limits, compaction UX, and performance qualification. The AAD/nonce mutation test passed hosted CI on commit `b1300afea94fab880f4da26d380c79ef66e6f5c2`. Human cryptographic review remains a separate gate.

## Additional source triage: leads 7–12

This extension follows the review packet checklist against the code at branch commits `dcb68bc`–`04564d7`; all Rust execution remains delegated to hosted CI.

| Lead | Source-triage result | Evidence / remaining work |
| --- | --- | --- |
| 7. Epoch transitions | No stale-epoch or skipped-epoch acceptance reproduced by inspection. A `REKEY` record is authenticated under the current key, its plaintext must be the next epoch, and the following commit is sealed under the new epoch. | Existing `records_from_a_stale_epoch_are_rejected`, `rekey_is_covered_by_recovery`, and `repeated_rekeys_advance_monotonically` tests cover key cases. `wrapping_add(1)` in the scanner is worth replacing with checked arithmetic for clarity; the on-disk record-count bound makes reaching wraparound infeasible in a valid file, and the writer itself uses checked increment. |
| 8. Compaction lineage | No forgery bypass reproduced, but the lineage is an authenticated **claim**, not a verifiable ancestry proof. The compaction record carries old file ID and old commit hash under the new file key; the scanner exposes only the old commit hash and has no external anchor or old file to compare. | Tests check that compaction records the expected parent hash. Do not describe this as proof that the new file descends from a specific old file; a trusted external head or retained predecessor is needed for that. |
| 9. Length/allocation bounds | **Found and fixed a read TOCTOU risk.** Previously `read` checked `metadata(path)` then separately called `fs::read(path)`, so a non-cooperating writer could replace/grow the path between those operations and bypass the 64 MiB pre-allocation check. | `read` now opens once, reads metadata from that handle, and uses `read_bounded` to consume at most limit+1 bytes. `bounded_reader_detects_growth_after_the_metadata_snapshot` simulates a stream larger than its observed metadata and expects `TooLarge`. Hosted CI for fix commit `04564d70a3ad022f7eb42d54f773ae74d0fdf25d` passed formatting and workspace compile/tests. The preceding attempt failed compilation because `std::io::Read` was not imported; the follow-up added the trait import. |
| 10. KDF metadata | No excessive/weak profile accepted by inspection. `check_kdf_profile` requires exact supported values before Argon2 derivation. | Existing hostile-parameter test checks huge, weaker, and tiny `m` values; it does not benchmark deliberate repeated unlock attempts or all platform resource limits. |
| 11. X-Wing backend | The feature-gated test backend implements the draft-11 derivation/combiner flow and checks three Appendix C vectors. No mismatch was found in this source pass. | Three KATs are narrow evidence, not broad conformance. Invalid input paths use assertions/`expect` and are acceptable only while this remains qualification-only; it is not a production KEM API. The FIPS 203 implementation claim and exact dependency revision still require human/spec review. |
| 12. Secret handling / side channels | No direct secret-printing path found in inspected key wrappers: master/file/record keys zeroize on drop and redact `Debug`; `Session` does not implement `Debug`. Argon2 working memory and output are now guarded. | This does not prove erasure of every transient, allocator copy, AEAD internal, or compiler-generated value. Timing of KDF, locks, and filesystem operations remains observable; no side-channel measurement was performed. |

Extended triage code snapshot: `ef7d563155e2e3d839a8e1be781e15a420824342`. Source hashes: format `612ef22d0fa943068682b9e53cd5fa3cbb97d8e74d831f2b3cce8636e5ac02c1`; store `0af9c6eef8e92b351031b83aa1210df528e595ddc59942dc8e23c620c261150a`. This follow-up also clarifies that an error detected after consuming limit+1 bytes reports a lower-bound size. Hosted push and PR checks for this follow-up passed formatting and workspace compile/tests.
