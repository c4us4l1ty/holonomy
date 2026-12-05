# GPUI source snapshot for Holonomy v7 (pre-integration)

This directory is a deliberately modified, Linux-first GPUI source snapshot. It is **not yet a v7 application dependency**: no v7 crate imports it, and no Rust build has verified this modified source. `patches/0001-offline-no-svg.patch` records the hardening delta against the exact checked-in Quiet MD vendor tree used as input.

## Provenance and licenses

- Behavioral/editor source: Quiet MD commit `3cdbcf9c7d128cf7ce8be7448a159e75b51c527c` (MIT; see `LICENSE-MIT-QUIET-MD`).
- Its vendored GPUI baseline: Zed commit `e2f00a41ac6789f0ae52b229567ad5715266e400` (Apache-2.0; see `LICENSE-APACHE`).
- The Quiet MD source already included a local GPUI patch series. Those local patches are not copied into this directory; the patch here is based on the Quiet MD checked-in generated tree, not directly on pristine Zed. Keep this limitation visible until the baseline can be rebuilt from pinned upstream and a complete patch chain.
- Retain applicable notices of transitive dependencies if/when the shell is integrated. No SBOM or binary license review has been completed.

## Local delta

`patches/0001-offline-no-svg.patch` removes GPUI HTTP-client injection and web/hot-reload support, removes SVG parsing/rendering and image clipboard formats, rejects filesystem/URI image resources in the generic image loader, and disables external URL launching. It keeps Linux `file://` drag-and-drop parsing; this parses local paths and is not an HTTP fetcher. Raster clipboard formats remain. This patch is a source change only; not yet compiled or runtime-tested.

A production audit must still inspect the complete resolved graph and final binary, verify sandbox behavior, and confirm no active shell/portal/process route can create network access. The static tripwire is not binary proof. Android support is not established by this Linux snapshot.
