# THIRD-PARTY CODE IN THIS TREE

Two kinds of entry: **dependencies**, whose record is `Cargo.lock`, and **adapted source** —
permissively licensed code that was read, changed and committed here. This file is the ledger for
the second kind, because the licences require attribution and a comment in one module is not an
attribution trail.

## Adapted source

| origin | licence | version / commit | what was taken | files |
| --- | --- | --- | --- | --- |
| [s1dashu/quiet-md](https://github.com/s1dashu/quiet-md) | MIT, © 2026 s1dashu | `a4b89029c29d5e0d4aaba660ee7930b9d0c4942f`, design reviewed 2026-11-26 | Neutral palette, Vega control geometry, five-level elevation ladder, menu/dialog/toast component inventory and switch motion adapted for the GPUI shell; no storage, updater or network code copied. MIT text retained. | `crates/holonomy-native/src/design.rs`, `crates/holonomy-native/src/design/components.rs`, `crates/holonomy-native/src/motion.rs`, `LICENSES/quiet-md-MIT.txt` |
| [s1dashu/quiet-md](https://github.com/s1dashu/quiet-md) | MIT, © 2026 s1dashu | `668f2011fa3d1d5626ed523bbcf68daae055a007` | In-app settings navigation, grouped row/card geometry and homepage/menu design reviewed and adapted; no storage, updater, agent or network implementation imported. | `crates/holonomy-native/src/settings.rs`, `crates/holonomy-native/src/home.rs`, `LICENSES/quiet-md-MIT.txt` |
| [Stebalien/xattr](https://github.com/Stebalien/xattr) | MIT OR Apache-2.0 | `e42c1da499b72103a9c9ef5693ff31f998ad31e6` (0.2.3) | vendored source with Linux/Android ENODATA compatibility fix for the opt-in GPUI preview; see `HOLONOMY.md` | `vendor/xattr/` (original licenses retained) |
| [Unicode Character Database](https://www.unicode.org/reports/tr29/) | Unicode License V3 (SPDX: Unicode-3.0), © 1991-2026 Unicode, Inc. | UCD 18.0.0 | the grapheme cluster break class, Extended_Pictographic, UAX #11 / emoji display-width assignments, and UAX #9 `Bidi_Class` + `Bidi_Paired_Bracket` assignments, as range and pair tables | `crates/holonomy-eye/src/cluster/tables.rs`, `crates/holonomy-eye/src/bidi/tables.rs`, `scripts/gen-bidi-tables.py`, `LICENSES/unicode-data.txt` |
| [unicode-rs/unicode-segmentation](https://github.com/unicode-rs/unicode-segmentation) | MIT OR Apache-2.0, © The Rust Project Developers | `master`, read 2026-11-19 | **the input, not the output**: `scripts/gen-cluster-tables.py` reads its generated `src/tables.rs` instead of the UCD files, so the extraction is that project's and the layout is ours. No code is copied | `scripts/gen-cluster-tables.py`, `LICENSES/unicode-segmentation-MIT.txt` |
| [unicode-rs/unicode-width](https://github.com/unicode-rs/unicode-width) | MIT OR Apache-2.0, © The Rust Project Developers | `master` (UCD 18.0.0), read 2026-11-22 | **the input, not the output**: `scripts/gen-cluster-tables.py` decodes its generated `src/gen/tables.rs` to extract the two-column code-point ranges into our own disjoint range slice for OQ-25. No code is copied | `scripts/gen-cluster-tables.py`, `LICENSES/unicode-width-MIT.txt` |
| [rsms/inter](https://github.com/rsms/inter) | SIL Open Font License 1.1 (`OFL-1.1`) | embedded Regular, Bold, Italic TTFs from `holonomy-old/assets/fonts/` | **fonts embedded unmodified** into the rasterizer (`FontSet`) | `holonomy-old/assets/fonts/Inter-{Regular,Bold,Italic}.ttf`, `crates/holonomy-eye/src/raster.rs`, `LICENSES/Inter-OFL.txt` |
| [JetBrains/JetBrainsMono](https://github.com/JetBrains/JetBrainsMono) | SIL Open Font License 1.1 (`OFL-1.1`) | embedded Regular TTF from `holonomy-old/assets/fonts/` | **font embedded unmodified** into the rasterizer (`FontSet`) | `holonomy-old/assets/fonts/JetBrainsMono-Regular.ttf`, `crates/holonomy-eye/src/raster.rs`, `LICENSES/JetBrainsMono-OFL.txt` |

### The rules for an entry appearing above

1. **The file says so.** Adapted code carries a provenance line in its module docs — origin,
   licence, upstream commit, and whether it is *copied* (byte-identical apart from formatting) or
   *adapted* (and what changed). A reader of the file must not have to find this ledger to know.
2. **The licence text stays.** Anything taken brings `LICENSES/quiet-md-MIT.txt` with it in the same
   pull request.
3. **Same pull request, never afterwards.** Code and ledger entry land together; a follow-up PR is a
   PR in which the tree is unlicensed for a while.
4. **Nothing that needs a `[patch.crates-io]` section.** Block 1 forbids it in the core workspace by
   name. This is not decoration: a dependency's own patch section does not travel, which is precisely
   why quiet-md cannot be depended on (OQ-13).

## Dependencies

`Cargo.lock` is the record of versions; `docs/THREAT-MODEL.md` is the record of what may hold
plaintext. One dependency claim is enforced in CI rather than written here: the `zeroize` feature
graph across `argon2`, `chacha20`, `curve25519-dalek`, `digest`, `ml-kem`, `poly1305`, `sha3` and
`sponge-cursor` is checked in the `test (stable)` job, so a dependency that quietly stops zeroizing
fails the build rather than the audit.

### Native UI preview exception

The opt-in `holonomy-native` migration introduces GPUI 0.2.2 as a pinned registry
dependency (Apache-2.0), not a dependency on the Quiet MD application. No Quiet MD
code or assets are copied. Its source is reference material only. The window icon is
written over `x11rb` 0.13 (MIT OR Apache-2.0), named directly on Linux because GPUI 0.2.2
exposes no window-icon API; it was already resolved in the graph through GPUI, so the lock
file gains no new package and no source is copied.

For this experimental frontend, rule 4 above has one explicit, temporary exception:
`[patch.crates-io].xattr` points to the vendored 0.2.3 compatibility fix. GPUI's
`zed-async-tar` dependency requires that old release, which otherwise does not
compile against modern libc on Linux. The patch is inactive in ordinary frontend
builds (which do not enable GPUI), leaves existing core dependency versions intact,
and must be removed once GPUI no longer needs it. This exception does not authorize
other framework forks or change the core crates' dependency boundaries.

### Embedded native UI icons

The native frontend bundles a small subset of unmodified Lucide SVG icons from
https://github.com/lucide-icons/lucide (ISC, with Feather-derived MIT portions).
The complete upstream license is in `LICENSES/lucide-ISC.txt` and included in
the downloadable desktop notices. SVGs are compiled into the application; no
icons are downloaded at runtime. Quiet MD's commercial Nucleo assets are not used.
