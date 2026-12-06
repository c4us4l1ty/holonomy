# Quiet MD fork baseline audit — Block 2

**Audited source:** `s1dashu/quiet-md` at `3cdbcf9c7d128cf7ce8be7448a159e75b51c527c` (Quiet MD 0.2.3). This is a pinned reference, not a v7 build dependency. The source is MIT-licensed; retain the original license and notices with any future copied code.

## Findings that block a straight copy

| Surface | Evidence in the pinned source | v7 decision |
| --- | --- | --- |
| Product is larger than the v7 scope | Current app includes library management, cloud sync, accounts, CLI/agent integration, telemetry, updates, rich documents, boards, importers, and more. | Port only reviewed writing/editor behavior needed by the PRD. Do not copy the entire feature graph or describe parity before measuring it. |
| Core has network clients | `crates/core/Cargo.toml` includes `ureq` and `tungstenite`; root workspace includes `crates/web-sync` and app cloud/agent/update modules. | Do not link `fdl_core` or the upstream workspace as-is. Remove network-capable modules and dependencies from the v7 dependency graph, not merely their UI. |
| GPUI snapshot includes SVG and HTTP facilities | Upstream's vendored GPUI 0.2.2 manifest has unconditional `resvg`, `usvg`, and `http_client` dependencies; `hot-reload` is optional and includes websocket clients. The v6 lockfile also contains `gpui_http_client`, `resvg`, and `usvg` for GPUI 0.2.2. | GPUI itself needs a reviewed offline/no-SVG patch or a narrower eligible build before it can enter v7. Do not assume “we do not draw SVG” means the parser is absent from the binary; v6's GPUI pin is prior art, not proof of policy compliance. |
| App assets include SVG | The upstream tree contains many `.svg` editor icons and branding assets. | Replace required icons with GPUI primitives or reviewed raster/mask assets; do not copy SVG files or retain an SVG parser just to keep icons. |
| Platform support claims are ahead of qualification | Source has Android-specific GPUI and packaging code, while the pinned README describes mobile support as in progress. | Treat Android as a separate product port and qualification target; no inherited desktop claim establishes Android support. |
| Repository size | The shallow upstream checkout is about 139 MiB, before v7 changes; full-copying it would exceed the workspace patchset budget and bring many unused features. | Do not import the full checkout. Port a minimal, auditable subset and preserve source/commit attribution. |

## Minimal GPUI patch worklist

A source read shows this cannot be handled by just excluding Quiet's icon files:

- `vendor/zed/crates/gpui/src/svg_renderer.rs` and `elements/svg.rs` implement actual SVG parsing/rendering. `elements/img.rs` falls back to SVG parsing when raster decoding fails, and `window.rs` exposes `paint_svg`/`paint_animated_svg`.
- `platform.rs` exposes `ImageFormat::Svg`, `RenderSvgParams`, and `AtlasKey::Svg`; the Linux X11 clipboard advertises and accepts the SVG MIME type. Remove those format/API paths, preserve supported raster images, and reject SVG bytes as unsupported input.
- `app.rs` exposes injectable HTTP clients; `elements/img.rs` fetches `Resource::Uri`. Remove the client API and make remote resources fail closed. Replace GPUI Linux's `http_client::Url` usage for local drag-and-drop/file URIs with a non-network URL parser.
- GPUI Linux's `open_url` hands URLs to the desktop. Disable external URL launching in the offline product; do not send a document-supplied link to a browser or portal.
- Remove the `http_client`, `resvg`, `usvg`, and optional hot-reload/websocket dependencies from the active Linux graph, then verify with the lockfile and final binary. Keep notices for the Apache-2.0 GPUI source and transitive components actually retained.

The full upstream app/editor tree has not been imported. Only the reviewed GPUI source snapshot is vendored; the first tiny shell view is local v7 code.

## Patch draft — not yet eligible for UI import

A source delta is now recorded at `vendor/zed/patches/0001-offline-no-svg.patch` and its current tree is under `vendor/zed/crates/`. It removes GPUI HTTP-client injection, the web backend and hot-reload sources/dependencies, SVG parsing/rendering and clipboard formats, and external URL launching. Linux drag-and-drop retains URL parsing strictly to map `file://` items to local paths. Generic image `Path` and `Uri` resources now fail closed; raster formats remain. Provenance and limitations are in `vendor/zed/README.md`.

This is a **compiled GPUI core check, not an integrated or qualified GPUI product shell**. The pinned Quiet MD-generated vendor tree already includes Quiet-specific GPUI changes; the full prior Quiet patch series and vendor sync tool are not retained here. The generated and original Cargo manifests were edited by hand and have not been regenerated or checked for parity. The pinned baseline plus local patch replays exactly, and hosted run [47555847780](https://github.com/c4us4l1ty/holonomy/actions/runs/47555847780) compiled and tested the patched GPUI core. Run [47556334130](https://github.com/c4us4l1ty/holonomy/actions/runs/47556334130) passed the same hosted gate and produced the recovered 273-package `Cargo.lock`, now committed at `holonomy-v7/Cargo.lock`. The lock review found no forbidden network-client or SVG parser/renderer package names. CI now uses `--locked` and checks the active Linux normal-dependency tree in addition to the complete lockfile.

The local `gpui-core-check` target now creates an initial GPUI window using `gpui_linux` and displays a static workspace-preview shell with navigation, status bar, and explicit empty-state messaging. It is only a shell spike; it does not import editor behavior or implement file/document flows. Hosted run [47563083404](https://github.com/c4us4l1ty/holonomy/actions/runs/47563083404) passed formatting, workspace compile/tests, the Linux executable build, Xvfb native-window/renderer setup, the active Linux dependency-graph audit, and the AF_INET/AF_INET6 syscall scan. Earlier Xvfb surface-creation failures were resolved by adding Mesa software-rendering packages. The smoke has since been strengthened to run the normal event loop, schedule a second next-frame callback after the first frame's draw/present, then request a clean quit; the reporter requires the frame marker, status zero, and no AF_INET/AF_INET6 syscalls. Hosted validation of this stronger path is pending. The Cargo.lock artifact download still fails with an Azure EOF, so full resolved-lock/SBOM review is outstanding.

The opt-in smoke now runs the normal event loop and requires a frame marker before clean shutdown; hosted confirmation is pending. The Linux platform patch removes external URL opening and handing paths to external apps. A complete source and dependency review is still required. The syscall smoke test only checks whether the app attempts AF_INET/AF_INET6 socket operations; it does not sandbox the process or prove that network capability is denied. No SBOM, final-binary inspection, seccomp profile, or runtime-denial test exists. `scripts/check_offline.py` remains a tripwire, not proof that the final binary is offline. Android is not established by this patch.

Next gate: run the shell through a normal event loop and verify a presented frame, recover and review the complete resolved lockfile/SBOM, then review retained portal/filesystem/process surfaces and add a fail-closed network-denial boundary before adding editor behavior. Stop if source and graph cannot be shown to meet the settled offline/no-SVG policy.

Do not weaken the user's offline or no-SVG requirements to make the first window compile. If a safe GPUI patch is not technically feasible, stop and report the conflict before selecting a different UI stack: GPUI/Rust is a settled product direction, not permission to ship excluded capabilities.
