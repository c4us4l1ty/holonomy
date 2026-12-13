# Long-document editor design and qualification plan

## Status and scope

This is an engineering plan, not a product guarantee. The current shell is a 10 MiB in-memory `MarkdownDraft` with a moving 4 KiB preview. (That ceiling was 64 KiB; PR #273 raised it, but the draft is still one contiguous `String` with capacity reserved up front, so this is a larger cap rather than chunked editing — see the model prototype section.) PR [#241](https://github.com/c4us4l1ty/holonomy/pull/241) merged that bounded-scroll slice. Its Unicode-tail/EOF regression and full hosted validation passed in runs [48345337391](https://github.com/c4us4l1ty/holonomy/actions/runs/48345337391) and [48345354048](https://github.com/c4us4l1ty/holonomy/actions/runs/48345354048). The X11/Xvfb smoke does not establish physical wheel/trackpad behavior, Wayland behavior, native accessibility semantics, or long-document performance.

The first automated performance harness measured the existing model only up to its 64 KiB cap. PR [#242](https://github.com/c4us4l1ty/holonomy/pull/242) added that baseline and merged; full workflow run [48350246395](https://github.com/c4us4l1ty/holonomy/actions/runs/48350246395) and PR-check rerun [48350356133](https://github.com/c4us4l1ty/holonomy/actions/runs/48350356133) passed, saving the `holonomy-v7-draft-performance-baseline` artifact. The timing is deliberately exploratory: GitHub-hosted runner hardware is not a fixed same-machine baseline, and its results must not be presented as user-device performance. A stable reference machine is still required before timing thresholds become release gates.

## Chunked source model prototype

PR [#243](https://github.com/c4us4l1ty/holonomy/pull/243) merged an independent `ChunkedSource` model in `crates/text-window/src/chunked_source.rs`; it is not yet integrated into the GPUI shell. It accepts at most 10 MiB, stores immutable UTF-8 backing leaves of at most 4 KiB, provides byte/UTF-16 mapping and 4 KiB copy windows, streams exact forward search with a query capped at 4 KiB, and exposes viewport line ranges capped at 512 descriptors including overscan. Its per-piece byte, UTF-16, and CRLF-aware line summaries avoid a full-document index rebuild on ordinary edits; descriptor/prefix vectors are rebuilt in O(piece count). If live pieces exceed 10,240, edits stream-rechunk the source into bounded leaves using a leaf-sized scratch buffer instead of flattening the document. The full post-merge `main` run [48365057830](https://github.com/c4us4l1ty/holonomy/actions/runs/48365057830) passed the model tests, timing/allocation probes, and existing Linux qualification steps.

These are structural limits, not measured process-memory guarantees. A single source can retain at most 40 MiB of unique leaf payload from the 10,240-piece cap and 4 KiB leaf cap. A worst-case edit that triggers compaction can transiently hold up to 60 MiB of backing payload across old retained leaves, replacement leaves, and the rechunked result. These payload-only ceilings exclude allocator metadata/slack, piece/index vectors, the caller-owned input, clones retained elsewhere, and GPUI/undo memory. Hosted run [48361201945](https://github.com/c4us4l1ty/holonomy/actions/runs/48361201945) and later post-merge `main` run [48368804131](https://github.com/c4us4l1ty/holonomy/actions/runs/48368804131) passed the 64 KiB/1 MiB/10 MiB timing matrix and the separate `System`-allocator probe for peak extra live allocation bytes per load/window/mapping/line/search/edit operation. The latter run lists artifact `holonomy-v7-text-window-performance-baseline` (ID `16315604763`, 2,980 bytes; SHA-256 `fb04f787d46ecede8ce726112cf8883de87f27ffe949e79b30b0fe826902f273`). Downloading it from this sandbox still returns EOF at the Actions artifact-storage redirect; the run-log download is similarly inaccessible. The raw timing and allocation values therefore remain uninspected and are not recorded here. The probe does not measure RSS or set release thresholds.

The prototype remains a flat vector of pieces, not a balanced rope: edits and index rebuilding are O(piece count), exact search is O(document bytes), and line lookup scans within a 4 KiB leaf after its sparse per-piece index. It has no undo/history, wrapping search, viewport text adapter, IME/accessibility integration, or shell support. **Backwards search now exists** as `find_previous_exact(query, from_byte)`, returning the last match ending at or before an exclusive bound, differentially tested against `str::rfind` at every UTF-8 boundary of a mixed-UTF-8/CRLF fixture plus a needle that straddles a leaf boundary. It scans forward from the start of the relevant piece and keeps the last match, so it is O(document) in the worst case; a genuinely backward-scanning implementation is still owed. Wrapping remains undesigned because whether it belongs in the model or the shell is an open decision. A single long line returns a large byte range descriptor; renderers must request its text through the bounded window API. Do not claim the shipping editor supports large documents on the basis of this model.

## Representative scale and provisional budgets

Use identical deterministic UTF-8 corpora at these logical source sizes:

| Size | Purpose | Status |
| --- | --- | --- |
| 64 KiB | Compatibility baseline (the shell's old ceiling) | Shell supported; model benchmarked |
| 1 MiB | Medium-document design target | Model prototype exercised; not shell-integrated |
| 10 MiB | Large-document design target | Model prototype exercised; shell holds it as a single `String`, not as pieces |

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
5. **Thin GPUI adapter.** Contract written (below); not implemented. The adapter must supply render/query windows from the store, retain global selection separately, and keep native text-input/accessibility slices bounded. Instrument bytes requested/materialized by the adapter so tests can prove that painting a viewport does not flatten the document.

The prototype does not prove that a vector of pieces meets interactive latency goals. A flat piece vector makes edits and index rebuilds O(number of pieces); measurements must decide whether the first integrated implementation needs a balanced tree immediately.

## §5. The bounded adapter contract

This is what integration must satisfy. It is written against the code that exists on `main` today, and its purpose is to name every place where the shell currently assumes it can hold the whole document.

### What the shell actually asks for today

`MarkdownDraft::as_markdown()` is called 87 times in `gpui-core-check`, but **73 of those are test assertions**. Only **14 production sites** exist, and they are the real contract surface. They fall into five kinds:

| Kind | Sites | What they need | Bounded replacement |
| --- | --- | --- | --- |
| Bounded window | `PreviewWindow::from_start`/`ending_at_draft_tail`/`text`, `clamp_selection_to_preview_bytes`, newline-detection | A ≤4 KiB slice at absolute byte offsets, plus char-boundary adjustment at both ends | Already expressible: `ChunkedSource::copy_window` + `is_char_boundary` |
| Geometry | `native_text_summary`, `text_input_length`, caret/selection bounds | Total UTF-16 length and offsets — counts only, never content | `len_utf16`, `byte_offset_to_utf16`, `utf16_range_to_bytes` |
| Search | Find next/previous | Exact match over the document | `find_next_exact`, `find_previous_exact` |
| **Transfer boundary** | `create_protected`, `save_protected`, `sync_protected_draft`, export, import | The whole document as one `String` | **Not eliminable without changing `Store`** (below) |
| Equality/identity | import-confirmation, dirty comparison | "is the buffer still what it was" | A revision counter, not text comparison |

The last two rows are why this is a contract and not a mechanical swap.

**Correction, found while implementing this:** the two equality sites are *not*
the same problem. The dirty check compares one buffer against its own earlier
state, which a revision counter answers. The import confirmation compares two
*different* documents, which a counter cannot answer — two independently loaded
documents can share a revision number and differ, or differ in revision and be
identical. That site needed a different primitive: `contents_equal`, which
compares length and then equal-width bounded windows, so it is O(n) in 4 KiB
allocations rather than one allocation of the document. Both primitives exist;
`revision` is for "the same buffer changed", `contents_equal` is for "these are
two buffers, are they the same text". A single counter would have been silently
wrong at the import prompt.

### The four elements

1. **A view accessor with a mandatory bound.** `fn window(&self, start: usize, limit: usize) -> Result<String, …>` and `fn nearest_boundary(&self, byte: usize, bias: BoundaryBias) -> usize`. No method may return the document as one `&str`. `copy_window` already does the first; `nearest_boundary` generalises the `while !source.is_char_boundary(…)` loops that appear at four call sites today.

   The window returns an **owned `String`**, not `&str`, because a piece table cannot lend a contiguous slice across leaves. For `MarkdownDraft` — which holds one `String` — that is a throughput regression against the free `as_markdown()` borrow, paid knowingly in exchange for an interface both backings can satisfy. It is bounded by 4 KiB, not by document length.

2. **Counts without content.** `len_bytes`, `len_utf16`, and offset conversions. These exist.

3. **A revision counter, not text equality.** Today `is_dirty` and the import-confirmation both compare whole strings. The adapter must expose a monotonically increasing revision that changes on every accepted edit, so "unchanged since X" is a counter comparison. This also fixes a latent cost: the import confirmation currently allocates the entire document to answer a boolean.

4. **An explicit, named transfer point.** Creating or saving a protected document hands the whole text to `Store`. The adapter must not pretend otherwise. Two options, and the choice is a product decision, not an implementation detail:
   - **(a) Bounded-write API.** `Store` gains create/save paths that accept a chunk iterator with a known total length, so a 10 MiB save streams. This is the only option that keeps "no whole-document `String` in edit/search/paint paths" true end to end, and it is a change to the store, not the editor.
   - **(b) Declare the transfer point.** `Store` keeps its `String` API; the adapter exposes `fn flatten_for_transfer(&self) -> String` whose doc comment says it is the single sanctioned full materialization, callable only on an explicit create/save, and instrumented so a test fails if it is called from a paint or edit path.
   Option (a) is the honest long-term answer. Option (b) is acceptable **only** with the instrumentation, because without it the constraint becomes an unenforced comment.

### Budgets the adapter must report

Reusing `ViewportFrame`'s existing instrumentation (`requested_source_bytes`, `materialized_bytes`) and extending it to the native-text and accessibility paths:

- every payload handed to GPUI or AccessKit is ≤4 KiB;
- total bytes materialized for one paint is proportional to viewport plus overscan, not to document length;
- a paint or edit path performs zero full-document materializations — asserted, not asserted-by-comment. `gpui-core-check` now has `transfer_boundary_tests`, which checks the shell's own source: every call to `flatten_for_transfer`, `full_text`, or `contents_equal` must sit in an allowlisted named transfer point, and none may appear in `render`, `text_for_range`, `replace_and_mark_text_in_range`, `selected_text_range`, `text_length_utf16`, or `text_input_editable_range`. **It is a lexical check on source text, not a call graph.** It catches the realistic mistake — reaching for the whole document inside an event handler — and would not catch a call routed through a callback or trait object. Two self-checks keep it honest: the accessor sweep must find calls, and each entry-point name must still exist, so a rename cannot leave it covering nothing. The second one immediately caught a wrong entry-point name I had written;
- selection and composition are held globally as offsets and never derived by materializing text.

### Sequencing

1. **Done.** Adapter interface + revision counter against `MarkdownDraft`, with the 14 production call sites converted. This was a refactor with no behaviour change and no new capability.
2. **Done.** `MarkdownDraft` now backs onto `ChunkedSource`; `as_markdown()` is deleted rather than narrowed, because it had no callers left. Consequences worth knowing:

   - **The 10 MiB up-front reservation is gone.** The old draft held `String::with_capacity(MAX_MARKDOWN_DRAFT_BYTES)` from construction, so an empty draft cost 10 MiB. A test asserted that reservation; it now asserts an empty draft retains no backing storage.
   - **`text_for_utf16_range` returns `String`, not `&str`** — a piece table cannot lend a contiguous slice across leaves. All three callers already accepted an owned value.
   - **The `&str` navigation helpers are deleted** and the differential tests now cover the production path. Their reference implementations moved into the test module, re-derived from `unicode_segmentation` and `str` primitives so they cannot drift with the code under test.
   - **One revision counter**, on the piece table, rather than a second one on the draft that could fall out of sync.

   The plan said "leave the 73 test sites alone." That was wrong for the reason above, and the enforcement step came first instead. Two regressions were introduced by the swap itself and caught by tests that already existed, not by reading the diff: `window_or_empty` fell back to `""` for ranges over the 4 KiB window cap, which silently emptied every large undo record *and* stopped those records consuming the history budget; and the wraparound search re-found the occurrence it started from, because whole-document search lacks the `[..start)` / `[end..]` split the `&str` version had for free.

   **No benchmark is claimed.** Removing the reservation should cut resident cost at rest substantially, but the hosted performance artifacts remain uninspected and unreachable from this sandbox (items 1-2 above), so the numbers are not evidence.

3. **Costed, not decided.** With the store now holding one saved copy plus at most one draft, option (a) was examined against the actual format code rather than in the abstract:

   - `Store::text()` returns `&str` borrowed from `format::Session`, which keeps `text: String`. That single copy is structural: `verify_unchanged` compares against `self.state`, but `save_appended` compares the draft to `session.text()`, so the text must be resident to answer "did anything change". It is already the session's own state, not a second materialisation, so (a) would not remove it.
   - `format::write_document` already walks `split_segments(text)` — bounded segments — and seals one record per segment. The **writer is already streaming over a `&str`**. What (a) changes is the *input*: `write_document(passphrase, text: &str)` becomes a chunk iterator, and `Session`'s internal `String` becomes a `ChunkedSource`.
   - `Session::append` takes `more: &str` and re-seals; the append path is already incremental where it matters.

   **Correction:** the earlier estimate that (a) needed only two crate-internal signature changes was too low. `Session::text() -> &str` requires contiguous storage; streaming from the piece table would require either propagating mutable draft access through approximately 17 shell helpers and affected tests, or duplicating the chunked read API. Compaction and passphrase changes also need the saved plaintext for re-sealing. The 4 KiB accessibility smoke limit should be investigated separately: it is not yet established whether it is intentional or an artifact of the preview window. This remains deferred pending a hardware-backed decision.

   Option (a) is a correctness-sensitive change, not a small signature-only refactor. It is **not** done here, and the reason is evidential rather than technical — it buys nothing observable that (b) plus the `transfer_boundary_tests` guard does not already buy, and it cannot be justified without the resident-cost numbers that items 1–2 still cannot produce from this sandbox. Doing it blind would be a large correctness-sensitive change to the crypto-adjacent write path in exchange for an unmeasured claim.

   What *was* done, because it needed no measurement: the store stopped holding the document three times. `saved_text: String` was always `session.text().to_string()`, so it was deleted outright rather than narrowed.

**Measured 2026-12-13 (owner hardware; full tables and corrections in `LOCAL-QUALIFICATION.md`).** At 10 MiB−4 KiB: in-memory `Session::append` 41–47 ms (the protected-save path, *not* a UI keystroke — draft-model single-byte edits measure p50 0.183 ms at the same size); ordinary save 39 ms (tmpfs) / 58 ms (btrfs); compaction 56/89 ms; passphrase change 316 ms. Direct component measures: Argon2id ~225–264 ms, whole-file publish 5 ms (tmpfs) / 45 ms (btrfs), sealing ~0.004 ms/record, file clone ~1 ms. The append remainder is consistent with `commit_appended`'s whole-file re-verification scan being the major cost — estimated by subtraction across processes, not isolated; no "~5× improvement" is claimed. RSS is a process high-water mark with the Argon2 arena already resident (floor ~67.6 MiB at every size), so per-phase memory savings from removing copies are **not** established by these numbers. **Decision: not (a) now** — on the weaker, honest grounds that no interactive-latency problem is demonstrated (draft edits are sub-ms) and the dominant measured save costs (Argon2id, publish, estimated scan) are ones (a) does not remove. Isolate the scan and measure end-to-end UI edits before choosing any optimization. Option (b) stands.

**Accessibility 4 KiB, investigated the same day (follow-up test added on review):** intentional bound, preview-window presentation. `MAX_NATIVE_TEXT_QUERY_BYTES` caps every GPUI/AccessKit payload (the §5 budget above); the AT-SPI value is the current preview window's text with window-local offsets, never the document. The limit smoke's 4,095-byte fixture fits exactly one window, which is why it presents as a document limit. Two focused tests now pin the keystroke behaviour: crossing global byte 4096 in a >8 KiB draft inserts, advances, and backspaces back below (two backspaces — one only reaches exactly 4096); and in the smoke's exact full-window fixture, dispatched `z` at the window's end is **accepted**, the window shifts by one, and the payload stays ≤4 KiB. The smoke's refusal therefore does not reproduce through dispatched keystrokes; whether the native X11/IME path refuses (which would make it a path-specific, potentially user-visible restriction) or also accepts (making the smoke's expectation wrong) is undetermined locally — no Xvfb/xdotool on the measuring machine, CI verdict pending at review. No screen-reader claim is made.

The order still matters for the same reason: doing the swap first would have produced the 66-site rewrite this contract exists to avoid, and the 87-site count above shows it was even larger than estimated.

## Required regression evidence

- Property tests for byte <-> UTF-16 conversions at and across 4 KiB leaf boundaries, including supplementary characters and combining sequences.
- Edit, undo, and redo on both sides of leaf boundaries; assert source equivalence and that text bytes copied by an edit are limited to replacement plus the configured history budget.
- Search hits that straddle leaves, unique-hit wraparound, and a no-match scan; assert bounded carry and zero whole-document materializations.
- Render/window requests at the head, middle, and tail of 1 MiB and 10 MiB sources; assert each GPUI payload <= 4 KiB and total requested source bytes track the visible viewport/overscan, not document length.
- Line virtualization with CRLF at a leaf boundary, newline-dense content, a trailing newline, an empty source, and a single very long line; assert the returned line range is correct and the number of visited/rendered lines is bounded by viewport plus overscan.
- Repeat the existing 64 KiB X11/Xvfb regression unchanged. Any later Wayland, physical-input, or screen-reader qualification must be a distinct test and claim.

## Immediate sequence

1. Inspect the `holonomy-v7-text-window-performance-baseline` artifact from successful post-merge run [48368804131](https://github.com/c4us4l1ty/holonomy/actions/runs/48368804131) and compare observed p95/allocation rows with the provisional budgets, keeping PR #242's bounded `MarkdownDraft` measurements separate. GitHub lists artifact ID `16315604763` (2,980 bytes; SHA-256 `fb04f787d46ecede8ce726112cf8883de87f27ffe949e79b30b0fe826902f273`), but download and run-log requests return EOF at Actions storage redirects. **Retried 2026-12-12 against run [48972994564](https://github.com/c4us4l1ty/holonomy/actions/runs/48972994564) (artifact ID `16616662060`): `gh run download` and a direct `curl` to the artifact URL both fail the same way, because the sandbox may only reach an allowlisted set of hosts and Actions artifact storage is not among them. This is an environment limit, not a transient failure, so it cannot be worked around from here.** Obtain an accessible copy — from a machine with ordinary internet access — before quoting numbers or comparing rows. Note also that `draft_baseline` now benchmarks at 10 MiB rather than 64 KiB, so any post-PR-#273 numbers cover a different draft size than the earlier rows.
2. Repeat the 64 KiB/1 MiB/10 MiB matrix on a declared same-machine reference runner before setting timing gates; retain the hosted data as exploratory only.
3. PR [#245](https://github.com/c4us4l1ty/holonomy/pull/245) added deterministic differential coverage for short mixed-UTF-8/CR/LF inputs, UTF-16 mapping, search, windows, edits, empty/trailing-newline/long-line cases, and Unicode/CRLF preservation through compaction. Hosted PR check [48729564796](https://github.com/c4us4l1ty/holonomy/actions/runs/48729564796) and post-merge `main` run [48730390316](https://github.com/c4us4l1ty/holonomy/actions/runs/48730390316) passed formatting, compilation, tests, and the existing Linux checks. These tests provide model-correctness evidence, not timing or GPUI-frame evidence. Decide from reviewed measurements—not these tests—whether the flat piece vector is adequate or needs a balanced tree.
4. **Model-layer viewport adapter implemented; GPUI shell integration still open.** `crates/text-window/src/viewport_adapter.rs` adds a read-only `ViewportAdapter` over `ChunkedSource`. `frame(first_visible_line, visible_lines, overscan_lines)` requests only viewport-plus-overscan line ranges and materialises them as ordered segments, each strictly ≤4 KiB (`CHUNKED_SOURCE_QUERY_BYTES`). A long logical line is split across adjacent, contiguous, byte-range-tagged segments; blank lines survive as empty segments. It records `requested_source_bytes` and `materialized_bytes` per frame so tests assert a viewport read is proportional to viewport size, not document length: unit tests cover an empty source (one empty line), 20 000-byte and multi-byte long-line splitting at UTF-8 boundaries, blank-line preservation, the 512-descriptor budget rejection, multi-leaf line coverage, and a ~10 MiB source whose mid-document viewport asks for ≤ the 42-line byte span. The chunked-source baseline adds a `viewport_frame_copy` timing/allocation probe. Hosted run [48744693362](https://github.com/c4us4l1ty/holonomy/actions/runs/48744693362) passed formatting, `cargo test --locked`, benchmarks, and the existing Linux checks; its first attempt hit the known-flaky GTK `.txt`-selection portal smoke and passed on re-run. This is the model half only: the adapter is **not** wired into the GPUI shell, produces no laid-out/render payloads, and asserts no latency. Shell frame integration, GPUI-frame byte instrumentation, and reviewed timing values remain open.
5. Close accessibility, scrolled IME, and additional platform gaps as separate evidence slices; do not expand X11/Xvfb claims.
6. **Implement the §5 adapter interface against `MarkdownDraft` first**, converting the 14 production `as_markdown()` sites and leaving the 73 test sites alone. That refactor adds no capability; it makes "no whole-document accessor" enforceable and turns the eventual `ChunkedSource` swap into a backing-store change rather than a shell rewrite. Deciding option (a) versus (b) at the transfer boundary is a separate PR after it.
