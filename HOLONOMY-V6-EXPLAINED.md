# Holonomy v6 — explained

> **In one sentence:** v6 changes the main security question from “how do we wipe a whole decrypted document?” to “how do we avoid decrypting most of it at all?” It stores a document as authenticated, append-only encrypted segments and aims to keep only the pages near the screen in plaintext.
>
> **Status:** This is the active, unified workspace in `holonomy-v6/`, and it has a usable experimental editor path. It is **not production-ready**. Its own gate ledger marks only 4 of 10 laws as `gated`; the rest remain `spec`, meaning required evidence or implementation is still owed.

## The idea without the jargon

A conventional editor often decrypts the entire file into a large text buffer so it can search, edit, and display it. If that process is compromised, an attacker may be able to read a lot of the document at once.

v6 instead treats the file as a history of small sealed pieces. It aims to open only the pieces close to the visible page, then discard and scrub pieces that move out of that neighborhood. The architecture's guiding rule is:

> **Never decrypt more than you look at.**

This is a structural change, not just a “wipe faster” setting. A shorter amount of plaintext to wipe is easier to manage, although it does not eliminate every way plaintext can leak.

## The security design

### 1. A passphrase-based hybrid cryptographic envelope

The passphrase is normalized and processed with Argon2id, a memory-hard password derivation function. The resulting key material opens a capsule containing an ML-KEM-1024 and X25519 hybrid key exchange. Domain-separated keys then encrypt document segments with XChaCha20-Poly1305, which detects tampering as well as hiding content.

The hybrid is intended to combine post-quantum and classical protection. The primitives are established choices; their combination and the file protocol still need careful review. “Uses a post-quantum KEM” is not the same as “the whole application is proven quantum-safe.” Unlike v5, USB pad material is not mandatory: the v6 vision is one passphrase and one portable file.

### 2. Append-only history with authenticated witnesses

The `.wavefunction` format stores sealed text segments and appends witness records that link save points into a history (the “world-line”). A witness is like a tamper-evident bookmark: it binds a committed state to prior history. Each segment is authenticated with associated data that ties it to the file identity, sequence number, and record type.

This can detect changed, reordered, or malformed records and supports a durable edit history without rewriting the entire document each time. It does **not** prove that the file is the newest version. A byte-for-byte older valid prefix is still internally consistent; if someone replaces a recent copy with an old complete copy, a file alone has no outside clock or trusted counter to identify the rollback.

Deleting text also needs care: older ciphertext can remain in the append-only file and backups until explicit compaction rewrites the active document into a newly keyed file. Cloud backup providers may keep their own old copies.

### 3. Viewport-bounded plaintext (the main innovation)

The text engine uses a persistent tree of sealed segment descriptors (the Spine) and a bounded resident set. The intent is that opening a huge document reads its structure but decrypts only a small neighborhood around the current view. The current documented hard cap is 8 MiB for resident plaintext, independent of whether the document is short or contains tens of millions of words; the target is smaller. As pages leave the neighborhood, their buffers are zeroized before release.

Search is designed to process bounded pieces rather than concatenate the whole document. The typing path also has a zero-allocation gate. The novelty is primarily the **data and memory architecture**: large-document scale and reduced plaintext exposure are meant to come from the same segmentation scheme.

This reduces exposure; it does not make live text invisible. The visible page reaches the renderer, GPU/compositor, and display. Which segment is read during scrolling can reveal reading patterns to someone who can observe file I/O. Third-party libraries may make internal temporary copies that the application cannot prove were erased.

### 4. Secrets, wipe handling, and truthful status

The `holonomy-seal` crate owns key material behind capability boundaries. Key cells attempt OS memory locking, and the security panel is meant to report the protection level actually obtained, not a stronger wish. Project-owned registered buffers have wipe and canary-testing mechanisms; canaries are test bytes used to check whether a scrub path missed memory.

There is a cooperative reaper for lock/suspend/manual triggers. But a running process cannot reliably handle an attacker that externally stops and kills that same process. A Linux test prototype explores a separate supervisor and shared memory; it is not the complete, cross-platform production supervisor. The ledger therefore still lists **L-7 verified wipe as `spec`**. Wiping, terminating a process, and proving every copy is gone are different claims.

### 5. Platform controls and visible limitations

Screen-capture exclusion, secure keyboard input, clipboard clearing, memory locking, and suspend notifications differ by operating system. The app reports unsupported or degraded protections rather than claiming they work everywhere. X11 and terminal windows cannot promise to hide the screen or keystrokes from other programs in the same environment. A compromised kernel, physical camera, or hardware keylogger is outside the stated protection boundary.

