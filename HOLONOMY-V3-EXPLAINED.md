# Holonomy H1 / v3.0.0-SINGULARITY — explained

> **In one sentence:** H1 tried to make the *whole application process* a small, locked-down appliance: an encrypted fixed-size document store, a custom editor, and an operating-system sandbox in one native Rust program.
>
> **Status in this repository:** This is the large `holonomy-old/` codebase, kept as historical prior art. Its README says it is not finished, and the project plan documents substantial integration and release work. Treat it as an engineering prototype, not as a security product to trust with irreplaceable documents.

## The idea without the jargon

Imagine a word processor that first opens its document file and the few hardware handles it needs, then shuts the door on itself. After that point, the program is supposed to be unable to open some other file or contact the network. The document sits in a fixed-size, encrypted file that looks like random bytes. The editor, encryption, drawing, and sandbox are all part of a compact Rust program rather than a browser app plus a database and a collection of services.

That is H1's defining move: instead of relying only on “please don't read other files” rules inside the editor, it tries to remove the program's ability to name or open new files once the protected session begins.

## How the security design is meant to work

### 1. A sealed process, not just a sealed file

The boot path in `holonomy-old/crates/holonomy-jail` is intended to establish protections in sequence:

- Disable core dumps and make the process non-dumpable, reducing one route for saving secrets to a diagnostic file.
- Raise the memory-lock limit and lock process memory, aiming to keep sensitive pages resident rather than swapped out.
- Open the container and the display/input devices it will need *before* the final sandbox.
- Isolate networking, drop privileges, and install a Linux seccomp system-call filter.
- The default sealed filter omits `openat`, the common system call used to open a path. The design relies on already-open file descriptors and operations such as positioned reads instead.

The intended benefit is containment: a malicious document, compromised dependency, or bug in the editor should have fewer ways to reach unrelated files or the network. The jail is not a second operating system and cannot stop the kernel, a physical keylogger, or an attacker who already controls the machine at a sufficiently high level. The README specifically warns that the desktop-feature window is **unsealed**; do not extend the sealed-build claim to the development desktop mode.

### 2. A fixed-size encrypted container

The `.wavefunction` container is 128 MiB, split into fixed-size chunks. It is designed to have no ordinary file signature or plaintext header and to fill unused space with random-looking material. Chunk encryption uses authenticated encryption (XChaCha20-Poly1305): besides hiding content, authentication lets the program reject modified ciphertext rather than silently render corrupted or tampered text.

A fixed size and encrypted padding can make document length harder to infer from file size. They do **not** hide that a file exists, when it is accessed or saved, or necessarily all patterns visible through the program's I/O. “Looks random” is not itself proof of security.

### 3. Passphrase-derived keys

The H1 code derives key material using Argon2id, then a serial repeated-squaring delay step (a VDF), followed by key derivation. Argon2id makes each offline passphrase guess consume significant memory and computation. The serial step is intended to add time that is harder to parallelize. H1's plan records measured parameter changes, rather than pretending its original performance estimates were correct.

This is a custom *composition* of known techniques, not a claim that H1 invented a new cipher. The strength still depends on sound parameters, implementation, passphrase quality, and independent review. A slow unlock does not repair a weak passphrase or an implementation flaw.

### 4. Reduce accidental plaintext exposure

The `holonomy-secure` crate uses guarded memory blocks, page locking, and explicit scrubbing. The container code uses a small ring of buffers and direct I/O to avoid needlessly creating extra document copies. Those are sensible ways to reduce exposure, but applications cannot promise that every compiler temporary, library buffer, CPU register, or copy made by the operating system has been erased. A memory wipe is not a substitute for preventing unnecessary copies in the first place.

## What was novel or ambitious about H1

- **A system-level boundary around a document editor.** The no-new-file-open sandbox is more fundamental than ordinary application permissions: the editor plans to work with pre-opened handles and a deliberately small system-call surface.
- **One native, integrated stack.** H1 built the text model, renderer, input handling, export, encrypted storage, and Linux isolation in Rust, instead of wrapping a conventional web editor.
- **Security claims paired with executable gates.** The project repeatedly turns design claims into tests: for example, checking that forbidden calls stay out of a build, validating buffer behavior, and measuring artifact size and timing.
- **A practical willingness to revise claims.** The plan documents that several early requirements were impossible or badly estimated, and changes them rather than presenting the original numbers as facts.

These are engineering innovations and architectural choices. They are not, by themselves, proof that the complete program is secure.

## Important limitations and trade-offs

- **Not production finished.** The repository's own status says H1 is not finished. Having many crates and passing tests does not mean every release path has been qualified on target hardware.
- **Sealed and desktop builds are different.** Desktop mode is explicitly unsealed and has no security parity claim. Use the exact default sealed build when discussing the jail.
- **Linux-specific.** The strongest design depends on Linux interfaces such as seccomp, namespaces, DRM/KMS, and evdev. Device permissions, kernel behavior, display support, and hardware vary.
- **A locked process is still a live process.** Malware or an administrator with sufficient access may observe a running editor or its screen. Memory locking does not encrypt live text.
- **Fixed-size storage is costly.** A 128 MiB file is used even for small documents, and its existence and save activity remain observable.
- **The editor and security perimeter are complex.** More bespoke code means more code that needs review. A small trusted boundary is valuable only if it stays correct and is independently examined.
- **A security mechanism can be present but not on the user-facing path.** Some documented features and phases are historical plans or gated components; check the exact build mode and tests before assuming a feature is active.

## The takeaway

H1's central contribution is **containment by construction**: prepare needed resources, then restrict the process so it cannot casually open other files or use the network. Its encrypted fixed-size container and memory discipline support that goal. The price is a Linux-centric, technically ambitious system that was not declared complete. It is the most “sealed-appliance” version of the three, but not a finished product.

## Where to verify details

- `holonomy-old/README.md` — current H1 description, build modes, security caveats, status.
- `holonomy-old/PROJECT.md` — build plan, measured decisions, scope amendments, and remaining integration history.
- `holonomy-old/crates/holonomy-jail/src/lib.rs` — boot-sequence rationale and jail stages.
- `holonomy-old/crates/holonomy-container/` and `holonomy-old/crates/holonomy-crypto/` — container and key derivation implementation.

## Tiny glossary

- **AEAD:** encryption that also authenticates data, so tampering is detected.
- **Argon2id:** a password-based key derivation function designed to make guessing costly, especially in memory.
- **Core dump:** a file that can capture a process's memory after a crash.
- **seccomp:** Linux mechanism that can restrict which system calls a process may make.
- **VDF:** a verifiable delay function; here, a chain of computations intended to take time sequentially.
