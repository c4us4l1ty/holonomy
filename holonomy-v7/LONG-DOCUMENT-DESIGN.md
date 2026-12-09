# Long-document editor design and qualification plan

## Status and scope

This is an engineering plan, not a product guarantee. The current shell remains a 64 KiB in-memory `MarkdownDraft` with a moving 4 KiB preview. PR [#241](https://github.com/c4us4l1ty/holonomy/pull/241) merged that bounded-scroll slice. Its Unicode-tail/EOF regression and full hosted validation passed in runs [48345337391](https://github.com/c4us4l1ty/holonomy/actions/runs/48345337391) and [48345354048](https://github.com/c4us4l1ty/holonomy/actions/runs/48345354048). The X11/Xvfb smoke does not establish physical wheel/trackpad behavior, Wayland behavior, native accessibility semantics, or long-document performance.

The first automated performance harness measures the existing model only up to its 64 KiB cap. It is deliberately exploratory: GitHub-hosted runner hardware is not a fixed same-machine baseline, and its timings must not be presented as user-device performance. It records operation distributions plus runner/compiler metadata as a workflow artifact. A stable reference machine is still required before timing thresholds become release gates.

## Representative scale and provisional budgets

Use identical deterministic UTF-8 corpora at these logical source sizes:

| Size | Purpose | Status |
| --- | --- | --- |
| 64 KiB | Existing prototype ceiling / compatibility baseline | Supported and tested |
| 1 MiB | Medium-document design target | Not yet supported |
| 10 MiB | Large-document design target | Not yet supported |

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

1. **Chunked piece table / rope leaves.** Store UTF-8 source in immutable leaves of at most 4 KiB and represent edits as piece references plus bounded inserted leaves. Use an order-statistic index over leaves with aggregate byte, UTF-16, and line-break counts so global byte/UTF-16/line lookup is logarithmic in leaf count. Do not expose an API that materializes the whole document as `String`.
2. **Bounded edits and history.** Validate UTF-8/UTF-16 ranges against leaf boundaries; copy only replacement data and the explicitly budgeted undo payload. Coalesce adjacent pieces that reference contiguous ranges of the same leaf. Reclaim unreferenced leaves without compacting the entire document on an edit path.
3. **Streaming exact search.** Search leaf-by-leaf with a bounded carry no larger than the query limit, so matches spanning leaf boundaries work without flattening. Search tests must cover forward/backward/wrap semantics, Unicode, and a no-match full scan.
4. **Sparse line index and viewport virtualization.** Keep per-node line-break summaries and sparse checkpoints rather than one `usize` per line. Map the scroll viewport to visible line ranges plus fixed overscan; request bounded text fragments for those rows only. Long lines must remain segmented and UTF-8/grapheme safe rather than causing one unbounded layout string.
5. **Thin GPUI adapter.** Supply a render/query window from the store, retain the global selection separately, and keep native text-input/accessibility slices bounded. Instrument bytes requested/materialized by the adapter so tests can prove that painting a viewport does not flatten the document.

This proposal is intentionally not a claim that replacing `String` with a vector of pieces alone solves long-document performance. A flat piece vector can make edits and index rebuilds O(number of pieces); measurements must decide whether the first implementation needs a balanced tree immediately or can use a bounded vector prototype.

## Required regression evidence

- Property tests for byte <-> UTF-16 conversions at and across 4 KiB leaf boundaries, including supplementary characters and combining sequences.
- Edit, undo, and redo on both sides of leaf boundaries; assert source equivalence and that text bytes copied by an edit are limited to replacement plus the configured history budget.
- Search hits that straddle leaves, unique-hit wraparound, and a no-match scan; assert bounded carry and zero whole-document materializations.
- Render/window requests at the head, middle, and tail of 1 MiB and 10 MiB sources; assert each GPUI payload <= 4 KiB and total requested source bytes track the visible viewport/overscan, not document length.
- Line virtualization with CRLF at a leaf boundary, newline-dense content, a trailing newline, an empty source, and a single very long line; assert the returned line range is correct and the number of visited/rendered lines is bounded by viewport plus overscan.
- Repeat the existing 64 KiB X11/Xvfb regression unchanged. Any later Wayland, physical-input, or screen-reader qualification must be a distinct test and claim.

## Immediate sequence

1. Keep `BUILD-PLAN.md` current with PR #241 and the Unicode-tail fix.
2. Collect the hosted model baseline and preserve its artifact; then capture a same-machine baseline before setting hard timing gates.
3. Implement and test the chunked store independently of the current GPUI shell, using the scale and copy-budget invariants above.
4. Integrate viewport/line virtualization only after the store passes the model tests and benchmarks; preserve the 4 KiB native-window cap.
5. Close accessibility, IME-while-scrolled, and additional platform gaps in separate, narrowly claimed slices.
