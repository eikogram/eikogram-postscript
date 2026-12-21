use eikogram_postscript_core::tokenize;
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::path::Path;

#[derive(Clone, Copy, Default)]
struct Usage {
    live: usize,
    peak: usize,
}

thread_local! {
    // Const TLS initialization cannot allocate recursively. Only allocations on
    // the measured thread count; the test runner's other threads are excluded.
    static USAGE: Cell<Option<Usage>> = const { Cell::new(None) };
}

fn account(added: usize, removed: usize) {
    let _ = USAGE.try_with(|cell| {
        if let Some(mut usage) = cell.get() {
            usage.live += added;
            usage.peak = usage.peak.max(usage.live);
            usage.live -= removed;
            cell.set(Some(usage));
        }
    });
}

struct CountingAllocator;

// SAFETY: All operations forward the original pointer and layout to System.
// Accounting uses allocation-free thread-local cells and does not alter memory.
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = System.alloc(layout);
        if !ptr.is_null() {
            account(layout.size(), 0);
        }
        ptr
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let ptr = System.alloc_zeroed(layout);
        if !ptr.is_null() {
            account(layout.size(), 0);
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        System.dealloc(ptr, layout);
        account(0, layout.size());
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        let new_ptr = System.realloc(ptr, layout, size);
        if !new_ptr.is_null() {
            // Conservatively count both buffers during a realloc, even when
            // System can resize in place.
            account(size, layout.size());
        }
        new_ptr
    }
}

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

fn measure(f: impl FnOnce()) -> Usage {
    USAGE.with(|cell| cell.set(Some(Usage::default())));
    f();
    USAGE.with(|cell| cell.replace(None).unwrap())
}

fn budget(bytes: usize) -> usize {
    192 * bytes.max(32)
}

fn check(source: &str, name: &str) {
    let usage = measure(|| drop(tokenize(source)));
    assert_eq!(usage.live, 0, "{name}: tokenization leaked allocations");
    assert!(
        usage.peak < budget(source.len()),
        "{name}: peak {} bytes, budget {} for {} input bytes",
        usage.peak,
        budget(source.len()),
        source.len()
    );
    println!(
        "{name}: {} input bytes, {} peak bytes",
        source.len(),
        usage.peak
    );
}

fn corpus(path: &Path) {
    for entry in std::fs::read_dir(path).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            corpus(&path);
        } else if matches!(
            path.extension().and_then(|s| s.to_str()),
            Some("ps" | "eps")
        ) {
            let source = std::fs::read_to_string(&path).unwrap();
            check(&source, path.to_str().unwrap());
        }
    }
}

#[test]
fn peak_allocations_stay_within_budget() {
    // Prove the counter observes an allocation large enough to violate the gate.
    let usage = measure(|| {
        let buffer = vec![0_u8; budget(4096) + 1];
        std::hint::black_box(&buffer);
    });
    assert!(usage.peak > budget(4096));
    assert_eq!(usage.live, 0);

    corpus(Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures"
    )));
    let medium = include_str!("fixtures/upstream/ps2svg/file.ps");
    check(&format!("{medium}\n").repeat(197), "1mb corpus");
    // Single-byte delimiters stress token-vector growth more than prose does.
    check(&"[]".repeat(524_288), "1mb dense delimiters");
}
