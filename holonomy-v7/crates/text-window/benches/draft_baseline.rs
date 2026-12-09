use holonomy_v7_text_window::{MAX_MARKDOWN_DRAFT_BYTES, MarkdownDraft};
use std::hint::black_box;
use std::time::Instant;

const QUERY_WINDOW_BYTES: usize = 4 * 1024;
const WARMUP_ITERATIONS: usize = 20;
const ITERATIONS: usize = 200;
const DOCUMENT_SIZES: [usize; 3] = [1024, 16 * 1024, MAX_MARKDOWN_DRAFT_BYTES];

fn main() {
    let cpu = cpu_model();
    println!(
        "{{\"type\":\"meta\",\"arch\":\"{}\",\"os\":\"{}\",\"cpu\":\"{}\",\"warmup_iterations\":{},\"iterations\":{},\"query_window_bytes\":{}}}",
        std::env::consts::ARCH,
        std::env::consts::OS,
        cpu,
        WARMUP_ITERATIONS,
        ITERATIONS,
        QUERY_WINDOW_BYTES
    );

    for size in DOCUMENT_SIZES {
        benchmark_document(size);
    }
}

fn benchmark_document(size_bytes: usize) {
    let source = source_with_size(size_bytes);
    let utf16_len = source.encode_utf16().count();
    let mut draft = MarkdownDraft::from_markdown(&source).expect("fixture fits the draft cap");

    report(
        size_bytes,
        "bounded_native_query_slice",
        measure(|| {
            let (actual, text) = draft
                .text_for_utf16_range(0..utf16_len, QUERY_WINDOW_BYTES)
                .expect("full-document query is valid and returned as a bounded window");
            black_box((actual, text));
        }),
    );

    draft.set_selection_utf16(0.."needle".len()).unwrap();
    report(
        size_bytes,
        "search_miss_full_scan",
        measure(|| {
            black_box(draft.find_next_selected_text());
        }),
    );

    report(
        size_bytes,
        "byte_to_utf16_eof",
        measure(|| {
            black_box(draft.byte_offset_to_utf16(size_bytes).unwrap());
        }),
    );

    report(
        size_bytes,
        "line_start_lookup_from_eof",
        measure(|| {
            draft.set_selection_utf16(utf16_len..utf16_len).unwrap();
            draft.move_selection_to_line_boundary(false, false);
            black_box(draft.selection_utf16());
        }),
    );

    let edit_offset = size_bytes / 2;
    let mut replacement = false;
    report(
        size_bytes,
        "single_byte_edit",
        measure(|| {
            let value = if replacement { "x" } else { "y" };
            replacement = !replacement;
            draft
                .replace_utf16_range(edit_offset..edit_offset + 1, value)
                .unwrap();
            black_box(draft.len_bytes());
        }),
    );
}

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

fn report(size_bytes: usize, operation: &str, (p50, p95, max): (u128, u128, u128)) {
    println!(
        "{{\"type\":\"sample\",\"size_bytes\":{},\"operation\":\"{}\",\"p50_ns\":{},\"p95_ns\":{},\"max_ns\":{}}}",
        size_bytes, operation, p50, p95, max
    );
}

fn source_with_size(size_bytes: usize) -> String {
    let mut source = String::with_capacity(size_bytes);
    source.push_str("needle\n");
    while source.len().saturating_add(80) <= size_bytes {
        source.push_str(&"x".repeat(79));
        source.push('\n');
    }
    source.push_str(&"x".repeat(size_bytes - source.len()));
    source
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
