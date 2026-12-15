# AI pre-review leads 1–6: source-triage log

**Status:** preliminary maintainer-side reproduction/triage, not independent review. This records source tracing and existing/new test evidence; it does not certify the format or cryptography. Rust cannot be executed in this workspace (`cargo`/`rustfmt` are not installed); hosted CI is the required execution environment.

- Reviewed commit: `b1300afea94fab880f4da26d380c79ef66e6f5c2`
- Scope: current format and crypto source, focused on review-packet leads 1–6.
- New regression test: `record_authentication_rejects_each_aad_field_and_nonce_tampering` in `crates/wavefunction-format/src/lib.rs`. It changes each variable AAD component and the nonce of an authenticated record and expects authentication failure. Hosted CI push run 49474766860 and PR run 49474773657 both passed, including formatting and workspace compile/tests.
- Source SHA-256 at reviewed commit:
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

This pass found no confirmed cryptographic bypass in leads 1–5 from source inspection; that is not proof those paths are sound. Lead 6's quadratic retained-commit growth is confirmed by the format's cumulative-list encoding and merits explicit product limits, compaction UX, and performance qualification. The new AAD/nonce mutation test still needs its hosted CI result. Human cryptographic review remains a separate gate.
