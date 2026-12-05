# Holonomy v5.1.0 — explained

> **In one sentence:** v5.1.0 moved away from H1's sealed Linux appliance and focused on an experimental encrypted container whose normal unlock requires both a passphrase and USB-derived material, with an additional sector-pad design and a duress/decoy concept.
>
> **Status:** Prototype, not a finished security product. The v5.1.0 README explicitly says not to use it for sensitive or irreplaceable documents. The implementation is strongest in its container/crypto experiments; physical USB provisioning and a complete rich editor are not finished.

## The idea without the jargon

The v5 design tries to make a copied document file insufficient to open the real document. A user supplies a passphrase and, in the intended hardware setup, material from a USB stick. The document is stored in a fixed 128 MiB image. The design also maps successive saves to different portions of a USB “pad” and explores a second, plausible-looking document opened by a duress passphrase.

Compared with H1, v5 no longer aims to run as a no-filesystem bare-silicon application. It is more focused on the encrypted storage and key protocol. It has a CLI and constrained demos, not a finished full-featured word processor.

## The security design

### 1. Two ingredients to unlock

The intended key flow is roughly:

1. Argon2id derives a secret from your passphrase and a per-container salt.
2. That secret unwraps a protected capsule in the file.
3. The capsule contains private key material used to decapsulate both **ML-KEM-1024** (a post-quantum key encapsulation mechanism) and **X25519** (a classical elliptic-curve mechanism).
4. Those shared secrets, plus a USB-derived root share called `κ_USB`, feed a separate data-encryption key.

The separation between the key that opens the capsule (`K_unwrap`) and the key that encrypts document data (`K_DEM`) is deliberate. It avoids making the protected capsule depend circularly on a key that can only be recovered from that capsule. The hybrid KEM combines a post-quantum algorithm with a widely used classical one; it is a defense-in-depth choice, not proof of post-quantum safety or a newly invented cipher.

**Reality check:** the CLI can be supplied pad material and can use a deterministic demo pad when no device is specified. End-to-end USB Zone A provisioning (creating and securely distributing the root share) is not implemented. So “requires a physical stick” describes the intended full design more strongly than what every available demo actually enforces.

### 2. Fixed-size file plus per-slot authentication

The file is exactly 128 MiB: 2,048 slots of 64 KiB. It has no normal plaintext header, and payload slots are encrypted and placed using a custom keyed Feistel permutation. A per-slot authentication construction binds ciphertext to its slot/location, so moving an encrypted block should be detected rather than accepted as if it belonged elsewhere.

The fixed size and permutation aim to make the file less revealing about its contents and layout. However, file size, save times, device activity, and other metadata can still leak information. The custom Feistel construction is **not a reviewed pseudorandom permutation**; the documented relied-on property is collision-free placement within its valid domain, not general access-pattern secrecy.

### 3. USB pad windows and the reuse danger

The design divides an 8 GB device into zones. A save consumes a 128 MiB window from Zone B, mapped through the placement function. The geometry allows 54 non-overlapping windows. If a pad byte is reused, two ciphertexts combined with the same pad can reveal the XOR of their plaintexts—a serious failure mode. The checked save path refuses to go beyond its budget rather than silently reusing a window.

When a writable device is used, code attempts to refresh old sectors with fresh random bytes. That does **not** prove flash storage erased old physical copies: USB flash translation layers and snapshots may retain prior data. The cursor also cannot prove the stick was never cloned, restored, reused with another container, or rolled back.

### 4. Duress strata: decoy behavior across time

The prototype explores multiple “strata” opened by different passphrases. A duress passphrase is meant to reveal a plausible decoy rather than the primary material. A particularly thoughtful design change makes decoy edits generated at save time, instead of storing a queue of future decoy edits in the original file. It also varies the decoy's growth relative to the primary rather than making the two grow in an obvious fixed ratio.

