# Long-document editor design and qualification plan

## Status and scope

This is an engineering plan, not a product guarantee. The current shell remains a 64 KiB in-memory `MarkdownDraft` with a moving 4 KiB preview. PR [#241](https://github.com/c4us4l1ty/holonomy/pull/241) merged that bounded-scroll slice. Its Unicode-tail/EOF regression and full hosted validation passed in runs [48345337391](https://github.com/c4us4l1ty/holonomy/actions/runs/48345337391) and [48345354048](https://github.com/c4us4l1ty/holonomy/actions/runs/48345354048). The X11/Xvfb smoke does not establish physical wheel/trackpad behavior, Wayland behavior, native accessibility semantics, or long-document performance.

The first automated performance harness measured the existing model only up to its 64 KiB cap. PR [#242](https://github.com/c4us4l1ty/holonomy/pull/242) added that baseline and merged; full workflow run [48350246395](https://github.com/c4us4l1ty/holonomy/actions/runs/48350246395) and PR-check rerun [48350356133](https://github.com/c4us4l1ty/holonomy/actions/runs/48350356133) passed, saving the `holonomy-v7-draft-performance-baseline` artifact. The timing is deliberately exploratory: GitHub-hosted runner hardware is not a fixed same-machine baseline, and its results must not be presented as user-device performance. A stable reference machine is still required before timing thresholds become release gates.

## Chunked source model prototype

PR [#243](https://github.com/c4us4l1ty/holonomy/pull/243) merged an independent `ChunkedSource` model in `crates/text-window/src/chunked_source.rs`; it is not yet integrated into the GPUI shell. It accepts at most 10 MiB, stores immutable UTF-8 backing leaves of at most 4 KiB, provides byte/UTF-16 mapping and 4 KiB copy windows, streams exact forward search with a query capped at 4 KiB, and exposes viewport line ranges capped at 512 descriptors including overscan. Its per-piece byte, UTF-16, and CRLF-aware line summaries avoid a full-document index rebuild on ordinary edits; descriptor/prefix vectors are rebuilt in O(piece count). If live pieces exceed 10,240, edits stream-rechunk the source into bounded leaves using a leaf-sized scratch buffer instead of flattening the document. The full post-merge `main` run [48365057830](https://github.com/c4us4l1ty/holonomy/actions/runs/48365057830) passed the model tests, timing/allocation probes, and existing Linux qualification steps.

These are structural limits, not measured process-memory guarantees. A single source can retain at most 40 MiB of unique leaf payload from the 10,240-piece cap and 4 KiB leaf cap. A worst-case edit that triggers compaction can transiently hold up to 60 MiB of backing payload across old retained leaves, replacement leaves, and the rechunked result. These payload-only ceilings exclude allocator metadata/slack, piece/index vectors, the caller-owned input, clones retained elsewhere, and GPUI/undo memory. Hosted run [48361201945](https://github.com/c4us4l1ty/holonomy/actions/runs/48361201945) and later post-merge `main` run [48368804131](https://github.com/c4us4l1ty/holonomy/actions/runs/48368804131) passed the 64 KiB/1 MiB/10 MiB timing matrix and the separate `System`-allocator probe for peak extra live allocation bytes per load/window/mapping/line/search/edit operation. The latter run lists artifact `holonomy-v7-text-window-performance-baseline` (ID `16315604763`, 2,980 bytes; SHA-256 `fb04f787d46ecede8ce726112cf8883de87f27ffe949e79b30b0fe826902f273`). Downloading it from this sandbox still returns EOF at the Actions artifact-storage redirect; the run-log download is similarly inaccessible. The raw timing and allocation values therefore remain uninspected and are not recorded here. The probe does not measure RSS or set release thresholds.

The prototype remains a flat vector of pieces, not a balanced rope: edits and index rebuilding are O(piece count), exact search is O(document bytes), and line lookup scans within a 4 KiB leaf after its sparse per-piece index. It has no undo/history, backward/wrapping search, viewport text adapter, IME/accessibility integration, or shell support. A single long line returns a large byte range descriptor; renderers must request its text through the bounded window API. Do not claim the shipping editor supports large documents on the basis of this model.

## Representative scale and provisional budgets

Use identical deterministic UTF-8 corpora at these logical source sizes:

| Size | Purpose | Status |
| --- | --- | --- |
| 64 KiB | Existing shell ceiling / compatibility baseline | Shell supported; model benchmarked |
| 1 MiB | Medium-document design target | Model prototype exercised; not shell-integrated |
| 10 MiB | Large-document design target | Model prototype exercised; not shell-integrated |

Each corpus should include ordinary short paragraphs, mixed-width Unicode, CRLF/LF boundaries, a very long unbroken line, and newline-dense text. Report those shapes separately; a single ASCII repeated-character fixture hides important costs.

Provisional interactive budgets on one declared reference machine:

| Operation | Provisional target |
| --- | --- |
| Visible-window extraction and UTF-16/byte mapping | p95 <= 4 ms at every target size |
| Single-character edit plus selection update | p95 <= 8 ms at every target size |
| Local navigation/window transition | p95 <= 8 ms; no frame over 16.7 ms during the measured scroll sequence |
| Exact next/previous search over 10 MiB | p95 <= 50 ms for a bounded query |

Memory invariants are more important than a runner's process RSS: no full-document flattening in edit/search/render paths; no GPUI text payload larger than 4 KiB per bounded request; source leaves no larger than 4 KiB; undo/composition retention remains explicitly capped; and the viewport requests only visible lines plus a small fixed overscan. Total process memory and allocator slack require a separate profiler-backed budget and are not implied by these logical bounds.

These are provisional targets, not measured results. Capture at least 200 timed samples after warmup for each model operation, record p50/p95/max and CPU/OS/Rust metadata, and repeat the same corpus on the same reference machine before using timings as a regression gate. The current hosted workflow provides an exploratory baseline only.

## Proposed storage and rendering architecture

The current vector prototype is an evidence-gathering step, not the final data structure. Production integration still needs a decision about a balanced tree and a GPUI adapter.

1. **Chunked piece table / rope leaves.** The prototype stores UTF-8 source in immutable leaves of at most 4 KiB and represents edits as piece references plus bounded inserted leaves. It uses per-piece byte, UTF-16, and CRLF-aware line summaries with flat prefix vectors, so lookup is O(log pieces) plus a leaf scan, while edits and index rebuilds remain O(number of pieces). If measurements show this is too slow under editing, replace the flat descriptor vector with an order-statistic tree while preserving the same summaries. Do not expose an API that materializes the whole document as `String`.
2. **Bounded edits and history.** The prototype validates UTF-8/UTF-16 ranges and copies only replacement data except for explicit streaming compaction at the piece-budget threshold. Production history must add an explicit undo/composition budget and prove that retained plaintext remains within it. Adjacent references to the same leaf are coalesced.
3. **Streaming exact search.** The prototype uses KMP across leaves with a prefix table bounded by the 4 KiB query cap and tests a no-match full scan. Backward and wrapping search semantics remain to be designed and tested before integration.
4. **Sparse line index and viewport virtualization.** The prototype keeps one cumulative line-break entry per piece rather than one `usize` per line. It returns visible line ranges plus caller-selected overscan, capped at 512 descriptors; text for each row still has to be requested in bounded fragments. Long lines must remain segmented and UTF-8/grapheme safe rather than causing one unbounded layout string.
5. **Thin GPUI adapter.** Not implemented. The adapter must supply render/query windows from the store, retain global selection separately, and keep native text-input/accessibility slices bounded. Instrument bytes requested/materialized by the adapter so tests can prove that painting a viewport does not flatten the document.

The prototype does not prove that a vector of pieces meets interactive latency goals. A flat piece vector makes edits and index rebuilds O(number of pieces); measurements must decide whether the first integrated implementation needs a balanced tree immediately.

## Required regression evidence

- Property tests for byte <-> UTF-16 conversions at and across 4 KiB leaf boundaries, including supplementary characters and combining sequences.
- Edit, undo, and redo on both sides of leaf boundaries; assert source equivalence and that text bytes copied by an edit are limited to replacement plus the configured history budget.
- Search hits that straddle leaves, unique-hit wraparound, and a no-match scan; assert bounded carry and zero whole-document materializations.
- Render/window requests at the head, middle, and tail of 1 MiB and 10 MiB sources; assert each GPUI payload <= 4 KiB and total requested source bytes track the visible viewport/overscan, not document length.
- Line virtualization with CRLF at a leaf boundary, newline-dense content, a trailing newline, an empty source, and a single very long line; assert the returned line range is correct and the number of visited/rendered lines is bounded by viewport plus overscan.
- Repeat the existing 64 KiB X11/Xvfb regression unchanged. Any later Wayland, physical-input, or screen-reader qualification must be a distinct test and claim.

## Immediate sequence

1. Inspect the `holonomy-v7-text-window-performance-baseline` artifact from successful post-merge run [48368804131](https://github.com/c4us4l1ty/holonomy/actions/runs/48368804131) and compare observed p95/allocation rows with the provisional budgets, keeping PR #242's bounded `MarkdownDraft` measurements separate. GitHub lists artifact ID `16315604763` (2,980 bytes; SHA-256 `fb04f787d46ecede8ce726112cf8883de87f27ffe949e79b30b0fe826902f273`), but this sandbox's download and run-log requests return EOF at Actions storage redirects. Obtain an accessible copy of the artifact before quoting numbers or comparing rows.
2. Repeat the 64 KiB/1 MiB/10 MiB matrix on a declared same-machine reference runner before setting timing gates; retain the hosted data as exploratory only.
3. PR [#245](https://github.com/c4us4l1ty/holonomy/pull/245) added deterministic differential coverage for short mixed-UTF-8/CR/LF inputs, UTF-16 mapping, search, windows, edits, empty/trailing-newline/long-line cases, and Unicode/CRLF preservation through compaction. Hosted PR check [48729564796](https://github.com/c4us4l1ty/holonomy/actions/runs/48729564796) and post-merge `main` run [48730390316](https://github.com/c4us4l1ty/holonomy/actions/runs/48730390316) passed formatting, compilation, tests, and the existing Linux checks. These tests provide model-correctness evidence, not timing or GPUI-frame evidence. Decide from reviewed measurements—not these tests—whether the flat piece vector is adequate or needs a balanced tree.
4. **Model-layer viewport adapter implemented; GPUI shell integration still open.** `crates/text-window/src/viewport_adapter.rs` adds a read-only `ViewportAdapter` over `ChunkedSource`. `frame(first_visible_line, visible_lines, overscan_lines)` requests only viewport-plus-overscan line ranges and materialises them as ordered segments, each strictly ≤4 KiB (`CHUNKED_SOURCE_QUERY_BYTES`). A long logical line is split across adjacent, contiguous, byte-range-tagged segments; blank lines survive as empty segments. It records `requested_source_bytes` and `materialized_bytes` per frame so tests assert a viewport read is proportional to viewport size, not document length: unit tests cover an empty source (one empty line), 20 000-byte and multi-byte long-line splitting at UTF-8 boundaries, blank-line preservation, the 512-descriptor budget rejection, multi-leaf line coverage, and a ~10 MiB source whose mid-document viewport asks for ≤ the 42-line byte span. The chunked-source baseline adds a `viewport_frame_copy` timing/allocation probe. Hosted run [48744693362](https://github.com/c4us4l1ty/holonomy/actions/runs/48744693362) passed formatting, `cargo test --locked`, benchmarks, and the existing Linux checks; its first attempt hit the known-flaky GTK `.txt`-selection portal smoke and passed on re-run. This is the model half only: the adapter is **not** wired into the GPUI shell, produces no laid-out/render payloads, and asserts no latency. Shell frame integration, GPUI-frame byte instrumentation, and reviewed timing values remain open.
5. Close accessibility, scrolled IME, and additional platform gaps as separate evidence slices; do not expand X11/Xvfb claims.
