# Local AI pre-review instructions — protected-document implementation

**Purpose:** use a locally run coding/review agent as an adversarial pre-review of the protected-document code, before commissioning or seeking an independent human cryptographic review. This is a way to find defects cheaply; it is **not** an independent audit, does not satisfy the PRD's independent-review gate, and must not be described as security certification.

## Reviewer setup

Run the local agent in a fresh context with read-only access to this checkout. Give it this file, `PROTECTED-DOCUMENT-DESIGN.md`, `REVIEW-PACKET.md`, `LOCAL-QUALIFICATION.md`, and the sources named below. Do not give it prior conclusions from another agent until its first-pass findings are recorded. If the local tool supports separate agents, ask two reviewers to work independently: one on parser/state-machine invariants, another on cryptographic constructions and nonce/key lifecycle. Then have a third pass challenge both sets of findings against the code. No agent should edit code during review.

Scope (current checkout, not the stale commit labels in older packet text):

- `crates/wavefunction-crypto/src/lib.rs`
- `crates/wavefunction-format/src/lib.rs`
- `crates/wavefunction-format/src/persist.rs`
- `crates/wavefunction-store/src/lib.rs`
- relevant tests under those crate directories
- only for the KAT-specific question: `crates/wavefunction-kat/src/backend_xwing.rs`

The GPUI shell, vendored GPUI, and X-Wing qualification backend (except its stated KAT fidelity) are outside the core review. Treat all repository prose as claims to verify, not as authority. Verify current source and tests directly. In particular, do not assume older line counts, commit IDs, or statements in `REVIEW-PACKET.md` still match this checkout.

## Instructions to the local reviewer

Act as a skeptical cryptographic and systems-code reviewer. Do not merely summarize design intent or praise passing tests. Trace attacker-controlled bytes from file entry points through parsing, allocation, authentication, recovery, and state changes. Trace passphrases and key material from derivation through use, errors, and destruction. Check actual code paths, not only comments.

For every candidate finding:

1. State the violated security/safety property and threat assumptions.
2. Give exact current file and function/line references (include commit hash if available).
3. Explain a concrete attack or failure sequence, including bytes/state transitions as appropriate.
4. Identify whether strict open, recovery, append, rekey, compaction, passphrase change, or shell integration is affected.
5. Provide the smallest reproducible test or harness. Do not modify or weaken an existing test to make a claim pass.
6. State severity and confidence separately. Mark speculation as a question, not a finding.
7. Check whether the finding is already accurately disclosed in the design/qualification documents; disclosure does not make a defect harmless.

At minimum, independently attack these areas:

- AAD/header hash coverage, canonical encoding, reserved fields, and version/domain separation.
- Record framing, lengths, integer conversions, allocation limits, malformed/truncated input, panic paths, and parser consistency.
- Nonce generation and uniqueness under each epoch key across append, retries, recovery, rekey, compaction, sessions, and failures.
- Commit/witness coverage, sequence monotonicity, record order/type binding, rollback/replay, truncation, and whether recovery can accept a state strict open rejects.
- Epoch transitions and stale-record replay; key derivation domain separation and key lifetime/zeroization.
- Passphrase wrap, KDF parameter validation before expensive derivation, error/timing behavior, corrupted/transplanted headers, and wrong-key handling.
- Compaction lineage, atomic publish/conflict checks, crash points, temporary-file handling, directory sync semantics, locks, and non-cooperating writers.
- API invariants across `Store` and `Session`, particularly dirty draft/save behavior, save after recovery, rekey and passphrase change, and any whole-document plaintext copies.
- X-Wing draft-11 backend combiner and input/output handling against the pinned specification and vectors, without treating a KAT match as proof of broad correctness.

Use this as an adversarial checklist, not a requirement to manufacture a flaw. If a property is sound, cite the exact code and tests that support that assessment and name residual limits. Tests are evidence only for the paths and assertions they exercise.

## Suggested two-pass protocol

**Pass 1 — blind source review:** inspect sources and tests without reading the known-weakness list first. Record suspected issues and invariants. This reduces anchoring on the existing packet.

**Pass 2 — claim challenge:** read `REVIEW-PACKET.md`, `PROTECTED-DOCUMENT-DESIGN.md`, and `LOCAL-QUALIFICATION.md`. Compare every documented claim and non-claim with code. Look for missing caveats, stale scope/commit metadata, or tests that do not prove the associated claim.

**Reproduction:** for any plausible issue, add a temporary test/harness outside the tracked tree or in an isolated worktree; run the narrowest relevant Rust test, then workspace tests if possible. Record toolchain and exact commands. Do not leave exploratory artifacts in the repository. If Rust cannot be run, mark reproduction blocked and provide a precise test recipe; do not infer compilation success.

**Cross-examination:** give reviewer B the candidate findings (not B's own analysis) and ask it to disprove each against source, then ask reviewer A to respond to counterarguments. Preserve both the original and challenged finding so disagreement is visible. An LLM's agreement is not independent evidence.

## Required report

Write a concise report with:

- exact reviewed commit and source-file hashes (or state if unavailable);
- scope and exclusions;
- method, model/tool identity as the local operator can report it, date, Rust version, commands, and tests actually run;
- findings table with severity, confidence, reproducibility, and exact references;
- non-findings / properties checked and evidence;
- unresolved questions, blocked checks, and disagreements;
- explicit statement: **AI pre-review only; not an independent cryptographic audit**.

Do not amend production code or rewrite `REVIEW-PACKET.md` based on unverified AI conclusions. Send candidate findings back for human triage and reproduction. A high-severity plausible finding should be treated as open until resolved, not averaged away by another model's approval.
