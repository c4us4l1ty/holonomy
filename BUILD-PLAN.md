# Holonomy v7 implementation blocks

This is the execution plan for the v7 build. It is subordinate to `PRD.md`; a block is not complete until its exit evidence exists. Earlier-generation directories remain read-only reference material. Use their measured ideas where useful, but do not inherit their unreviewed claims or controls.

## Pinned behavioral source

- **Quiet MD repository:** <https://github.com/s1dashu/quiet-md>
- **Selected source revision:** `3cdbcf9c7d128cf7ce8be7448a159e75b51c527c` (upstream `main` at the start of implementation, 2026-12-05).
- **License:** MIT; retain upstream copyright and license notices for any copied code/assets.
- **Observed revision:** Quiet MD 0.2.3, Rust edition 2024, GPUI, desktop app with Android-specific GPUI and packaging code. Its own README still lists mobile support as in progress; this is not Android release qualification.
- **Forking caveat:** this revision includes network/sync, telemetry, update, font-download, agent/CLI, and SVG paths. The core crate also has network dependencies. None may enter the protected v7 build. The upstream snapshot is a behavioral/code reference until an audited offline fork exists; it is not yet a v7 dependency or product.

## Blocks

| Block | Scope | Exit evidence | State |
| --- | --- | --- | --- |
| 1. Baseline and bounded-text spike | Pin Quiet MD, record the removal/qualification boundary, create the isolated v7 Rust workspace, and prove a UTF-8-safe bounded-window primitive with adversarial tests. Do not add cryptography or claim a complete editor. | Rust formatting, unit tests, Linux build, and source audit recorded; no network-capable upstream dependency is linked. | **Complete for this spike.** Formatting and workspace tests passed in Linux GitHub Actions run [47553085649](https://github.com/c4us4l1ty/holonomy/actions/runs/47553085649) at commit `a5fbed1`, using Rust 1.85.0. Local Rust remains unavailable in the sandbox. |
| 2. Offline Linux fork shell | Import only reviewed editor/UI pieces; remove agent, CLI control, telemetry, updater, sync/cloud, remote font, SVG, and unused platform surfaces at source/dependency level. Keep MIT notices. | Locked Linux build; dependency/SBOM audit; no Internet-capable clients/permissions; SVG scan; launch smoke test. | **Initial static shell launches successfully; Block 2 remains in progress.** The executable uses patched GPUI and `gpui_linux` and displays a workspace preview (navigation, status bar, empty state). Hosted run [47563083404](https://github.com/c4us4l1ty/holonomy/actions/runs/47563083404) passed formatting, workspace compile/tests, the Linux executable build, Xvfb native-window/renderer setup, the active Linux dependency-graph audit, and the AF_INET/AF_INET6 syscall scan. The smoke path now runs the normal event loop, waits for a second next-frame callback (after the first event-loop frame was drawn and presented), then requests a clean quit. CI requires the `HOLONOMY_FRAME_PRESENTED` marker, a zero exit status, and no Internet-domain socket syscalls. Hosted validation of this stronger smoke is pending; earlier Xvfb surface failures were resolved by adding Mesa software-rendering packages. No editor behavior or file/document flow is integrated. The Cargo.lock artifact download still fails with an Azure EOF, and full resolved-lock/SBOM and final-binary review, a network-denial sandbox, and complete offline runtime proof remain outstanding. Local Rust remains unavailable.
| 3. Quiet MD editing behavior | Connect the pinned editor interactions to a reviewed Markdown model; qualify formatting, undo/redo, navigation, search, IME, accessibility, and long-document scrolling. | Behavioral checklist and same-hardware performance baseline; no whole-document plaintext string in edit/search/paint paths. | Not started. |
| 4. Protected document core | Design and independently review `.wavefunction` KEM/AEAD/PQC roles, Argon2id profile, record bounds, nonce/key epochs, and variable-length format before implementation. | Protocol review, format fixtures, known-answer/interoperability and adversarial tests. | Not started. |
| 5. Save, recovery, and update invariance | Implement authenticated append/commit, external-change detection, explicit rekey/compaction, and non-destructive migration policy. | Fault-injection and upgrade tests; no-edit upgrade preserves source file hash; no success reported without the qualified durability contract. | Not started. |
| 6. Linux confinement and release path | Broker explicit file capabilities, reduce privileges, deny network, harden parser and release signing. | Real-workload syscall and filesystem tests, independent security review, signed offline package verification. | Not started. |
| 7. Android qualification | Adapt the same Rust/GPUI product to Android, SAF grants, lifecycle, input methods, package policy, and per-device performance. | Device builds/tests, no `INTERNET` permission, SAF threat tests, separate protection/performance matrix. | Not started. |
| 8. Release gates | Close cross-platform security, UX, resource, supply-chain, and recovery evidence. | Only claims supported by named, reproducible gates. | Not started. |

## Current build boundary

`holonomy-v7/` is a new, isolated workspace. It does not change `holonomy-old/`, `holonomy-v5-1-0/`, or `holonomy-v6/`. Block 1's window primitive is an engineering spike, not the final secure scroll lease: a Rust callback can still copy plaintext, and this primitive does not yet integrate the editor, encryption, or GPUI. No v7 application or security control is yet proven.

**Local environment limitation:** this sandbox currently has neither `rustc` nor `cargo` on `PATH` or in the checked common toolchain locations. Block 1 formatting, compilation, and tests were therefore verified by the pinned Linux GitHub Actions workflow; future Rust changes must keep that remote gate green.
