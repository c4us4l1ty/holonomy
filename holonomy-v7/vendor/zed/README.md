# GPUI source snapshot for Holonomy v7 (pre-integration)

This directory is a deliberately modified, Linux-first GPUI source snapshot. Its `gpui` core and `gpui_linux` platform are live dependencies of `crates/gpui-core-check`, which now creates a native window and displays a static workspace-preview shell. Hosted run [47563083404](https://github.com/c4us4l1ty/holonomy/actions/runs/47563083404) passed formatting, workspace tests, the Linux build, Xvfb window/renderer setup, and the active dependency/syscall checks. The smoke now runs the normal event loop and checks a frame-presentation marker before requesting shutdown; hosted run [47616006817](https://github.com/c4us4l1ty/holonomy/actions/runs/47616006817) passed. No editor UI or file/document flow is integrated. `patches/0001-offline-no-svg.patch` records the hardening delta against the exact checked-in Quiet MD vendor tree used as input.

## Provenance and licenses

- Behavioral/editor source: Quiet MD commit `3cdbcf9c7d128cf7ce8be7448a159e75b51c527c` (MIT; see `LICENSE-MIT-QUIET-MD`).
- Its vendored GPUI baseline: Zed commit `e2f00a41ac6789f0ae52b229567ad5715266e400` (Apache-2.0; see `LICENSE-APACHE`).
- The Quiet MD source already included a local GPUI patch series. Those local patches are not copied into this directory; the patch here is based on the Quiet MD checked-in generated tree, not directly on pristine Zed. Keep this limitation visible until the baseline can be rebuilt from pinned upstream and a complete patch chain.
- Retain applicable notices of transitive dependencies if/when the shell is integrated. No SBOM or binary license review has been completed.

## Local delta

`patches/0001-offline-no-svg.patch` removes GPUI HTTP-client injection and web/hot-reload support, removes SVG parsing/rendering and image clipboard formats, rejects filesystem/URI image resources in the generic image loader, and disables external URL launching. It keeps Linux `file://` drag-and-drop parsing; this parses local paths and is not an HTTP fetcher. Raster clipboard formats remain. The Linux backend patch also removes external URL/system-app/reveal-path delegation and its `open` launcher dependency. The patched core and Linux platform executable compile in hosted CI; the Xvfb smoke now creates the window and renderer after Mesa software-rendering packages were added. The smoke does not prove a presented frame or runtime network denial.

A production audit must still inspect the complete resolved graph and final binary, verify sandbox behavior, and confirm no active shell/portal/process route can create network access. The static tripwire is not binary proof. Android support is not established by this Linux snapshot.
