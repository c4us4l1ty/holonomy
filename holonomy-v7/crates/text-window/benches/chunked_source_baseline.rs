use holonomy_v7_text_window::chunked_source::{
    CHUNKED_SOURCE_LEAF_BYTES, CHUNKED_SOURCE_QUERY_BYTES, ChunkedSource, MAX_CHUNKED_SOURCE_BYTES,
};
use holonomy_v7_text_window::viewport_adapter::ViewportAdapter;
use std::hint::black_box;
#[cfg(not(feature = "allocation-probe"))]
use std::time::Instant;

#[cfg(feature = "allocation-probe")]
#[global_allocator]
static ALLOCATOR: allocation_probe::TrackingAllocator = allocation_probe::TrackingAllocator;

fn main() {
    #[cfg(feature = "allocation-probe")]
    run_allocation_baseline();
    #[cfg(not(feature = "allocation-probe"))]
    run_timing_baseline();
}

#[cfg(not(feature = "allocation-probe"))]
const WARMUP_ITERATIONS: usize = 20;
#[cfg(not(feature = "allocation-probe"))]
const ITERATIONS: usize = 200;
const DOCUMENT_SIZES: [usize; 3] = [64 * 1024, 1024 * 1024, MAX_CHUNKED_SOURCE_BYTES];
const NO_MATCH_QUERY: &str = "__holonomy_no_match_7f4c__";

#[cfg(not(feature = "allocation-probe"))]
fn run_timing_baseline() {
    println!(
        "{{\"type\":\"meta\",\"arch\":\"{}\",\"os\":\"{}\",\"cpu\":\"{}\",\"warmup_iterations\":{},\"iterations\":{},\"leaf_bytes\":{},\"query_window_bytes\":{}}}",
        std::env::consts::ARCH,
        std::env::consts::OS,
        cpu_model(),
        WARMUP_ITERATIONS,
        ITERATIONS,
        CHUNKED_SOURCE_LEAF_BYTES,
        CHUNKED_SOURCE_QUERY_BYTES
    );

    for size_bytes in DOCUMENT_SIZES {
        for (shape, pattern) in [
            (
                "mixed_lines",
                "# Café 🙂\r\nParagraph with e\u{301}, tabs\t, and punctuation.\n",
            ),
            ("long_line", "unbroken🙂"),
            ("newline_dense", "\n"),
        ] {
            benchmark_source(size_bytes, shape, pattern);
        }
    }
}

#[cfg(feature = "allocation-probe")]
fn run_allocation_baseline() {
    println!(
        "{{\"type\":\"meta\",\"mode\":\"allocation_probe\",\"arch\":\"{}\",\"os\":\"{}\",\"cpu\":\"{}\",\"leaf_bytes\":{},\"query_window_bytes\":{}}}",
        std::env::consts::ARCH,
        std::env::consts::OS,
        cpu_model(),
        CHUNKED_SOURCE_LEAF_BYTES,
        CHUNKED_SOURCE_QUERY_BYTES
    );

    for size_bytes in DOCUMENT_SIZES {
        for (shape, pattern) in [
            (
                "mixed_lines",
                "# Café 🙂\r\nParagraph with e\u{301}, tabs\t, and punctuation.\n",
            ),
            ("long_line", "unbroken🙂"),
            ("newline_dense", "\n"),
        ] {
            let source = source_with_shape(size_bytes, pattern);
            let (chunked, from_str_peak) = allocation_probe::measure_peak(|| {
                ChunkedSource::from_text(&source).expect("fixture fits the 10 MiB cap")
            });
            report_allocation(shape, size_bytes, "from_str_load", from_str_peak);

            let (streamed, from_reader_peak) = allocation_probe::measure_peak(|| {
                ChunkedSource::from_reader(std::io::Cursor::new(source.as_bytes()))
                    .expect("fixture fits the 10 MiB cap")
            });
            report_allocation(shape, size_bytes, "streaming_load", from_reader_peak);
            drop(streamed);

            let mut window_start = size_bytes / 2;
            while !source.is_char_boundary(window_start) {
                window_start -= 1;
            }
            let (_, window_peak) = allocation_probe::measure_peak(|| {
                let window = chunked
                    .copy_window(window_start, CHUNKED_SOURCE_QUERY_BYTES)
                    .expect("middle window is valid and bounded");
                black_box(window);
            });
            report_allocation(shape, size_bytes, "bounded_window_copy", window_peak);

            let (_, mapping_peak) = allocation_probe::measure_peak(|| {
                black_box(chunked.byte_offset_to_utf16(window_start).unwrap());
            });
            report_allocation(shape, size_bytes, "byte_to_utf16_mapping", mapping_peak);

            let (_, viewport_peak) = allocation_probe::measure_peak(|| {
                let adapter = ViewportAdapter::new(&chunked);
                let frame = adapter
                    .frame(chunked.line_count() / 2, 40, 8)
                    .expect("mid-document viewport is bounded");
                black_box((frame.materialized_bytes, frame.requested_source_bytes));
            });
            report_allocation(shape, size_bytes, "viewport_frame_copy", viewport_peak);

            let (_, line_peak) = allocation_probe::measure_peak(|| {
                black_box(chunked.line_range(chunked.line_count() / 2).unwrap());
            });
            report_allocation(shape, size_bytes, "line_range_lookup", line_peak);

            let (_, search_peak) = allocation_probe::measure_peak(|| {
                black_box(
                    chunked
                        .find_next_exact(NO_MATCH_QUERY, 0)
                        .expect("bounded exact search succeeds"),
                );
            });
            report_allocation(shape, size_bytes, "exact_search_no_match", search_peak);

            let mut probe = chunked.clone();
            let (_, edit_peak) = allocation_probe::measure_peak(|| {
                probe
                    .replace_range(0..1, "z")
                    .expect("same-length edit succeeds");
                black_box(probe.len_bytes());
            });
            report_allocation(shape, size_bytes, "single_byte_edit", edit_peak);
        }
    }
}

