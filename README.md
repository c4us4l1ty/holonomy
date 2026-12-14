# Holonomy

Holonomy is a long-running secure-document editor project. The active v7 work lives in [`holonomy-v7/`](holonomy-v7/); `holonomy-old/`, `holonomy-v5-1-0/`, and `holonomy-v6/` are earlier prototypes and reference material.

## Project status

**v7 is a prototype, not a finished editor or a security product.** Do not use it for sensitive or irreplaceable documents. The Linux GPUI shell uses a chunked in-memory Markdown draft capped at 10 MiB, offers bounded preview/input windows and exact case-sensitive Find, and supports prototype `.md` import/export and passphrase-protected `.wavefunction` documents.

Protected-document create/open, append-only save, epoch rotation, compaction, and passphrase change are implemented. Edits before the saved text cannot yet be saved through the shell; they are refused rather than silently discarded. Recovery scans can identify a verified prefix, but this is not a power-loss durability guarantee. The format uses XChaCha20-Poly1305 and Argon2id; an X-Wing draft-11 implementation is **qualification-only**, not an adopted production KEM, and the format has no KEM slot. Independent cryptographic review and lowest-supported-device measurements remain outstanding.

Hosted [PR run 49139524803](https://github.com/c4us4l1ty/holonomy/actions/runs/49139524803) passed the workspace checks and Linux smoke paths, including a native X11/AT-SPI boundary test. That is not a complete offline-confinement proof, real screen-reader qualification, power-cut test, or Android qualification. Other input methods, picker backends, and platforms remain unqualified.

The implementation boundary and qualification gates are in [`BUILD-PLAN.md`](BUILD-PLAN.md); local measurements and remaining gaps are in [`holonomy-v7/LOCAL-QUALIFICATION.md`](holonomy-v7/LOCAL-QUALIFICATION.md). See the [protected-document design](holonomy-v7/PROTECTED-DOCUMENT-DESIGN.md), [long-document design](holonomy-v7/LONG-DOCUMENT-DESIGN.md), and [upstream audit](holonomy-v7/UPSTREAM-AUDIT.md) for scope and evidence. The product direction and unresolved decisions are in [`PRD.md`](PRD.md).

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