## What was novel or ambitious about v6

- **Plaintext residency is part of the file format and editor architecture.** Rather than load-all-then-wipe, the design makes small independently sealed segments and a viewport resident set the normal path.
- **An append-only authenticated “world-line.”** Each saved state is linked into a history; old versions are retained by design and can be checked without trusting filenames or timestamps.
- **Capability-based key ownership.** The seal layer owns raw keys and exposes limited operations instead of handing the data key freely to the editor and UI crates.
- **Security laws tracked separately from aspirations.** `docs/GATES.md` makes a clear distinction between `gated` measurements and `spec` obligations. This is important: the repository does not promote every vision statement to a proven guarantee.
- **Explicit portability and usability direction.** The intended secure path is a copied file plus a passphrase, without mandatory USB hardware or a Holonomy account.

These are system-architecture contributions. The underlying cryptographic algorithms are standard dependencies, and the protocol has not been independently certified.

## Current evidence: what “gated” does and does not mean

The gate table in this checkout reports these four laws as gated:

- **L-1:** very large, long-lived documents are represented and exercised in tests.
- **L-2:** bounded resident plaintext and the no-whole-file-copy design are tested; the documented bound is 8 MiB.
- **L-8:** rendered and hit-tested text share geometry, including complex text ordering.
- **L-9:** a copied file can be opened with a passphrase in tested portability scenarios.

The following remain **spec**, not completed product guarantees:

- **L-3:** cold-open time on reference hardware.
- **L-4:** end-to-end typing-to-display latency in the real desktop rendering path.
- **L-5:** idle behavior through the production GPU/compositor path.
- **L-6:** power-loss durability on actual storage hardware (software fault tests are not the same as pulling power).
- **L-7:** complete, verified wipe against external process-kill scenarios.
- **L-10:** incremental transfer across the full set of backup/sync services.

A passing unit test or a working demo is evidence for the tested path only. It does not automatically close these remaining gates.

## Important limitations to keep in mind

- **It is experimental.** The README says not to rely on the current build for sensitive or irreplaceable work while security and durability gates remain open.
- **Rollback cannot be detected from one file alone.** A valid older prefix can look like a shorter legitimate history.
- **Wipe is not complete against every attacker.** External kill, registers, stacks, dependency internals, display buffers, and other copies are difficult or not fully covered.
- **An append-only past persists.** Deleted text may remain encrypted in the file/history and backups until compaction; compaction cannot erase other copies already made.
- **Visible text and access patterns leak by nature.** A live observer may see the screen, and file-read timing can reveal which areas were opened.
- **Platform support is uneven.** In this checkout, the README states that Windows builds cannot create/open encrypted documents because storage durability is not qualified. Do not mistake a compiling UI for a qualified persistence backend.
- **KDF and dependency details are not magic.** Strong parameters, high-entropy passphrases, correct randomness, safe memory handling, and ongoing review matter. Third-party library temporaries are not all proven erased.

## The takeaway

v6 is the **“keep less plaintext alive”** version. Its strongest and most distinctive idea is not a new cipher: it is a document engine and storage format designed so that most of a huge document remains encrypted even while you edit it. Compared with v5, it drops mandatory USB-pad dependence; compared with H1, it gives up the claim of a strict no-new-filesystem-access jail and focuses on bounded plaintext residency and portable append-only history. It is architecturally promising, but several release-critical security and durability claims remain open.

## Where to verify details

- `holonomy-v6/VISION.md` — the governing design idea and intended product.
- `holonomy-v6/docs/THREAT-MODEL.md` — what attackers are and are not in scope.
- `holonomy-v6/docs/SECURITY-WHITEPAPER.md` — security mechanisms and explicit boundaries.
- `holonomy-v6/docs/GATES.md` — measured laws versus work still owed.
- `holonomy-v6/docs/BOUNDED_SEARCH_AND_WIPE.md` and `holonomy-v6/docs/WIPE_SUPERVISOR_REVIEW.md` — memory/wipe caveats.
- `holonomy-v6/docs/MIGRATION-V5.md` — the intended one-way v5-to-v6 migration and its safety steps.

## Tiny glossary

- **Append-only:** new records are added instead of overwriting the previous history.
- **Witness:** an authenticated record tying a saved state to earlier records.
- **Resident plaintext:** decrypted text currently held in working memory (RAM).
- **Zeroization:** overwriting a memory buffer before releasing it; useful, but not a guarantee about every hidden copy.
- **Capability boundary:** a design where code can perform only operations for which it was explicitly given a limited token/interface.