#[cfg(feature = "allocation-probe")]
fn report_allocation(shape: &str, size_bytes: usize, operation: &str, peak_extra_bytes: usize) {
    println!(
        "{{\"type\":\"allocation\",\"shape\":\"{}\",\"size_bytes\":{},\"operation\":\"{}\",\"peak_extra_live_bytes\":{}}}",
        shape, size_bytes, operation, peak_extra_bytes
    );
}

#[cfg(not(feature = "allocation-probe"))]
fn benchmark_source(size_bytes: usize, shape: &str, pattern: &str) {
    let source = source_with_shape(size_bytes, pattern);
    assert_eq!(source.len(), size_bytes, "fixture has exact byte length");
    assert!(!source.contains(NO_MATCH_QUERY), "search query is absent");
    let mut chunked = ChunkedSource::from_text(&source).expect("fixture fits the 10 MiB cap");
    assert_eq!(chunked.len_bytes(), size_bytes);
    assert!(
        chunked
            .find_next_exact(NO_MATCH_QUERY, 0)
            .unwrap()
            .is_none(),
        "no-match fixture must exercise the full scan"
    );

    println!(
        "{{\"type\":\"fixture\",\"shape\":\"{}\",\"size_bytes\":{},\"pieces\":{},\"retained_backing_bytes\":{},\"line_index_entries\":{},\"line_count\":{},\"max_leaf_bytes\":{}}}",
        shape,
        size_bytes,
        chunked.piece_count(),
        chunked.retained_backing_bytes(),
        chunked.line_index_entry_count(),
        chunked.line_count(),
        chunked.max_backing_leaf_bytes()
    );

    let mut window_start = size_bytes / 2;
    while !source.is_char_boundary(window_start) {
        window_start -= 1;
    }
    report(
        shape,
        size_bytes,
        "bounded_window_copy",
        measure(|| {
            let window = chunked
                .copy_window(window_start, CHUNKED_SOURCE_QUERY_BYTES)
                .expect("middle window is valid and bounded");
            black_box(window);
        }),
    );
    report(
        shape,
        size_bytes,
        "byte_to_utf16_mapping",
        measure(|| {
            black_box(chunked.byte_offset_to_utf16(window_start).unwrap());
        }),
    );
    report(
        shape,
        size_bytes,
        "viewport_frame_copy",
        measure(|| {
            let adapter = ViewportAdapter::new(&chunked);
            let frame = adapter
                .frame(chunked.line_count() / 2, 40, 8)
                .expect("mid-document viewport is bounded");
            black_box((frame.materialized_bytes, frame.requested_source_bytes));
        }),
    );
    report(
        shape,
        size_bytes,
        "line_range_lookup",
        measure(|| {
            black_box(chunked.line_range(chunked.line_count() / 2).unwrap());
        }),
    );
    report(
        shape,
        size_bytes,
        "exact_search_no_match",
        measure(|| {
            black_box(
                chunked
                    .find_next_exact(NO_MATCH_QUERY, 0)
                    .expect("bounded exact search succeeds"),
            );
        }),
    );

    let mut replacement_is_x = true;
    report(
        shape,
        size_bytes,
        "single_byte_edit",
        measure(|| {
            let replacement = if replacement_is_x { "x" } else { "y" };
            replacement_is_x = !replacement_is_x;
            chunked
                .replace_range(0..1, replacement)
                .expect("same-length edit stays within source limit");
            black_box(chunked.len_bytes());
        }),
    );
}

