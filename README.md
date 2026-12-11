# Holonomy

Holonomy is a long-running secure-document editor project. The active v7 work lives in [`holonomy-v7/`](holonomy-v7/); `holonomy-old/`, `holonomy-v5-1-0/`, and `holonomy-v6/` are earlier prototypes and reference material.

## Project status

**v7 is an early feasibility prototype, not a finished editor or a security product.** It currently has an isolated Rust workspace, a small Linux GPUI shell/input-test target, a bounded in-memory Markdown draft, and a prototype single-file plain-text `.md` import/export flow. That flow is capped at 64 KiB, confirms before replacing an existing export, and does not provide saved-state tracking, recovery, crash-durability guarantees, encrypted document storage, protected file I/O, end-to-end process confinement, or Android qualification. Hosted run [48221488698](https://github.com/c4us4l1ty/holonomy/actions/runs/48221488698) passed formatting, locked workspace tests/build, and the Linux/X11/XIM smoke; portal IPC and non-Linux behavior remain unqualified. Do not use it for sensitive or irreplaceable documents.

The current implementation boundary, test evidence, and next qualification gates are in [`BUILD-PLAN.md`](BUILD-PLAN.md). The pinned GPUI source review and remaining offline/no-SVG audit are in [`holonomy-v7/UPSTREAM-AUDIT.md`](holonomy-v7/UPSTREAM-AUDIT.md). The product direction and unresolved decisions are in [`PRD.md`](PRD.md). The `.wavefunction` encrypted-format design is in [`holonomy-v7/PROTECTED-DOCUMENT-DESIGN.md`](holonomy-v7/PROTECTED-DOCUMENT-DESIGN.md): its cryptography is selected from normative standards (X-Wing hybrid KEM, XChaCha20-Poly1305, RFC 9106 Argon2id) but is **not implemented**, and it still awaits review confirmations and on-device measurements.

## Checks

From the repository root:

```sh
python3 -m unittest discover -s holonomy-v7/scripts -p 'test_*.py'
python3 holonomy-v7/scripts/verify_gpui_patch.py
python3 holonomy-v7/scripts/check_offline.py
```

With the pinned Rust toolchain and Linux GUI build dependencies installed, run the workspace checks from `holonomy-v7/`:

```sh
cargo fmt -p holonomy-v7-text-window -p holonomy-v7-gpui-core-check -p holonomy-v7-wavefunction-size -p holonomy-v7-wavefunction-kat -p holonomy-v7-wavefunction-crypto -p holonomy-v7-wavefunction-format -p holonomy-v7-wavefunction-store -- --check
cargo test --locked --workspace
cargo run --locked -p holonomy-v7-wavefunction-size --bin wavefunction-size-report
cargo run --locked -p holonomy-v7-wavefunction-kat --bin wavefunction-kat-report -- holonomy-v7/crates/wavefunction-kat/fixtures --pinned-draft 11
cargo build --locked --target x86_64-unknown-linux-gnu -p holonomy-v7-gpui-core-check
```

The v7 workflow also exports a deterministic CycloneDX 1.5 dependency SBOM from locked `cargo metadata` and attaches it as a short-lived artifact. It records Cargo metadata and declared license expressions; it is not a manual license review or a final-binary inventory.

These checks cover only the prototype paths they exercise. Passing them does not establish confidentiality, durability, network denial, release readiness, or security certification.
