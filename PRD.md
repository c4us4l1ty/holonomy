# Holonomy v7 — Product Requirements Document

**Status:** Draft for product discussion; limited feasibility implementation exists, but product decisions remain open

**Version:** 0.1

**Date:** 2026-12-07

**Product direction:** Fork Quiet MD; preserve its writing behavior and document model where appropriate; use GPUI; implement the entire product in Rust; add H1-inspired process isolation; incorporate selected v5.1.0/v6 corrections. Target platforms: Linux and Android.

> **Core promise:** Holonomy v7 is a smooth, capable rich-text editor using Markdown as its core document representation, with a variable-length encrypted `.wavefunction` file for protected storage and ordinary `.md` for explicit plaintext interchange.
>
> **Important honesty:** `.wavefunction` is meant to protect document contents at rest; `.md` is ordinary readable plaintext. Exporting or saving as `.md` removes the at-rest confidentiality for that copy. H1-style process isolation complements encryption; it does not replace it.

---

## Current v7 implementation status (2026-12-07)

This discussion draft began on 2026-12-05. Since then, `holonomy-v7/` has gained an isolated Rust workspace, a pinned and locally patched GPUI source snapshot, a small Linux shell/input-test target, a bounded in-memory Markdown draft, and a prototype single-file plain-text `.md` import/export flow. These are feasibility spikes, not a complete v7 application or security controls; hosted run [48221488698](https://github.com/c4us4l1ty/holonomy/actions/runs/48221488698) passed formatting, locked workspace tests/build, and Linux smoke for this snapshot. File-picker portal and non-Linux behavior remain unqualified. See `BUILD-PLAN.md` and `holonomy-v7/UPSTREAM-AUDIT.md` for the detailed evidence and limitations. There is no protected-document format, encrypted file I/O, saved-state tracking, recovery flow, crash-durability guarantee, end-to-end process confinement, or Android-qualified product. Test results apply only to the named paths; they are not security certification.

| Capability | v7 status today | Intended v7 requirement |
| --- | --- | --- |
| Quiet MD fork and GPUI frontend | Pinned source and patched GPUI are present; the local shell is a small input/layout prototype, not Quiet MD integration or feature parity. | Fork a pinned upstream revision; keep the actual writing behavior and qualify on Linux and Android. |
| Rust-only product implementation | Prototype crates and shell are Rust; no complete product exists. | Product logic and UI in Rust; no Kotlin/Java/Swift/C++ product implementation. Any unavoidable declarative packaging or OS bridge must be documented. |
| Network denial / no AI-agent integration | Static source/dependency preflight and a Linux smoke check for Internet-domain socket attempts exist. They do not deny network access or prove the final artifact is offline. | Remove network clients and deny app network access at the OS boundary; no sync, telemetry, updates, remote fonts, cloud, or agent endpoints. |
| Post-quantum cryptography (PQC) | Not implemented; protocol and recovery design require independent review. | Mandatory for encrypted `.wavefunction` and release authenticity; exact key envelope and algorithms require review. Plain `.md` interchange stays unencrypted. |
| No-SVG policy / H1-style bundled fonts | GPUI has a source patch and static source/dependency checks; final-binary and full asset review remain open. Bundled-font coverage is not qualified. | No SVG parser or SVG assets in runtime/user content; bundle compressed, subsetted, licensed fonts with sufficient multilingual coverage and no downloads. |
| Android platform confinement | Not started or device-qualified. | Use Android's app sandbox and explicit Storage Access Framework grants; qualify it independently. |
| Markdown and variable-length `.wavefunction` storage | A bounded in-memory Markdown draft and a prototype single-file `.md` import/export flow exist; hosted run [48221488698](https://github.com/c4us4l1ty/holonomy/actions/runs/48221488698) passed locked workspace tests/build for this snapshot. There is no `.wavefunction` implementation or protected document storage; portal/native-platform picker behavior remains unqualified. | Markdown is the logical content model; variable-length `.wavefunction` is the encrypted on-disk format; `.md` is explicit plaintext import/export. |
| Bounded plaintext, safe saves, update compatibility | The prototype caps its own draft and each plain `.md` file at 64 KiB and native text queries at 4 KiB. Export confirms before replacement and uses a temporary-file commit path, but this is not an all-copy plaintext guarantee, crash-durability contract, protected save/recovery flow, or update-compatibility implementation. | Implement and pass the separate gates in this PRD before claiming protection or durability. |

## 1. Purpose

This PRD defines the next Holonomy product direction. It draws primarily from H1's attempt to make security a property of the running process, while learning from the usability, memory, storage, and claim-correction work in v5.1.0 and v6.

The product must not repeat v6's reported gap: an interface that looked similar to Quiet MD but did not behave like the writing experience the user wanted. Smooth scrolling in large documents, responsive editing, and rich-text authoring are product requirements—not polish to defer until after the security work.

This document is a **draft specification**. Requirements marked as targets or open decisions are not claims about existing code and must not be described as already implemented.

## 2. Product vision

Holonomy v7 is a security-focused, Rust-only fork of Quiet MD using GPUI, targeting Linux and Android. The fork should retain Quiet MD's real editing behavior and document model as its starting point, rather than recreate a lookalike editor. Holonomy adds H1-inspired least-privilege isolation and adopts v5.1.0/v6 lessons about realistic claims, bounded work, and preserving data. “Rust-only” means all app/product logic and UI are Rust; unavoidable OS packaging metadata or a minimal Rust-to-OS bridge is not a separate app implementation and must be documented.

The app should:

1. Keep Quiet MD's actual writing interactions, rich editing, and responsive large-document behavior, subject to security review and platform qualification.
2. Use Markdown as the core content representation; store protected documents in a variable-length encrypted `.wavefunction` format and support ordinary `.md` as explicit plaintext import/export.
3. Apply H1-inspired process isolation and least privilege, adapted separately for Linux and Android.
4. Keep the core editor local-only and remove or isolate capabilities that undermine the threat model.
5. Make post-quantum cryptography mandatory for `.wavefunction` confidentiality and release authenticity; do not claim `.md` exports are encrypted.
6. Preserve the user's documents across application upgrades, interrupted saves, and format evolution.

### What should make v7 materially different

The aim is not “more secure” as a slogan. v7 has to earn its case against H1/v3, v5.1.0, v6, and the pinned Quiet MD fork with the same-document, same-device measurements in §9:

- **Two orders less maximum text exposure (target):** v6's published resident-plaintext ceiling is 8 MiB. v7's target is a 64 KiB active text window and an 80 KiB hard ceiling for all v7-owned document-text copies, a nominal **102.4× ratio** against that earlier ceiling. The historical and proposed inventories may not be methodologically identical, so do not claim an achieved 100× improvement unless the same-document workload and comparable measurement method establish it. GPUI/OS pixel surfaces and opaque dependency internals are measured separately and are not counted as zero.
- **Three orders less storage for tiny notes than H1's fixed image:** a new or compacted 1 KiB note should fit in a `.wavefunction` no larger than 64 KiB, compared with H1's fixed 128 MiB container (about **2,048× smaller**). This does not outperform v6's already-variable file size and must not be marketed as doing so.
- **No UX “security tax” beyond a measured budget:** on Linux, preserve the pinned upstream's editing/scrolling behavior and stay within 10% of its p95/p99 interaction latency on the same hardware while adding encryption and isolation. On Android, define and freeze a separate measured acceptance baseline before implementation; do not claim upstream parity unless that exact upstream revision runs there.
- **A document survives releases:** changing the app binary never silently changes the saved text or rewrites the encrypted file. Each release must prove old `.wavefunction` fixtures still reopen and preserve their last committed content.
- **No remote attack path by design:** no network capability or agent/control endpoint in the app, verified in the shipped Linux binary and Android package rather than merely disabled in the UI.

These are **targets, not achieved results**. The comparisons only count as a v7 win after paired measurements on named hardware. If a target fails, revise architecture or report the miss; do not soften the baseline after seeing results.

### Candidate v7 innovations to build and prove

1. **Secure Scroll Lease:** a strict Rust API lends only the visible/near-visible decrypted segments to the editor through non-escaping, scoped access; the editor cannot retain an unbounded string or reference after the scope ends. The lease has a byte budget and can stop future reads on scroll/lock, but revocation is not proof that prior copies were erased. A frame-budgeted prefetcher may decrypt just ahead of scrolling, but must cancel stale work and remain inside the 80 KiB plaintext ceiling. This joins v6's bounded residency with Quiet MD's smooth scroll instead of choosing one over the other.
2. **Append-and-prove save:** a normal save appends only changed encrypted segments and an authenticated commit/witness protected by the document key (whose key envelope is post-quantum protected). The app confirms success only after the commit is durable and verifiable. Recovery offers the latest valid commit without overwriting the source; compaction creates a separate re-keyed file. This aims to make update and crash recovery a tested property, not a promise.
3. **Offline-by-construction build:** no internet permission, no Internet-domain socket use, no dormant sync/agent/updater clients, no remote fonts, and no SVG parser. CI inspects the Android manifest, Rust dependency graph, and Linux syscall profile so that offline behavior is enforced in the shipped artifact.
4. **A security/resource budget ledger:** each release reports maximum owned plaintext, peak Argon2id memory, encrypted bytes written per save, frame-time percentiles, and sandbox capabilities. A single regression over a budget fails its gate instead of being hidden by averages or feature flags.

These are novel v7 architecture candidates, not proven inventions or currently implemented features. Each must pass threat review and paired tests before being called a v7 innovation in user-facing material.

### Design principles

- **The words come first:** quiet, legible UI; controls are discoverable and familiar.
- **Behavior is part of the reference:** match useful editing, navigation, scrolling, and formatting workflows, not only colors and spacing.
- **Plain files stay plain:** a `.md` file is Markdown, not ciphertext with a misleading extension.
- **Contain the app, do not overstate what that contains:** sandboxing Holonomy does not prevent another app or the user from reading a plaintext file.
- **Bound work by what is visible:** editing and painting should not repeatedly process a whole large document.
- **Never risk the only copy:** saves and migrations must fail safely and preserve recoverable source data.
- **Security claims require evidence:** each claim names its attacker, boundary, test, platform, and remaining limitation.

## 3. Users and primary jobs

### Primary users

- People who write long-form Markdown and want a polished, rich editing experience.
- People who value local storage and want to understand what the app protects.
- People who want their documents to remain usable in ordinary text editors and other Markdown tools.

### Primary jobs

- Create, open, edit, format, search, save, and export Markdown documents.
- Navigate a long document without scroll stutter or input lag.
- Use rich formatting without being forced to hand-author Markdown syntax for every action.
- Move a document between Holonomy and other Markdown applications without losing its source.
- Know whether a security feature is active, unavailable, or only a goal.

## 4. Product boundaries and terminology

### 4.1 Markdown is the core content representation

The document's ordinary text/content model is Markdown. A `.md` file is standard UTF-8 Markdown source and can be opened in a normal text editor. It is the explicit interoperability/export form, not encrypted storage.

- Never put ciphertext in a file named `.md`.
- Importing or exporting Markdown must not silently discard unknown or unsupported source constructs.
- Saving/exporting `.md` creates a plaintext copy; warn and explain this clearly when exporting from a protected `.wavefunction` document.
- v7 does not require a USB device, account, server, or network connection.

### 4.2 `.wavefunction` is variable-length encrypted storage

Use `.wavefunction` as an encrypted on-disk document format with **variable length**, not H1's fixed 128 MiB container. Treat it as an authenticated storage wrapper for the Markdown-based document and its supported rich structure, not as a new text syntax.

- Store encrypted, independently authenticated records/segments and a versioned manifest; append changed content and commit records rather than rewriting a fixed-size image on every save.
- The encrypted manifest identifies whether the logical body is Markdown or a supported rich-document payload. If Quiet MD's `.xml` rich-document format is retained, it must be carried inside authenticated encryption when stored as `.wavefunction`; standalone XML export remains plaintext.
- A small public format header may identify format version and safe-to-parse KDF parameters, but must not reveal document text. Validate all lengths and KDF costs before allocation.
- The file grows with saved content/history. Without a fixed-size container, file size and growth patterns reveal approximate document size and editing activity; do not claim those are hidden. Optional coarse padding is a separate measured trade-off, not a security proof.
- `.wavefunction` is not a filename disguise: a text editor should see an opaque encrypted binary file and must not expose readable content without successful unlock and authentication.

### 4.3 Rich documents follow Quiet MD's separate model

Quiet MD's current README distinguishes `.md` Markdown notes from `.xml` rich documents and describes its rich-document format as Feishu/Lark DocxXML. v7 may adopt its rich-document editing model and payload schema after licensing, compatibility, and security review. If adopted:

- Preserve the distinction between ordinary Markdown and rich document structures instead of forcing unsupported constructs into private Markdown syntax.
- Inside `.wavefunction`, encrypt the rich payload and metadata in authenticated records. Any standalone `.xml` export is plaintext and must be labeled accordingly.
- Preserve unknown fields; schema migrations must be explicit, transactional, and covered by historical fixtures.

### 4.4 SVG and font policy

v7 will not use SVG as a runtime format, user-import format, or source format for UI icons. H1's final code had limited SVG exceptions (trusted icon SVGs converted at build time and bounded static SVG import in the unsealed desktop build); v7 intentionally chooses the stricter rule. Draw simple UI icons with GPUI primitives or use audited, pre-rasterized bitmap/mask assets. Do not include an SVG/XML renderer just for icons.

Follow H1's embedded-font approach: bundle approved, subsetted fonts in the application, compress them as build assets, and never download fonts at runtime. Inter for proportional UI/body text and JetBrains Mono for code are candidate families from H1, subject to license notices and script coverage. Unlike H1's narrow Latin-focused subset, v7 must test required scripts and provide an offline bundled fallback set for Linux and Android; do not silently substitute a system font that changes layout or glyph coverage.

### 4.5 Security language

“Sandboxed” means the app has reduced operating-system capabilities under a specific platform and configuration. It does not mean:

- a saved `.md` export is encrypted;
- an encrypted `.wavefunction` file is immune to tampering or rollback;
- another app with access to a plaintext `.md`/`.xml` export, or with a way to observe the unlocked process, can read content;
- the visible screen cannot be photographed or captured;
- a compromised OS, kernel, display stack, or physical keylogger is defeated;
- every copy of plaintext in memory or on storage can be proven erased.

The UI and documentation must disclose the actual platform capability rather than using a universal security badge.

## 5. Product scope

### In scope for the v7 product direction

- A Rust-only fork of Quiet MD with a GPUI frontend, targeting Linux and Android as first-class platforms (each independently qualified).
- Markdown as the logical content representation, with explicit plaintext `.md` import/export.
- A variable-length encrypted `.wavefunction` format for protected on-disk storage, with per-record authentication and forward-compatible migrations.
- Quiet MD's separate rich-document capability inside encrypted `.wavefunction` storage, subject to versioning, compatibility, licensing, and security review; standalone exports are clearly plaintext.
- Large-document editing with viewport-oriented layout/paint and bounded plaintext working sets where technically possible.
- H1-inspired process isolation, reduced privileges, and a small system-call surface on Linux; a platform-appropriate Android sandbox and scoped document access.
- A strictly offline v7 application: the protected app has no network features, no network clients, and no network capability.
- Safe, atomic saves and explicit recovery behavior.
- Versioned application behavior and document fixtures to protect against upgrade regressions.
- A security/status view that clearly reports the protection actually active on that device.

### Not in initial scope

- Encrypting ordinary `.md` files while retaining ordinary Markdown compatibility; protected storage uses `.wavefunction` instead.
- Fixed-size `.wavefunction` containers, USB pad material, duress/decoy documents, or custom cryptographic formats.
- Cloud sync, accounts, telemetry, remote collaboration, or online AI services.
- Claiming that a screen capture, clipboard watcher, malicious OS, or external process cannot observe plaintext.
- Reimplementing the full upstream Quiet MD feature set without checking licensing, security fit, and whether each feature belongs in this product.
- Reusing H1's custom crypto or its exact implementation wholesale.

## 6. User experience requirements

### Confirmed product direction

The product owner has selected **Linux and Android**, **GPUI**, and an entirely Rust product implementation; wants Quiet MD's writing behavior; and recommends forking Quiet MD rather than building a lookalike. Treat these as settled direction for this draft. The exact upstream commit, GPUI/Android build viability, Android feature level, and inherited feature set still need qualification.

### UX-1: Quiet MD is a behavioral reference

The design and product team must review Quiet MD's current source and running behavior before implementation. The comparison must cover workflows, not only screenshots:

- open/create documents and return to the library;
- type, select, format, undo, and redo;
- navigate headings and find text;
- scroll through short and very long documents;
- resize the window and use keyboard shortcuts;
- use settings and return to the document without losing session state.

A feature-parity checklist and side-by-side screenshots or recordings at matching viewport sizes are required. Where Holonomy intentionally differs, document why. Visual similarity alone is not acceptance.

### UX-2: Follow Quiet MD's editing model

Use Quiet MD's actual writing behavior as the default: Markdown shortcuts format as the user types, and formatting actions remain available through the editor's normal controls. Keep `.md` documents standard Markdown. Quiet MD also distinguishes rich documents into a separate `.xml` format; v7's default is to inherit that separation and format, subject to review of the exact upstream schema and whether its full behavior works on both Linux and Android. Do not invent a private `.md` dialect.

The inherited feature set should be verified from the chosen upstream revision and include at minimum headings, paragraphs, bold, italic, strikethrough, inline code, links, nested lists, quotes, and fenced code blocks. Tables, math, images, callouts, and other advanced blocks must be supported only in the file format that can represent them losslessly.

Formatting must have consistent toolbar, keyboard, selection, undo/redo, and save behavior. Preserve source constructs and rich-document fields the editor does not edit; do not silently delete or rewrite them. The exact Markdown dialect and rich-document schema are inherited from a pinned, reviewed upstream revision, not guessed from a visual mockup.

### UX-3: Smooth large-document behavior

Scrolling, selection, caret movement, and typing must remain responsive as document size increases. The editor must not rebuild or repaint the entire document for a local change when only a small visible region changed.

- Maintain a single, consistent geometry model for layout, paint, hit-testing, caret, and selection, learning from v6's shared-geometry work.
- Reuse layout and paint work where content and viewport have not changed.
- Keep idle work at zero or near-zero: no continuous repaint loop or background full-document scan when the view is idle.
- Do not make the document's total length the cost of each keystroke or frame.
- Use representative long-document fixtures and test both gradual scroll and large jumps to distant sections.

### UX-4: Navigation and familiar controls

Provide discoverable document/library navigation, formatting actions, search, and keyboard shortcuts. An interaction must have a working action behind it before it appears as an enabled control. Unsupported features must not be represented by fake or inert controls.

### UX-5: Accessibility and platform honesty

Keyboard-only operation, visible focus, readable contrast, text scaling, and native input-method behavior are release requirements. Screen-capture exclusion, secure keyboard input, clipboard handling, and memory locking must be shown per-platform as supported, unsupported, or unavailable—not assumed.

### UX-6: Secure storage is the default

Default **New** to a protected `.wavefunction` document. Opening or importing `.md` must not modify the source unless the user explicitly saves to it. Choosing **Save/Export as Markdown** must warn that it creates or updates a plaintext copy; the warning must name the destination. The UI must continuously distinguish “encrypted `.wavefunction`” from “plain `.md`” without blocking ordinary Markdown workflows.

## 7. File format and document integrity requirements

### FILE-1: Markdown is the core content representation

The logical text body is Markdown, not an editor-only in-memory format. `.md` is ordinary plaintext Markdown for interoperability; `.wavefunction` stores the same Markdown-based content inside encrypted records. Rich structures not representable in Markdown may use the separately reviewed rich-document model, but must round-trip losslessly or require explicit conversion consent.

### FILE-2: Stable application upgrades and invariant content

A Holonomy application update must never discard, truncate, or silently change saved document text. “Invariant during app updates” means the last user-saved content remains exactly recoverable after a program update; it does not prevent the user from editing and saving new text.

1. Application version and document-format version are separate. An app update alone must not rewrite or migrate any `.wavefunction` file. For a no-edit upgrade/open test, record the source file's cryptographic hash before and after installation, launch, open, close, and recovery scanning; it must be identical.
2. New releases must open all supported older `.wavefunction` versions without changing the source file. A save after an intentional user edit appends new committed content.
3. If a format migration becomes necessary, it is explicit and non-destructive: write a new temporary/destination file, sync it, reopen and authenticate it, compare the recovered Markdown/rich payload with the intended content, and only then offer replacement. Retain the original until user confirmation and successful verification.
4. Never attempt an in-place schema upgrade that can leave the only copy partially migrated. On parse/authentication failure, leave the original bytes untouched and offer recovery/export.
5. Maintain cross-version fixtures and tests that open documents created by each prior release, apply edits, save, close, and reopen under both old and new application versions where supported.
6. Where backup/recovery copies are made, explain their location, encryption/plaintext status, and retention behavior.

### FILE-3: Variable-length `.wavefunction` format

`.wavefunction` is a self-describing, versioned, variable-length encrypted record stream—not a fixed-size 128 MiB image.

- Use a small validated header plus encrypted content records, authenticated manifests/commit records, and a verifiable history/witness chain. Keep the format specification independent from app release numbers.
- Keep each text record bounded (target 16 KiB, maximum 64 KiB plaintext before encryption) so a long document or pasted block never requires whole-document decryption. Record framing and any compression must be versioned and bounded before allocation.
- Append newly changed segments and a new authenticated commit point; do not overwrite previous committed records in place. Opening an earlier valid commit must be a deliberate recovery choice, not silent data loss.
- Append-only history means edited/deleted text may remain in older encrypted records until explicit compaction. Explain this clearly; compaction writes and verifies a new re-keyed file, but cannot erase copies in backups or other storage.
- Give each encrypted record unique nonce material and bind the file identity, format version, record sequence, record type, and length in authenticated metadata. Prove nonce/key separation and tamper handling in tests; do not invent a cipher or authentication construction.
- Detect corruption, reordered records, incomplete commits, and malformed lengths before exposing text. A byte-perfect rollback to an older valid prefix cannot be detected from this file alone without an external trusted monotonic anchor; disclose this residual risk.
- A new or compacted 1 KiB Markdown note should fit in **≤64 KiB** of `.wavefunction` metadata and ciphertext. For larger compacted files, target storage overhead is **≤5% plus 64 KiB** beyond the encrypted content payload; measure this with the actual PQC envelope and witness records.
- A normal save should append only changed encrypted segment(s) and at most **64 KiB** of commit/index metadata; it must not rewrite the whole document. Compaction is a separately measured operation.
- The file grows with content and history. Size and save-growth patterns may reveal approximate document length and edit cadence. Do not claim a variable-length encrypted file hides this metadata.
- Compaction may be offered to reclaim history, but it creates and verifies a new encrypted file with fresh cryptographic state; never compact destructively in place, and clearly explain that external backups may retain old ciphertext.

### FILE-4: Safe save transaction

A save must not report success until the new bytes are safely committed according to the supported platform's durability contract. For `.wavefunction`, stage and sync new encrypted records, then append/sync the authenticated commit marker; recover only the last fully verified commit after interruption. Never stage decrypted document text to disk as part of this save path. For `.md` plaintext export, use a same-directory staged write and atomic replacement where supported; that staging file is plaintext and must use restrictive permissions and explicit cleanup behavior.

- Detect short writes, disk full, permission failures, and replacement failures.
- On failure, keep the old committed document and the user's edited in-memory state; clearly mark it unsaved.
- Preserve relevant file permissions and report metadata that cannot be preserved.
- Detect external modifications before overwriting; offer a safe conflict path rather than silently clobbering newer content.
- Keep power-loss/device-cache claims distinct from software-level atomicity tests.

The platform-specific algorithm and exact durability promise require qualification before release. If a selected Linux portal or Android document provider cannot provide the required write/commit semantics, do not silently downgrade or report durable success; block that save path or offer an explicitly weaker, clearly labeled recovery flow that never overwrites the last verified copy.

### FILE-5: No silent content loss

Release qualification must include round-trip tests covering Unicode, line endings, empty files, very long lines, nested markup, code blocks, tables if supported, links, images if supported, unknown Markdown extensions, and malformed but recoverable input. Test both raw `.md` files and the decrypted payload recovered from `.wavefunction`; compare exact source/content and parsed meaning rather than relying only on the editor rendering its own output.

### FILE-6: Import/export

Importing `.md` creates a protected `.wavefunction` document without modifying the source. Exporting from `.wavefunction` to `.md` creates a separate plaintext copy and must disclose that it removes at-rest confidentiality. Explain whether linked images/assets are copied and validate paths; do not export external resources silently. No plaintext export should claim to be encrypted.

### FILE-7: Passphrase change, recovery, and rekeying

A passphrase change must not merely append a new key capsule while leaving the old capsule usable in the current file. It must create a new `.wavefunction` with a fresh file key/epoch and re-encrypt all retained records, verify that the new passphrase opens the same document/history, verify that the old passphrase no longer opens the new file, and retain the original until the user confirms success. Previously copied backups remain protected only by their old credentials and cannot be remotely revoked.

Recovery keys are not mandatory by default; if added, they must be separately stored by the user, clearly distinguished from a backup, and tested through an actual full restore on a fresh device. Never store a recoverable passphrase or private key in ordinary app preferences.

## 8. Security requirements

### v7 security implementation status

There is no v7 code in this checkout. The only current v7 security work is the **draft requirements in this document**; none of the following controls is implemented or verified in a v7 executable.

| Security area | v7 status today | Evidence required before claiming it |
| --- | --- | --- |
| Threat model | Drafted as PRD requirements only; not yet approved against a specific build | Versioned threat model reviewed against the final app, OSes, and inherited Quiet MD code. |
| Linux process sandbox | Not implemented | Real GPUI workload syscall census, explicit-file-capability design, seccomp/network policy, forbidden-file tests, and fail-closed startup test. |
| Android isolation | Not implemented | Rust/GPUI Android build, manifest review, SAF permission tests, no-`INTERNET` verification, and device-level security tests. |
| No network / no AI-agent paths | Not implemented | Dependency/source audit plus runtime denial tests on Linux and manifest/dependency checks on Android; prove no sync, telemetry, updater, font, or agent clients. |
| PQC key envelope and release signatures | Not implemented | Independently reviewed standard PQC envelope for `.wavefunction` and PQ-signed offline release packages; no custom cryptographic protocol. |
| Argon2id/passphrase handling | Not implemented | Calibrated, bounded KDF parameters, secure entry lifecycle, and malformed-header/low-memory tests. |
| Randomness, nonce and key epochs | Not implemented | Prove no key/nonce reuse across crashes, copies, rollback, passphrase change, and compaction. |
| `.wavefunction` confidentiality | Not implemented | Variable-length authenticated encrypted records, corruption/rollback disclosure, and recovery tests; `.md`/XML exports remain plaintext. |
| Bounded in-memory plaintext | Not implemented | Allocation/source inventory, large-document tests, renderer/GPUI memory accounting, and measured residency gate. |
| Clipboard, temporary files, crash/suspend handling | Not implemented | Platform-specific lifecycle tests and a documented inventory of egress and recovery files. |
| Security status panel | Not implemented | Tests prove each displayed state comes from a live platform capability, not a hard-coded label. |
| Rich-document parser hardening | Not implemented | Fuzzing and adversarial tests for the pinned XML parser and resource loading. |
| GPUI/rendering exposure | Not reviewed for v7 | Identify plaintext paths into GPU/compositor/IME/accessibility surfaces; document what the OS can observe. |

### SEC-1: Threat model first

Before implementation claims are made, maintain a versioned threat model covering at least:

- malicious or compromised document content;
- theft or copying of the encrypted `.wavefunction` file, offline passphrase guessing, and file tampering/rollback;
- a bug or compromise in the editor process;
- unrelated user files and local network services;
- local AI agents, CLI helpers, plugins, and other IPC clients attempting to read or modify documents;
- plaintext while editing, in temporary files, clipboard, swap, crash reports, and backups;
- local malware, compromised kernel/administrator, physical observer, and lost device.

For each adversary, state what is in scope, what protection is attempted, what test demonstrates it, and what remains unprotected.

### SEC-2: H1-inspired least-privilege process on Linux and Android

The protected editing session should acquire only the resources it needs and reduce its capabilities before opening untrusted document content. Apply the H1 principle—explicitly acquire capabilities, then restrict the process—but implement and qualify it separately per OS. v7 does **not** copy H1's bare-silicon/no-compositor display architecture: GPUI requires the platform's window/display stack, which can observe rendered pixels and must be treated as part of the trusted computing base.

**Linux desktop:** investigate H1's staged boot model:

1. Establish resource limits and disable core dumps where supported.
2. Obtain explicit handles to the active document, required directories, display/input, and narrowly scoped save/recovery resources.
3. Lock or otherwise reduce exposure of sensitive resident pages where permitted, and mark secret-bearing pages non-dumpable where available.
4. Drop unnecessary privileges and isolate networking.
5. Install a seccomp allowlist derived from observed system calls for the real release workload.
6. Fail closed when required sandbox steps fail, or clearly enter a separately named reduced-protection mode.

**Android:** use the Android application sandbox, least-privilege manifest permissions, and Storage Access Framework document grants for user-selected files. Do not request broad storage access merely to simplify implementation. Scope the process and document URI permissions to the user's explicit choices, and disclose Android-specific gaps. Android's Linux kernel does not make the desktop H1 seccomp setup automatically portable or sufficient.

**Critical adaptation for both platforms:** a normal editor must open and save user-selected paths. H1's no-`openat` design cannot be copied blindly. Specify how file selection and save-as work after the editing process is restricted—e.g. a narrowly scoped Linux portal/broker that supplies one already-open file descriptor per explicit user action, and SAF-granted document handles on Android. The broker must not expose a general “open this arbitrary path” RPC, must ignore document-supplied path requests, and must use safe create/replace flags against symlink/race attacks. Keep the renderer/editor from regaining general path-opening calls after sealing. Do not quietly restore unrestricted filesystem or network access.

### SEC-3: No network capability in v7

v7 is intentionally offline to reduce remote attack surface and prevent network-based exfiltration or remote-feature paths from reaching documents. This is a product constraint, not a default toggle.

- No app network features or runtime network clients: no cloud sync, sign-in, analytics/telemetry, auto-update checks, remote fonts, remote images, web previews, agent endpoints, or AI services.
- The released app must not create outbound or listening network connections. On Linux, isolate the process network namespace where feasible and deny Internet-domain sockets (`AF_INET`/`AF_INET6`) in the measured sandbox policy while permitting only audited local Unix-domain sockets needed for display or a file broker. On Android, the final manifest must not declare `INTERNET`; remove or patch any inherited dependency that requests it.
- Audit transitive dependencies and GPUI/platform backends for network paths; hiding buttons or leaving dormant clients in the binary is not sufficient evidence of being offline.
- Offline update/install is handled by an external package/release process, not by an updater inside the app. Verify package provenance and integrity without adding an in-app network client.
- Local IPC is also a boundary: no AI-agent/CLI control socket or general command server. Allow only the narrowly scoped OS document-picker/file-broker and UI/display mechanisms required to function, and document their protocol and permissions.

This does **not** prevent another app running as the same user from reading ordinary plaintext `.md` files. The offline policy constrains Holonomy; it is not a system-wide firewall.

### SEC-4: Differentiate encrypted storage from plaintext exports

The `.wavefunction` file is intended to be encrypted at rest; `.md` and standalone rich-document exports are plaintext. Explain this at file creation, export, and recovery. Process sandboxing does not protect a plaintext export from a separate program or person who can open it. A backup of `.wavefunction` remains encrypted, but an old copied backup cannot be remotely revoked and a valid older copy may be rolled back. The app may recommend full-disk encryption as defense in depth, not as a substitute for `.wavefunction` encryption.

### SEC-5: Bounded plaintext residency

Adopt v6's structural lesson: do not keep or create a full-document plaintext copy merely to render, search, or edit. A scalable architecture should load/decode bounded regions and retain plaintext only for active editing context, visible pages, and explicitly bounded indexes.

- For a 30M-word document, the target active text window is **≤64 KiB**, and the hard budget for all v7-owned plaintext document-text copies (editor model, parser, search, undo staging, and GPUI text inputs that v7 controls) is **≤80 KiB**, independent of total document length. This aims to reduce v6's published 8 MiB ceiling by at least 100×. Do not exclude a plaintext copy just because it is in a rendering crate; inventory it.
- Pixel/GPU/compositor surfaces, OS caches, stacks, and dependency-internal temporaries are separate exposure categories: measure and report them rather than counting them as zero. If GPUI's own text cache makes the 80 KiB budget impossible, this target fails and the design must be revised or the claimed reduction narrowed explicitly.
- Documented search must stream or incrementally visit bounded regions; no concatenation of the entire file into a plaintext string. Long lines and large pastes must be processed in bounded slices too.
- Evicted owned buffers should be overwritten before release where safe and practical. Do not claim that this erases copies in dependencies, registers, GPU memory, swap, filesystem cache, or storage media.
- A complete source-level memory inventory and same-hardware comparison with v6 and the pinned Quiet MD baseline are required before claiming the reduction.

This target is for **RAM exposure only**. The on-disk `.wavefunction` is encrypted; an exported `.md` or standalone rich-document file is plaintext.

### SEC-6: Clipboard, temporary data, and crash handling

- Clipboard copy is an explicit plaintext egress action. Clear data Holonomy owns on blur/exit where supported and accurately report when the OS or another process controls clipboard history.
- Do not create plaintext thumbnails, preview indexes, logs, or crash reports containing document contents. A same-directory plaintext staging file may exist only for an explicitly requested `.md` export; create it with restrictive permissions, disclose recovery behavior, and remove it on failure where possible. The `.wavefunction` save path must never stage decrypted text to disk. Do not claim secure erasure from flash storage.
- Disable core dumps where supported; distinguish failure to disable them from success.
- On suspend, lock, close, and emergency-lock events, clear transient UI/input buffers and release document residency according to a reviewed lifecycle. Do not claim a verified wipe until all paths are measured and adversarially tested.

### SEC-7: Security capability reporting

A security panel or equivalent must show what is active on the current session: sandbox status, network isolation, core-dump setting, memory-locking capability, clipboard/capture limitations, and any degraded mode. “Protected” must not be a single vague green indicator that hides platform-specific gaps.

### SEC-8: Known weaknesses are part of release notes

Publish the threat model and residual limitations. In particular, make clear that a local administrator/kernel attacker, physical camera, screen capture where unsupported, plaintext file access, storage backups, and unverified wipe paths may defeat confidentiality.

### SEC-9: Treat rich documents as hostile input

The inherited XML/rich-document parser must be reviewed as an attack surface. Disable external entities, DTD resolution, scripts, automatic network fetches, arbitrary local-resource resolution, and SVG content (including embedded SVG). Bound nesting, node count, image dimensions, and total decoded resources; reject or safely display malformed input. Add adversarial parser tests and fuzzing before rich documents are enabled in the protected build.

### SEC-10: GPUI, rendering, and Rust are not security boundaries

GPUI and the OS display stack necessarily receive the visible page. Treat renderer caches, GPU memory, compositor buffers, accessibility/IME pathways, and screenshots as possible plaintext copies. Do not claim screen-capture prevention unless a platform-specific mechanism is implemented and independently tested. “Written in Rust” reduces some memory-safety bug classes but does not prove the application secure; review `unsafe`, FFI/JNI, parser logic, dependency code, races, and capability boundaries. Rust-only code is a language constraint, not a security certification.

### SEC-11: Post-quantum cryptography is mandatory

PQC is a mandatory v7 requirement for cryptographic protection. Any v7 feature that claims confidentiality, key encapsulation, or authenticity must use reviewed post-quantum constructions; do not invent a cipher, KEM, signature scheme, key schedule, or hybrid protocol. The v5/v6 use of ML-KEM-1024 is prior art, not automatic approval for a new v7 protocol. For `.wavefunction`, a KEM would wrap a random file key; an approved authenticated-encryption algorithm would encrypt the content; a KEM does not directly encrypt the document. For signed release packages, use a reviewed post-quantum signature process. Symmetric key sizes and algorithms must be chosen for the intended post-quantum security margin.

The `.wavefunction` file is now the planned encrypted object; ordinary `.md` and standalone rich-document exports remain plaintext and cannot be protected by app-level encryption while retaining normal readability. PQC is mandatory for the `.wavefunction` key envelope and for release authenticity. The exact standardized algorithms, hybrid composition, key recovery, and protocol require a dedicated design and independent cryptographic review before implementation. A KEM wraps a random file key; authenticated symmetric encryption protects the records; a post-quantum signature can authenticate offline release packages. These are different cryptographic jobs.

Before implementation, specify the protected asset, attacker, key ownership/recovery, algorithm roles (KEM versus signature versus symmetric encryption), format versioning, downgrade/migration behavior, independent review, and known limits. Do not reuse v5/v6 custom protocol code without review.

### SEC-12: Argon2id and passphrase handling

Use Argon2id as the passphrase-based key derivation function for `.wavefunction`, with a fresh cryptographic salt per container and a versioned, documented parameter profile. The starting security floor is H1's measured profile of **128 MiB, t=2, p=2**, subject to independent cryptographic review; tuning upward is allowed, but lowering the memory/time floor requires explicit review and must never happen silently to accommodate a weak device. Calibrate memory/time on both target classes (Linux desktop and Android), specify the minimum supported device RAM, and report unlock cost. Explain that Argon2id raises the cost of offline guessing but cannot make a weak passphrase strong or stop unlimited offline guesses.

- The stored KDF profile is untrusted input until authenticated. Apply strict minimum/maximum bounds before allocating memory or doing expensive work, so a malicious file cannot request unbounded RAM/time.
- Version passphrase normalization/encoding rules; never change them silently across app updates. Avoid secrets in command-line arguments, logs, crash reports, clipboard, or persistent preferences.
- Keep passphrase-derived keys in the smallest practical lifetime and zeroize owned buffers on all exits; treat OS locking and zeroization as best-effort, not proof that every copy disappeared.
- Use the reviewed PQC key envelope to protect a random document key, then use reviewed authenticated encryption for each record. Do not improvise a key schedule; document domain separation, key rotation, nonce generation, and recovery behavior.
- H1's custom VDF is not inherited by default. It may be considered only if a separate threat analysis proves a benefit beyond a well-calibrated Argon2id and the construction receives independent review.

### SEC-13: Randomness, nonce uniqueness, and key epochs

All salts, file IDs, KEM key material, recovery material, and nonce material must come from the platform CSPRNG through a reviewed Rust interface; never use timestamps, process IDs, ordinary PRNGs, or document content as entropy. Obtain any required randomness capability before the Linux sandbox is sealed.

- Define nonce generation and key epochs in the reviewed `.wavefunction` format. The same AEAD key/nonce pair must never encrypt two different records—even after a crash, retry, file copy, rollback, restore, or compaction. Because file copies can fork and reuse sequence state, do not rely on a copied monotonic counter alone for uniqueness; use a reviewed construction with adequate CSPRNG-derived nonce entropy or force a fresh key epoch before divergent writes.
- Give each record a monotonic sequence within its authenticated commit and bind it to the key epoch as authenticated metadata. A sequence alone is not a nonce unless the full nonce construction and uniqueness proof are independently reviewed.
- Compaction and cryptographic key rotation create fresh keys/nonces and a new authenticated file identity; never reuse old key/nonce state.
- Test interruption/recovery, duplicated file copies, resumed saves, and compaction for nonce/key reuse. A successful ordinary encrypt/decrypt test is not enough.

### SEC-14: Post-quantum release authenticity and supply chain

Offline distribution still needs authenticity. Sign each release package and its manifest with a reviewed post-quantum signature scheme; keep signing keys offline and separately protected. The app or install workflow must verify the signed package before installation using a pinned trust anchor, without contacting a server.

Document key rotation, compromise response, cross-signing of new trust anchors, and recovery if a signing key is lost. Produce a locked dependency inventory/SBOM and a reproducible-build or independently reproducible verification procedure. A signature proves that the package matches a trusted signing key; it does not prove the source is safe or the build is bug-free. Do not claim supply-chain security from signing alone.

## 9. Performance and scale requirements

These are **proposed qualification targets**, not claims about current code. Hardware reference profiles must be selected before gates can be considered release evidence.

### PERF-0: Paired baselines and honest “orders of magnitude” claims

Pin one Quiet MD commit and benchmark it unmodified beside the v7 fork on the exact same Linux desktop, using identical document fixtures, display scale, window size, and input/scroll scripts. Run that upstream revision on Android only if it builds and runs there; otherwise freeze an Android-specific reference workload and acceptance thresholds before implementation, and make no upstream parity claim on Android. Also run the v6 residency gate on a common Linux host where it builds. Record raw traces and p50/p95/p99 for each run, including cold-open, unlock/KDF, typing, scroll, idle CPU, RSS, app-owned plaintext bytes, disk bytes, I/O per save, and binary/package size.

- An “order of magnitude” means a measured **≥10×** improvement in a named metric; “two orders” means **≥100×**. Never transfer a result from memory to speed or from one platform to another.
- v7's explicit 100× target is the SEC-5 owned-plaintext budget versus v6's published 8 MiB ceiling (80 KiB maximum vs 8 MiB). It is not a claim of 100× lower total RSS.
- v7's explicit ~2,000× target is only the initial/compacted tiny-file footprint versus H1's fixed 128 MiB container; it does not claim to beat v6's variable-length file size.
- Quiet MD is already designed to be fast. The v7 target is to preserve its interaction quality within the latency budget below, not assert a 10× speedup without evidence.
- If apples-to-apples measurements do not show the planned ratios, state the actual ratio and do not use “orders of magnitude” in product claims.

### PERF-1: Large-document test corpus

Create reproducible generated Markdown documents at 100k, 1M, and 30M words, plus real-world documents with long lines, heavy formatting, and many headings. Test both plaintext `.md` inputs and equivalent encrypted `.wavefunction` fixtures, including edits, cold open, reopen, search, compaction, and crash recovery. Include memory and I/O measurements in test output. Do not put generated large files in Git unless existing project policy explicitly allows it.

### PERF-2: Scroll smoothness

On a named reference Linux desktop and a named reference Android phone, each at 60 Hz, with a 1M-word encrypted document:

- p95 frame time while scrolling: **≤16.7 ms**;
- p99 frame time: **≤25 ms**, with fewer than 0.1% of frames above 33.3 ms;
- no main-thread pause above **50 ms** during the scripted scroll workload;
- On Linux, p95 and p99 must be no more than **10% slower than the pinned Quiet MD baseline** under the same conditions. Apply this Android comparison only if the pinned upstream runs on the same device; otherwise use the Android-specific thresholds frozen before implementation;
- scrolling from the beginning to a distant position must not synchronously parse, decrypt, or lay out the whole document.

For a 30M-word test, preserve the SEC-5 plaintext budget and remain usable. Measure the frame-time distribution; do not exempt encryption or large document sizes from reporting. Attribute missed frames to parse, layout, crypto, I/O, paint, or compositor work.

### PERF-3: Typing responsiveness

For the same 1M-word test on both named reference devices, p99 keystroke-to-visible-caret/text update should be **≤16.7 ms**. On Linux it must also be no more than **10% slower than the pinned Quiet MD baseline**. Apply that Android comparison only if the pinned upstream runs on the same device; otherwise use the Android-specific thresholds frozen before implementation. This includes edit, incremental parse/layout, and paint scheduling, but excludes OS display scanout. Report p50/p95/p99, allocations per keystroke, and bytes re-encrypted per save rather than only averages.

### PERF-4: Idle behavior

When no document or UI state changes, the editor should perform no continuous text layout, search scan, repaint loop, background decryption, or network work. Any timer must have a user-visible purpose and measured cost.

### PERF-5: Memory and I/O growth

Document plaintext buffers must respect SEC-5. Indexes and syntax/layout metadata may scale according to an explicit budget, but must not contain hidden full-text copies. Measure total process RSS separately from owned plaintext, Argon2id unlock peak, and GPU/compositor allocations. For normal saves, measure bytes written against changed payload and verify the FILE-3 append-only budget. A bounded plaintext buffer is not a total-RSS or confidentiality guarantee.

### PERF-6: Small-file footprint

A new/compacted 1 KiB note's `.wavefunction` should be **≤64 KiB**, including the PQC envelope, KDF metadata, and initial authenticated witness. This is a design gate: if the vetted cryptographic protocol cannot fit, report the actual overhead and revisit the ~2,000× target rather than weakening cryptography.

## 10. Architecture principles

1. **Separate editor core from shell/platform code.** The text model, Markdown parsing, formatting, undo, search, layout, and rendering should be testable without a live desktop session.
2. **One source of geometry.** Paint, caret placement, hit-testing, selection, and scrolling consume the same layout results.
3. **Incremental document processing.** Represent source in bounded pieces; edits invalidate only affected parse/layout ranges where possible.
4. **Constrain plaintext flow.** Avoid duplicate document strings and keep indexes free of content unless a bounded design explicitly requires it.
5. **Keep storage honest.** Markdown is the core text representation; `.wavefunction` is the encrypted persistent representation; `.md` is a deliberate plaintext interchange/export. Any cache is disposable and may never become the only recoverable copy.
6. **Capability-based file access.** Pass the editor explicit file handles and narrow save capabilities rather than granting broad path access wherever feasible.
7. **Fork, then audit the inherited surface.** Pin a specific Quiet MD revision and retain its required notices. Do not assume inherited code is safe or compatible with the threat model. Remove cloud sync, sign-in, telemetry, update/font downloads, agent access, and every other network path from v7; no hidden or dormant network clients may remain in the protected release.
8. **Known dependencies, no cryptographic invention.** Implement required PQC and authenticated encryption only with established, reviewed primitives and a reviewed protocol. Do not build custom ciphers, custom pseudo-random permutations, VDF schemes, one-time pads, anti-debug key derivation, or deniability mechanisms for v7.
9. **Rust product code, explicit OS seams.** Keep UI and application logic in Rust/GPUI on both targets. Put OS-specific APIs behind small Rust modules/crates; isolate and audit `unsafe`/FFI/JNI. Do not add a Kotlin, Java, Swift, or C++ application layer. Declarative manifests/resources and generated platform packaging files are allowed only as build/runtime metadata and are not a second implementation.
10. **Gates before claims.** Keep vision, implementation, and measured/qualified status distinct.

## 11. Lessons carried forward

### From H1 (primary source)

- **Process sealing:** open required resources first, then reduce privileges and restrict system calls; do not let ordinary document handling regain arbitrary file or network access after sealing.
- **Small, explicit security boundary:** make the jail and sensitive-buffer code easy to inspect and test; keep dependency scope deliberate.
- **Pre-opened resources and least privilege:** favor explicit descriptors/capabilities over ambient path access.
- **Resource budgets and real gates:** measure binary size, memory, timings, and syscall needs; do not convert estimates into promises.
- **Security as construction, not a dialog box:** protections should be in the boot sequence and architecture, not just preferences.

### H1 mistakes and corrections informed by v5.1.0 and v6

- **Do not claim the desktop UI is as isolated as a separate sealed build.** v7 should have one clearly defined protected release path; any development or fallback path must announce its weaker posture.
- **Do not make a fragile format migration the moment where the user's writing can vanish.** v7 will have a versioned encrypted `.wavefunction` file, but app upgrades must not rewrite it; any required format migration is explicit, transactional, verifies the recovered text, and preserves the original. `.md` remains an explicit plaintext escape/interchange format.
- **Do not treat “random-looking” bytes or statistical tests as a proof of confidentiality.** Tests can catch regressions; they do not prove security.
- **Do not claim perfect memory wiping.** v5 and v6 make clear that live-process concurrency, dependencies, allocator copies, registers, stacks, OS caches, GPU surfaces, and hardware complicate erasure. Minimize plaintext first and state exactly what was tested.
- **Do not require an unreviewed USB pad, custom Feistel mapping, duress/decoy scheme, or custom cryptography.** These introduce hard-to-verify failure modes and are not needed for ordinary Markdown files.
- **Do not build an editor that only looks right.** v6's lesson is that style similarity is not behavioral parity, and a rich model is not useful if the frontend paints or edits it as plain text.
- **Do not process the whole document on every key or scroll.** Reuse v6's viewport-bounded residency, incremental text operations, and shared geometry ideas, but measure real GUI performance.
- **Do not lose data on software updates.** Preserve plain source, avoid destructive migrations, and test old document fixtures against every release.
- **Do not call a test prototype a product guarantee.** Keep `gated` evidence separate from `spec` work and from untested aspirations.

## 12. Quality and release gates

No security or performance claim becomes a release claim solely because a unit test passes. Each gate has a written procedure, fixed inputs, target platform, expected output, and limitations.

### Required gate categories

- **Document integrity:** old Markdown, rich-document, and `.wavefunction` corpora open/save without loss; tamper/truncation/reordering tests; failure injection around every encrypted commit/save stage; passphrase-change/rekey tests; external edit conflict cases.
- **Performance:** generated large files; frame-time distributions during scroll and typing; idle CPU and repaint; memory and plaintext-buffer inventory.
- **Sandbox/offline:** syscall census for the real release workload; forbidden file and Internet-socket tests; file-broker confused-deputy/path traversal tests; Android manifest inspection proving no `INTERNET` permission; startup failure tests; and verification that no AI-agent, telemetry, updater, or cloud IPC/client path remains in the protected build.
- **Platform security:** core-dump behavior, memory-lock reporting, clipboard/capture behavior, suspend/resume and lock lifecycle on each supported OS.
- **UX parity:** feature/action checklist against Quiet MD, screenshots/recordings at standard and high DPI, keyboard navigation, IME, and accessibility checks.
- **Release compatibility:** install/update test from each supported prior release, existing `.md`, rich-document, and `.wavefunction` corpora preserved byte-for-byte where no edit is requested, and verified open/save after update; migrations use a verified copy and preserve the original.
- **Dependency/build review:** locked Rust builds, dependency inventory, license review, and assurance that debug-only/unsealed dependencies do not silently enter a claimed protected release; inspect the final binary/manifest for network capability and all assets/dependencies for SVG processing or runtime font downloads.
- **PQC/key lifecycle:** verify standard algorithms and key roles for `.wavefunction` and offline release/package signatures, versioned wire formats, known-answer/interoperability tests, malformed KDF profiles, nonce uniqueness across crashes/copies/rekey, and independent cryptographic review. Test signature verification without network access.

### Release rule

The app may ship as an **experimental editor** before every aspirational target is met, but must label the unmet items and avoid security guarantees they do not support. A production security claim requires independent review of the threat model, sandbox, plaintext lifecycle, save durability, and supported platform builds.

## 13. Success measures

A v7 release candidate is successful when:

- A user can perform the core Quiet MD-like writing workflows with equivalent or better behavior, not merely similar appearance.
- Markdown and supported rich-document content round-trip in their respective logical formats without silent loss.
- New documents default to encrypted `.wavefunction`; `.md` remains an explicit, clearly disclosed plaintext mode/export.
- `.wavefunction` is variable-length, encrypted with a reviewed PQC-backed key envelope, and detects record tampering; `.md` exports are explicitly identified as plaintext.
- Paired tests demonstrate the SEC-5 100× owned-plaintext target versus the v6 published ceiling and the PERF-6 small-file target versus H1's fixed-size container, or report that these targets were not achieved.
- A 1M-word protected document scrolls and accepts edits within measured targets on named reference hardware.
- The editor demonstrates bounded document plaintext buffers and no whole-document copy in its primary edit/search/paint paths.
- The protected session demonstrably cannot access unrelated files or the network beyond its explicit capabilities on the qualified platform.
- It clearly tells users `.md` and standalone rich-document exports are plaintext; `.wavefunction` is encrypted but does not by itself prevent rollback to an older valid copy.
- App updates preserve every previously saved text byte/meaning unless the user edits it; format migrations are explicit, verified, and non-destructive.
- Every published claim is traceable to a gate and includes its platform and residual risks.

## 14. Proposed delivery phases

### Phase 0 — Fork, qualification, and threat-model decisions

Fork Quiet MD at a pinned upstream commit, retain MIT and third-party notices, and document the fork delta. Audit its dependency and feature graph, especially networking, telemetry, updates, font downloads, agent access, local storage, and rich-document parsing. Prove the inherited editor/GPUI stack can build and run on Linux and Android before assuming desktop behavior transfers. Specify the Markdown payload, variable-length `.wavefunction` record format, Argon2id parameters, PQC envelope/signatures, key recovery, rollback limits, and update-invariance tests with independent cryptographic review. Define the Linux file broker, Android SAF flow, and reference devices before implementing.

### Phase 1 — Forked editor and document contract

Build and qualify the forked Quiet MD editor on Linux and Android. Keep its writing behavior; remove every network and agent path. Verify plaintext `.md` import/export, rich editing, and variable-length encrypted `.wavefunction` create/unlock/edit/save/reopen on both platforms. Establish content-preservation fixtures across application upgrades, authenticated-record tests, and crash-safe commit behavior before adding more features.

### Phase 2 — Large-document engine

Introduce bounded document residency, incremental parsing/layout, stable scrolling, and shared paint/hit-test geometry. Pass large-file performance and memory gates before adding feature breadth.

### Phase 3 — Protected process on first target platform

Implement H1-inspired boot/seal sequence, explicit file capabilities, privilege drop, network denial, syscall allowlist, dump protection, and a truthful security panel. Run real-editor syscall census and hostile-file tests.

### Phase 4 — Linux/Android qualification and hardening

Run full save crash/fault tests, portability and accessibility checks, high-DPI and mobile visual review, dependency review, and independent security review. Publish separate Linux and Android protection matrices; do not infer Android's security posture from Linux results or vice versa.

## 15. Open decisions for the user

The following directions are settled for this draft: fork Quiet MD; use GPUI; write product/UI logic in Rust; target Linux and Android; follow Quiet MD's editing behavior; use Markdown as the core text representation; use variable-length encrypted `.wavefunction` as protected storage; keep `.md` as plaintext interchange; require PQC; prohibit SVG; bundle offline fonts; and ship no network, cloud, telemetry, or AI-agent integration. The proposed secure-first default is **New document → `.wavefunction`**, with `.md` a deliberate plaintext choice/import/export. The remaining details below should be confirmed before implementing the dependent product, storage, or security features. Existing v7 work is limited to the feasibility spikes recorded in `BUILD-PLAN.md` and does not settle these choices:

1. **Upgrade invariance:** I interpret “keep the text inside `.wavefunction` invariant during updates” to mean an app update must leave all previously saved content exactly recoverable and must never rewrite or migrate a document without an explicit, verified, non-destructive operation. Is that what you mean?
2. **Rich-document payload:** The draft proposes adopting Quiet MD's `.xml` rich-document model and encrypting that payload inside `.wavefunction`, while keeping `.md` for Markdown documents and exports. Confirm this model after schema/security review.
3. **PQC protocol and recovery:** The requirement is fixed; the exact reviewed KEM/signature and envelope protocol must be designed and independently checked. Should unlock require only a passphrase, or should users also be able to set a separate recovery key?
4. **Android scope:** Does “Android” mean full rich-document feature parity at v7 launch, or a smaller, explicitly supported writing feature set first? GPUI/Quiet MD Android support needs separate build and security qualification.
5. **Reference hardware:** Which Linux computer and Android phone/tablet should define official smooth-scrolling, Argon2id unlock-time, and memory gates?
6. **File-access experience:** Is it acceptable that Linux uses a portal/brokered picker and Android uses Android's Storage Access Framework, rather than giving the editor unrestricted access to every path?

## 16. Source material

- H1: `holonomy-old/README.md`, `holonomy-old/PROJECT.md`, and `holonomy-old/crates/holonomy-jail/`.
- v5.1.0: `holonomy-v5-1-0/README.md`, `holonomy-v5-1-0/docs/PRD-v5.1.0.md`, and its audit documents.
- v6: `holonomy-v6/VISION.md`, `holonomy-v6/docs/THREAT-MODEL.md`, `holonomy-v6/docs/GATES.md`, and `holonomy-v6/docs/QUIET-MD-UI-MIGRATION.md`.
- Quiet MD: `https://github.com/s1dashu/quiet-md` and its `README.md` / `LICENSE`. The current README describes Rust + GPUI, `.md` Markdown notes, separate `.xml` Feishu/Lark DocxXML rich documents, and lists macOS/Windows/Linux. Its license is MIT (retain required notices). Recent Android build activity is not by itself evidence of a supported, release-qualified Android app; qualify that target separately before committing to feature parity.

## 17. End-to-end security review: known weak points and closure gates

This is the current red-team review of the design. A requirement written here is not a closed finding; the evidence column describes what must happen before the risk can be called mitigated.

| Failure path / weak point | Design correction in this PRD | What remains to prove |
| --- | --- | --- |
| A copied encrypted file can be guessed offline if the passphrase is weak | Argon2id with an explicit floor, bounded untrusted KDF parameters, and clear passphrase/recovery design | Measure unlock memory/time on low-end supported hardware; independent review the key envelope; test malformed-profile DoS. |
| PQC is named but the envelope could be cryptographically pointless or non-standard | Require a reviewed PQC KEM/key envelope, separate AEAD role, post-quantum package signatures, and no custom protocol | Crypto expert must define key ownership/recovery and show exactly which attacker the PQ component defeats. Do not ship on the word “PQC” alone. |
| Save-after-crash can produce a partial append or reuse nonce/key state | Append authenticated records then a durable commit; separate key epochs; require unique nonce generation across crash/rollback/compaction | Fault-inject every write/sync boundary on ext4 and Android filesystems; test duplicated copies, resume, compaction, and power-cut devices. |
| A valid old `.wavefunction` prefix may be replayed as a rollback | State that standalone files cannot prove freshness; offer a deliberate restore path, not silent rollback | Decide whether to add an optional hardware-backed/user-held latest-witness anchor. Without it, never claim anti-rollback protection. |
| Append-only history keeps deleted text recoverable from old encrypted records | Explain retention; rekeyed compaction creates a separate verified file | Test that compacted output contains no old records/key capsules; disclose that external backups remain. |
| A file picker or local broker can undo the H1 sandbox | One-document capability grants, user-gesture-only broker, no generic path RPC, no document-controlled file opens | Red-team symlinks, path traversal, forged IPC, confused-deputy requests, and concurrent file replacement on both targets. |
| “No network” may still leave Unix sockets, hidden SDK clients, or Android permissions | Deny Internet sockets/permission; remove dormant network/agent code and inspect final artifacts | Test network denial on the final Linux binary and inspect Android manifest/transitive components; enumerate permitted AF_UNIX endpoints. |
| GPUI, IME, GPU, accessibility, and compositor can copy visible text | Treat them as trusted/observable surfaces; inventory and report separately from the 80 KiB source-text budget | Trace real rendered text on both platforms; test clipboard, screenshot/capture, suspend, and IME behavior; make no invisible-screen claim. |
| 80 KiB plaintext budget may be impossible with GPUI caches, undo, long lines, or rich-text parsing | Bound records and the Secure Scroll Lease; stream long lines/search; count all v7-owned copies | Instrument allocations and inspect dependency internals; if target fails, redesign or publish a lower, precisely scoped claim—never exclude inconvenient copies. |
| Quiet MD's `.xml` format may contain external resources, embedded SVG, complex parser inputs, or network-triggering references | Reject SVG/scripts/external entities/resources; cap parser nodes, nesting, dimensions, and decoded bytes | Pin the parser/schema; fuzz it; verify asset and dependency graph contains no SVG renderer or network fetch path. |
| App updates can alter schema, key layout, passphrase mapping, or saved text | Separate app/file versions; no implicit rewrite; copy-on-write migrations with content comparison and original retention | Cross-version tests for every released file version and actual upgrade/downgrade drills; verify text and formatting after reopen. |
| “Rust-only” or “offline” is mistaken for “secure” | Explicit `unsafe`/FFI review, dependency review, status reporting, and threat-model limits | Independent code audit, reproducible/locked builds, PQ-signed release packages, and per-platform release qualification. |

### Current overall finding

The design now has plausible mechanisms for confidentiality at rest (`.wavefunction`), reduced live exposure (bounded plaintext), process containment (Linux/Android), integrity/recovery (authenticated commits), and remote attack-surface reduction (offline build). It still **fails as a proven secure product today** because there is no v7 code, no cryptographic protocol review, no Linux/Android sandbox evidence, no GPUI plaintext inventory, no crash/power-loss qualification, and no rollback anchor. v7 must not be called production-secure until those gates close.
