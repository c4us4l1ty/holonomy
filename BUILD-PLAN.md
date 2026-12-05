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
| 2. Offline Linux fork shell | Import only reviewed editor/UI pieces; remove agent, CLI control, telemetry, updater, sync/cloud, remote font, SVG, and unused platform surfaces at source/dependency level. Keep MIT notices. | Locked Linux build; dependency/SBOM audit; no Internet-capable clients/permissions; SVG scan; launch smoke test. | **Initial shell compiles; GUI launch is blocked on an Xvfb smoke failure.** The executable depends on patched GPUI and `gpui_linux`, creates a window with a static workspace-preview shell (navigation, status bar, and empty-state copy), and supports an opt-in smoke path that exits immediately after GPUI successfully creates the native window and renderer (it does not yet verify a presented frame). Hosted Linux compile/tests, the actual binary build, and the active dependency-graph audit passed in run [47559915097](https://github.com/c4us4l1ty/holonomy/actions/runs/47559915097); the Xvfb launch panics during surface creation because the runner lacks a usable GPU backend; Mesa Vulkan/GL software-rendering packages have been added, and hosted verification is pending. The runner observed no Internet-domain socket syscalls before that failure. The newly resolved platform lockfile is not yet recovered/committed. No editor UI, SBOM, final-binary inspection, network-denial sandbox, or complete offline runtime proof exists. Local Rust remains unavailable.
| 3. Quiet MD editing behavior | Connect the pinned editor interactions to a reviewed Markdown model; qualify formatting, undo/redo, navigation, search, IME, accessibility, and long-document scrolling. | Behavioral checklist and same-hardware performance baseline; no whole-document plaintext string in edit/search/paint paths. | Not started. |
| 4. Protected document core | Design and independently review `.wavefunction` KEM/AEAD/PQC roles, Argon2id profile, record bounds, nonce/key epochs, and variable-length format before implementation. | Protocol review, format fixtures, known-answer/interoperability and adversarial tests. | Not started. |
| 5. Save, recovery, and update invariance | Implement authenticated append/commit, external-change detection, explicit rekey/compaction, and non-destructive migration policy. | Fault-injection and upgrade tests; no-edit upgrade preserves source file hash; no success reported without the qualified durability contract. | Not started. |
| 6. Linux confinement and release path | Broker explicit file capabilities, reduce privileges, deny network, harden parser and release signing. | Real-workload syscall and filesystem tests, independent security review, signed offline package verification. | Not started. |
| 7. Android qualification | Adapt the same Rust/GPUI product to Android, SAF grants, lifecycle, input methods, package policy, and per-device performance. | Device builds/tests, no `INTERNET` permission, SAF threat tests, separate protection/performance matrix. | Not started. |
| 8. Release gates | Close cross-platform security, UX, resource, supply-chain, and recovery evidence. | Only claims supported by named, reproducible gates. | Not started. |

## Current build boundary

`holonomy-v7/` is a new, isolated workspace. It does not change `holonomy-old/`, `holonomy-v5-1-0/`, or `holonomy-v6/`. Block 1's window primitive is an engineering spike, not the final secure scroll lease: a Rust callback can still copy plaintext, and this primitive does not yet integrate the editor, encryption, or GPUI. No v7 application or security control is yet proven.

**Local environment limitation:** this sandbox currently has neither `rustc` nor `cargo` on `PATH` or in the checked common toolchain locations. Block 1 formatting, compilation, and tests were therefore verified by the pinned Linux GitHub Actions workflow; future Rust changes must keep that remote gate green.
