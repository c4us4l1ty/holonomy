//! Allocation probe, not a latency or RSS benchmark. The comparison deliberately
//! adds two held full-file clones to the same new save as a model of the old
//! source/adoption copies; it is not a measurement of the old implementation.
use holonomy_v7_wavefunction_format::{Session, write_document};
use std::hint::black_box;

#[global_allocator]
static ALLOCATOR: allocation_probe::TrackingAllocator = allocation_probe::TrackingAllocator;

fn main() {
    let text = "x".repeat(1024 * 1024);
    let bytes = write_document(b"probe", &text).unwrap();
    let mut normal = Session::unlock(b"probe", &bytes).unwrap();
    let mut modeled = Session::unlock(b"probe", &bytes).unwrap();
    let threshold = bytes.len();
    let (_, peak, count) = allocation_probe::measure_peak(threshold, || {
        black_box(normal.append("!").unwrap());
    });
    let (_, modeled_peak, modeled_count) = allocation_probe::measure_peak(threshold, || {
        let source_copy = black_box(modeled.bytes().to_vec());
        let adoption_copy = black_box(modeled.append("!").unwrap().to_vec());
        black_box((&source_copy, &adoption_copy));
    });
    assert!(modeled_count >= count + 2);
    println!(
        "{{\"ciphertext_bytes\":{},\"full_size_allocations\":{},\"peak_extra_live_bytes\":{},\"modeled_two_copy_allocations\":{},\"modeled_two_copy_peak_extra_live_bytes\":{}}}",
        threshold, count, peak, modeled_count, modeled_peak
    );
}

mod allocation_probe {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::sync::atomic::{AtomicUsize, Ordering};

    static LARGE_ALLOCS: AtomicUsize = AtomicUsize::new(0);
    static THRESHOLD: AtomicUsize = AtomicUsize::new(usize::MAX);
    static LIVE_BYTES: AtomicUsize = AtomicUsize::new(0);
    static PEAK_BYTES: AtomicUsize = AtomicUsize::new(0);

    pub struct TrackingAllocator;

    // SAFETY: All allocation calls delegate to `System`; the wrapper only tracks
    // sizes provided by the `GlobalAlloc` contract and never dereferences pointers.
    unsafe impl GlobalAlloc for TrackingAllocator {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            if layout.size() >= THRESHOLD.load(Ordering::Relaxed) {
                LARGE_ALLOCS.fetch_add(1, Ordering::Relaxed);
            }
            let pointer = unsafe { System.alloc(layout) };
            if !pointer.is_null() {
                record_allocation(layout.size());
            }
            pointer
        }

        unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
            if layout.size() >= THRESHOLD.load(Ordering::Relaxed) {
                LARGE_ALLOCS.fetch_add(1, Ordering::Relaxed);
            }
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
            if new_size >= THRESHOLD.load(Ordering::Relaxed) {
                LARGE_ALLOCS.fetch_add(1, Ordering::Relaxed);
            }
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

    pub fn measure_peak<T>(threshold: usize, operation: impl FnOnce() -> T) -> (T, usize, usize) {
        let baseline = LIVE_BYTES.load(Ordering::Acquire);
        PEAK_BYTES.store(baseline, Ordering::Release);
        LARGE_ALLOCS.store(0, Ordering::Relaxed);
        THRESHOLD.store(threshold, Ordering::Relaxed);
        let value = operation();
        THRESHOLD.store(usize::MAX, Ordering::Relaxed);
        let count = LARGE_ALLOCS.load(Ordering::Relaxed);
        let peak = PEAK_BYTES.load(Ordering::Acquire);
        (value, peak.saturating_sub(baseline), count)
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
