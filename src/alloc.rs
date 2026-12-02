//! Optional memory tracking.
//!
//! Rust has no built-in way to ask how much memory a program uses. Install the
//! [`TrackingAllocator`] as global allocator to make memory usage available to
//! the [`MemoryCollector`](crate::collectors::MemoryCollector) and the timeline:
//!
//! ```
//! use debugbar::alloc::TrackingAllocator;
//!
//! #[global_allocator]
//! static GLOBAL: TrackingAllocator = TrackingAllocator::system();
//! ```
//!
//! Without it all memory figures are reported as zero.
//!
//! Usage is tracked for the whole process, so on a server handling requests
//! concurrently the figures include allocations made by other requests.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

static CURRENT: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
static INSTALLED: AtomicBool = AtomicBool::new(false);

/// A global allocator wrapper that keeps track of current and peak usage.
pub struct TrackingAllocator<A = System> {
    inner: A,
}

impl TrackingAllocator<System> {
    /// Tracks allocations made through the system allocator.
    pub const fn system() -> Self {
        Self { inner: System }
    }
}

impl<A> TrackingAllocator<A> {
    /// Tracks allocations made through another allocator.
    pub const fn new(inner: A) -> Self {
        Self { inner }
    }
}

fn track_alloc(size: usize) {
    INSTALLED.store(true, Ordering::Relaxed);
    let current = CURRENT.fetch_add(size, Ordering::Relaxed) + size;
    PEAK.fetch_max(current, Ordering::Relaxed);
}

fn track_dealloc(size: usize) {
    CURRENT.fetch_sub(size, Ordering::Relaxed);
}

// SAFETY: every call is forwarded unchanged to the wrapped allocator; only counters are updated.
unsafe impl<A: GlobalAlloc> GlobalAlloc for TrackingAllocator<A> {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = self.inner.alloc(layout);
        if !ptr.is_null() {
            track_alloc(layout.size());
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        self.inner.dealloc(ptr, layout);
        track_dealloc(layout.size());
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let ptr = self.inner.alloc_zeroed(layout);
        if !ptr.is_null() {
            track_alloc(layout.size());
        }
        ptr
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let new_ptr = self.inner.realloc(ptr, layout, new_size);
        if !new_ptr.is_null() {
            track_dealloc(layout.size());
            track_alloc(new_size);
        }
        new_ptr
    }
}

/// Whether the tracking allocator is in use.
pub fn is_tracking() -> bool {
    INSTALLED.load(Ordering::Relaxed)
}

/// Bytes currently allocated (zero without the tracking allocator).
pub fn current_usage() -> i64 {
    CURRENT.load(Ordering::Relaxed) as i64
}

/// Highest number of bytes allocated since the start or the last [`reset_peak`].
pub fn peak_usage() -> i64 {
    PEAK.load(Ordering::Relaxed) as i64
}

/// Resets the peak to the current usage.
pub fn reset_peak() {
    PEAK.store(CURRENT.load(Ordering::Relaxed), Ordering::Relaxed);
}
