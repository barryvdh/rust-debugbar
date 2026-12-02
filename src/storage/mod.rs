//! Persistence of collected data, used to open previous requests and to
//! load data for AJAX requests and redirects.

mod file;
mod memory;
#[cfg(feature = "sqlite")]
mod sqlite;

pub use file::FileStorage;
pub use memory::MemoryStorage;
#[cfg(feature = "sqlite")]
pub use sqlite::SqliteStorage;

use crate::error::Result;
use crate::request_id::random_bytes;
use crate::util::fnmatch;
use serde_json::Value;
use std::sync::atomic::{AtomicI64, AtomicU8, Ordering};

/// Filters for [`Storage::find`], matched against the `__meta` of each dataset.
/// Values may contain glob wildcards. The `utime` filter selects datasets newer
/// than the given unix timestamp.
pub type Filters = Vec<(String, String)>;

/// A storage backend for collected data.
pub trait Storage: Send + Sync {
    /// Saves collected data.
    fn save(&self, id: &str, data: &Value) -> Result<()>;

    /// Returns collected data with the specified id, or an empty object.
    fn get(&self, id: &str) -> Result<Value>;

    /// Returns the metadata of saved datasets, newest first.
    fn find(&self, filters: &Filters, max: usize, offset: usize) -> Result<Vec<Value>>;

    /// Deletes all saved data.
    fn clear(&self) -> Result<()>;

    /// Deletes data older than the given number of hours.
    fn prune(&self, hours: u64) -> Result<()>;
}

/// Decides when a storage prunes old data while saving.
pub struct AutoPrune {
    /// Lifetime in hours; negative disables pruning.
    hours: AtomicI64,
    probability: AtomicU8,
}

impl Default for AutoPrune {
    fn default() -> Self {
        Self {
            hours: AtomicI64::new(24),
            probability: AtomicU8::new(5),
        }
    }
}

impl AutoPrune {
    /// Sets the lifetime in hours (`None` disables pruning) and, optionally,
    /// the chance in percent that a save triggers pruning.
    pub fn set(&self, hours: Option<u64>, probability: Option<u8>) {
        self.hours
            .store(hours.map_or(-1, |h| h as i64), Ordering::Relaxed);
        if let Some(probability) = probability {
            self.probability
                .store(probability.clamp(1, 100), Ordering::Relaxed);
        }
    }

    pub fn hours(&self) -> Option<u64> {
        u64::try_from(self.hours.load(Ordering::Relaxed)).ok()
    }

    /// Returns the lifetime in hours when pruning should run now.
    pub fn roll(&self) -> Option<u64> {
        let hours = self.hours()?;
        let roll = u16::from_le_bytes(random_bytes::<2>()) % 100;
        (roll < u16::from(self.probability.load(Ordering::Relaxed))).then_some(hours)
    }
}

/// Splits the `utime` filter off the others.
pub(crate) fn split_utime(filters: &Filters) -> (Option<f64>, Vec<(&str, &str)>) {
    let mut utime = None;
    let mut rest = Vec::new();
    for (key, value) in filters {
        if key == "utime" {
            utime = value.parse::<f64>().ok().filter(|v| *v != 0.0);
        } else {
            rest.push((key.as_str(), value.as_str()));
        }
    }
    (utime, rest)
}

/// Checks the metadata of a dataset against glob filters.
pub(crate) fn matches_filters(meta: &Value, filters: &[(&str, &str)]) -> bool {
    filters.iter().all(|(key, pattern)| match meta.get(*key) {
        Some(Value::String(s)) => fnmatch(pattern, s),
        Some(Value::Null) | None => false,
        Some(other) => fnmatch(pattern, &other.to_string()),
    })
}