fn source_with_shape(size_bytes: usize, pattern: &str) -> String {
    let mut source = String::with_capacity(size_bytes);
    while source.len().saturating_add(pattern.len()) <= size_bytes {
        source.push_str(pattern);
    }
    source.push_str(&"x".repeat(size_bytes - source.len()));
    source
}

#[cfg(not(feature = "allocation-probe"))]
fn measure(mut operation: impl FnMut()) -> (u128, u128, u128) {
    let mut samples = Vec::with_capacity(ITERATIONS);
    for _ in 0..WARMUP_ITERATIONS {
        operation();
    }
    for _ in 0..ITERATIONS {
        let started = Instant::now();
        operation();
        samples.push(started.elapsed().as_nanos());
    }
    samples.sort_unstable();
    let p50 = samples[(samples.len() - 1) * 50 / 100];
    let p95 = samples[(samples.len() - 1) * 95 / 100];
    let max = *samples.last().expect("at least one sample");
    (p50, p95, max)
}

#[cfg(not(feature = "allocation-probe"))]
fn report(shape: &str, size_bytes: usize, operation: &str, (p50, p95, max): (u128, u128, u128)) {
    println!(
        "{{\"type\":\"sample\",\"shape\":\"{}\",\"size_bytes\":{},\"operation\":\"{}\",\"p50_ns\":{},\"p95_ns\":{},\"max_ns\":{}}}",
        shape, size_bytes, operation, p50, p95, max
    );
}

fn cpu_model() -> String {
    let fallback = std::env::consts::ARCH.to_owned();
    let Ok(cpu_info) = std::fs::read_to_string("/proc/cpuinfo") else {
        return fallback;
    };
    let Some(model) = cpu_info.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        (key.trim() == "model name").then_some(value.trim())
    }) else {
        return fallback;
    };
    model
        .chars()
        .filter(|character| {
            character.is_ascii_alphanumeric() || matches!(*character, ' ' | '-' | '_' | '.')
        })
        .collect()
}

#[cfg(feature = "allocation-probe")]
mod allocation_probe {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::sync::atomic::{AtomicUsize, Ordering};

    static LIVE_BYTES: AtomicUsize = AtomicUsize::new(0);
    static PEAK_BYTES: AtomicUsize = AtomicUsize::new(0);

    pub struct TrackingAllocator;

    // SAFETY: All allocation calls delegate to `System`; the wrapper only tracks
    // sizes provided by the `GlobalAlloc` contract and never dereferences pointers.
    unsafe impl GlobalAlloc for TrackingAllocator {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            let pointer = unsafe { System.alloc(layout) };
            if !pointer.is_null() {
                record_allocation(layout.size());
            }
            pointer
        }

        unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
            let pointer = unsafe { System.alloc_zeroed(layout) };
            if !pointer.is_null() {
                record_allocation(layout.size());
            }
            pointer
        }

        unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
            unsafe { System.dealloc(pointer, layout) };
            LIVE_BYTES.fetch_sub(layout.size(), Ordering::AcqRel);
        }

        unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
            let new_pointer = unsafe { System.realloc(pointer, layout, new_size) };
            if !new_pointer.is_null() {
                if new_size >= layout.size() {
                    record_allocation(new_size - layout.size());
                } else {
                    LIVE_BYTES.fetch_sub(layout.size() - new_size, Ordering::AcqRel);
                }
            }
            new_pointer
        }
    }

    pub fn measure_peak<T>(operation: impl FnOnce() -> T) -> (T, usize) {
        let baseline = LIVE_BYTES.load(Ordering::Acquire);
        PEAK_BYTES.store(baseline, Ordering::Release);
        let value = operation();
        let peak = PEAK_BYTES.load(Ordering::Acquire);
        (value, peak.saturating_sub(baseline))
    }

    fn record_allocation(bytes: usize) {
        let current = LIVE_BYTES.fetch_add(bytes, Ordering::AcqRel) + bytes;
        let mut peak = PEAK_BYTES.load(Ordering::Relaxed);
        while current > peak {
            match PEAK_BYTES.compare_exchange_weak(
                peak,
                current,
                Ordering::Release,
                Ordering::Relaxed,
            ) {
                Ok(_) => break,
                Err(actual) => peak = actual,
            }
        }
    }
}
