use super::{matches_filters, split_utime, Filters, Storage};
use crate::error::Result;
use crate::util::now;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::sync::Mutex;

/// Keeps the most recent datasets in memory.
///
/// A good default for a long-running server during development: nothing to
/// clean up, and data is gone when the process stops.
pub struct MemoryStorage {
    max_entries: usize,
    entries: Mutex<VecDeque<(String, Value)>>,
}

impl Default for MemoryStorage {
    fn default() -> Self {
        Self::new(100)
    }
}

impl MemoryStorage {
    /// Keeps at most `max_entries` datasets, dropping the oldest first.
    pub fn new(max_entries: usize) -> Self {
        Self {
            max_entries: max_entries.max(1),
            entries: Mutex::new(VecDeque::new()),
        }
    }

    fn entries(&self) -> std::sync::MutexGuard<'_, VecDeque<(String, Value)>> {
        self.entries.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn len(&self) -> usize {
        self.entries().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl Storage for MemoryStorage {
    fn save(&self, id: &str, data: &Value) -> Result<()> {
        let mut entries = self.entries();
        entries.retain(|(existing, _)| existing != id);
        entries.push_back((id.to_owned(), data.clone()));
        while entries.len() > self.max_entries {
            entries.pop_front();
        }
        Ok(())
    }

    fn get(&self, id: &str) -> Result<Value> {
        Ok(self
            .entries()
            .iter()
            .find(|(existing, _)| existing == id)
            .map_or_else(|| json!({}), |(_, data)| data.clone()))
    }

    fn find(&self, filters: &Filters, max: usize, offset: usize) -> Result<Vec<Value>> {
        let (utime, filters) = split_utime(filters);
        Ok(self
            .entries()
            .iter()
            .rev()
            .filter_map(|(_, data)| data.get("__meta"))
            .filter(|meta| utime.is_none_or(|t| meta["utime"].as_f64().unwrap_or(0.0) > t))
            .filter(|meta| matches_filters(meta, &filters))
            .skip(offset)
            .take(max)
            .cloned()
            .collect())
    }

    fn clear(&self) -> Result<()> {
        self.entries().clear();
        Ok(())
    }

    fn prune(&self, hours: u64) -> Result<()> {
        let cutoff = now() - hours as f64 * 3600.0;
        self.entries()
            .retain(|(_, data)| data["__meta"]["utime"].as_f64().is_none_or(|t| t > cutoff));
        Ok(())
    }
}