This is a **plausibility heuristic**, not guaranteed deniability. Someone who knows the scheme, has repeated snapshots, knows the user's writing habits, or can demand a specific document may still identify the decoy. No cryptographic test can establish that a decoy is believable to a particular investigator.

### 5. Save recovery and limits

Unix saves stage a replacement, sync it, rename it, and sync the parent directory; a read-back check is used before the pad ratchet. This is more careful than simply overwriting a file in place. Yet the README documents that provisioning is not crash-atomic, metadata such as ownership/ACLs may not survive replacement, recovery does not reconcile all pad state, and the lock is coordination rather than a guarantee against all writers or aliases.

The CLI also warns that passing secrets as command-line arguments can expose them through process listings or shell history. Hidden terminal prompts are safer than command-line options, but host compromise and terminal capture remain possible.

## What was novel or ambitious about v5.1.0

- **A decoupled, two-phase envelope.** The unwrap key is derived from the passphrase; the data key is derived after opening the capsule and combining hybrid KEM outputs with USB material. The separation is meant to avoid circular key dependencies.
- **A geometry-derived pad-use limit.** Rather than claim unlimited one-time-pad use, the implementation calculates a finite number of disjoint USB windows and refuses beyond that boundary.
- **A more honest permutation claim.** The custom Feistel mapping is used for valid collision-free placement, while the docs disclaim unreviewed pseudorandomness and access-pattern protection.
- **A historical decoy that must evolve plausibly.** The design recognizes that one convincing-looking decoy snapshot is not enough if an observer can compare years of snapshots.
- **Adversarial correction of earlier claims.** The v5 documents record removal of proposals that were unsound, unbuildable, or physically impossible (including anti-debug tricks, fixed-ratio decoy behavior, and inaccurate memory budgets).

These are protocol and product-design innovations, not a claim that Holonomy invented ML-KEM, X25519, Argon2id, or authenticated encryption. The full protocol has not had independent security certification.

## What exists versus what was intended

The repository describes implemented container, crypto, session, USB-reader, and CLI components, but also states:

- Physical USB provisioning / Zone A root-share creation is not end-to-end.
- Without a device option, a deterministic demo pad can be used; this is not physical USB protection.
- The main interactive demo is restricted plain text and uses a deterministic stand-in pad.
- A Wordcraft GUI preview is read-only; it is not a finished rich-document editor.
- Reaper/capture components are not integrated as a complete running-editor protection system.
- Pad freshness and rollback state cannot be proven just because the code reports a cursor.

## The takeaway

v5.1.0 is the **“hardware-assisted encrypted vault”** experiment. Its most interesting ideas are the split key envelope, finite USB pad windows, and multi-snapshot decoy design. Its principal caution is the large gap between the intended physical-token story and an incomplete end-to-end product. Do not treat the presence of strong cryptographic primitives or a successful `--check` as security certification.

## Where to verify details

- `holonomy-v5-1-0/README.md` — what is implemented, incomplete, and risky.
- `holonomy-v5-1-0/docs/PRD-v5.1.0.md` — intended protocol and explicit limits.
- `holonomy-v5-1-0/docs/AUDIT-v5.1.0.md` and `holonomy-v5-1-0/PRD_AUDIT.md` — design corrections and audit history.
- `holonomy-v5-1-0/crates/holonomy-crypto/` — key envelope and primitives.
- `holonomy-v5-1-0/crates/holonomy-usb/` — USB geometry and sector-pad code.

## Tiny glossary

- **KEM:** a public-key method for agreeing on a shared secret by encapsulating it to a recipient's public key.
- **ML-KEM-1024:** a standardized post-quantum KEM parameter set; using it does not make the entire application “quantum-proof.”
- **X25519:** a classical elliptic-curve key agreement method.
- **One-time pad:** a theoretically strong masking method only when key material is truly random, secret, and never reused. v5's finite pad windows are an attempt to manage that last condition.
- **Rollback:** replacing a newer file with an older valid copy. A self-contained file generally cannot tell that a valid old copy is stale without trusted outside state.
