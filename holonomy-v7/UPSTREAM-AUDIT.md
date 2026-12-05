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

## Block 2 current decision

The initial GPUI/UI import is **blocked** on a minimal GPUI fork/patch that removes or makes unreachable the HTTP client and SVG parsing/rendering code, plus a source/dependency audit showing no dormant sync, agent, telemetry, updater, or font-download path. The present v7 workspace intentionally has no GPUI, network, SVG, or upstream dependency. `scripts/check_offline.py` is a regression tripwire for direct manifests/source/assets only; it is not transitive-binary proof.

Do not weaken the user's offline or no-SVG requirements to make the first window compile. If a safe GPUI patch is not technically feasible, stop and report the conflict before selecting a different UI stack: GPUI/Rust is a settled product direction, not permission to ship excluded capabilities.
