use super::{lock, CollectorBase, DataCollector, Widgets};
use crate::alloc;
use crate::formatter::format_bytes;
use serde_json::{json, Value};
use std::sync::Mutex;

struct State {
    memory_start: i64,
    peak_usage: i64,
    precision: u32,
}

/// Collects info about memory usage.
///
/// Reports zero unless the [`TrackingAllocator`](crate::alloc::TrackingAllocator)
/// is installed as global allocator.
pub struct MemoryCollector {
    base: CollectorBase,
    state: Mutex<State>,
}

impl Default for MemoryCollector {
    fn default() -> Self {
        Self::new()
    }
}

impl MemoryCollector {
    pub fn new() -> Self {
        Self {
            base: CollectorBase::new(),
            state: Mutex::new(State {
                memory_start: 0,
                peak_usage: 0,
                precision: 0,
            }),
        }
    }

    /// Number of decimals shown in the formatted usage.
    pub fn set_precision(&self, precision: u32) {
        lock(&self.state).precision = precision;
    }

    /// Reports usage relative to the current usage from now on. Call this at the
    /// start of a request on a long-running server.
    pub fn reset_memory_baseline(&self) {
        alloc::reset_peak();
        let mut state = lock(&self.state);
        state.memory_start = alloc::current_usage();
        state.peak_usage = state.memory_start;
    }

    /// Peak usage relative to the baseline, in bytes.
    pub fn peak_usage(&self) -> i64 {
        let state = lock(&self.state);
        state.peak_usage - state.memory_start
    }

    pub fn update_peak_usage(&self) {
        lock(&self.state).peak_usage = alloc::peak_usage();
    }
}

impl DataCollector for MemoryCollector {
    fn name(&self) -> String {
        "memory".into()
    }

    fn collect(&self) -> Value {
        self.update_peak_usage();
        let peak = self.peak_usage();
        let precision = lock(&self.state).precision;
        json!({
            "peak_usage": peak,
            "peak_usage_str": format_bytes(peak, precision),
        })
    }

    fn widgets(&self) -> Widgets {
        vec![(
            "memory".into(),
            json!({
                "icon": "server-cog",
                "tooltip": "Memory Usage",
                "map": "memory.peak_usage_str",
                "default": "'0B'",
            }),
        )]
    }

    fn base(&self) -> Option<&CollectorBase> {
        Some(&self.base)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collects() {
        let c = MemoryCollector::new();
        let data = c.collect();
        assert_eq!(data["peak_usage"], c.peak_usage());
        assert!(data["peak_usage_str"].as_str().unwrap().ends_with('B'));
        assert_eq!(c.widgets()[0].0, "memory");
    }
}
