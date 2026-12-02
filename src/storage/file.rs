use super::{matches_filters, split_utime, AutoPrune, Filters, Storage};
use crate::error::{DebugBarError, Result};
use crate::util::basename;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// Stores collected data as JSON files in a directory.
pub struct FileStorage {
    dirname: PathBuf,
    auto_prune: AutoPrune,
}

impl FileStorage {
    /// The directory is created on first save.
    pub fn new(dirname: impl AsRef<Path>) -> Self {
        Self {
            dirname: dirname.as_ref().to_path_buf(),
            auto_prune: AutoPrune::default(),
        }
    }

    /// Configures automatic pruning: lifetime in hours (`None` to disable) and
    /// the chance in percent that a save prunes old files.
    pub fn set_auto_prune(&self, hours: Option<u64>, probability: Option<u8>) {
        self.auto_prune.set(hours, probability);
    }

    /// The file a dataset is stored in.
    pub fn make_filename(&self, id: &str) -> PathBuf {
        self.dirname.join(format!("{}.json", basename(id)))
    }

    fn json_files(&self) -> Vec<PathBuf> {
        let Ok(entries) = fs::read_dir(&self.dirname) else {
            return Vec::new();
        };
        entries
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.is_file() && p.extension().is_some_and(|ext| ext == "json"))
            .collect()
    }
}

impl Storage for FileStorage {
    fn save(&self, id: &str, data: &Value) -> Result<()> {
        if !self.dirname.exists() {
            fs::create_dir_all(&self.dirname)?;
            fs::write(self.dirname.join(".gitignore"), "*\n!.gitignore\n")?;
        }
        fs::write(self.make_filename(id), serde_json::to_string(data)?)?;
        if let Some(hours) = self.auto_prune.roll() {
            self.prune(hours)?;
        }
        Ok(())
    }

    fn get(&self, id: &str) -> Result<Value> {
        let filename = self.make_filename(id);
        if !filename.exists() {
            return Ok(json!({}));
        }
        let content = fs::read_to_string(&filename).map_err(|e| {
            DebugBarError::new(format!("Unable to read file {}: {e}", filename.display()))
        })?;
        Ok(serde_json::from_str(&content).unwrap_or_else(|_| json!({})))
    }

    fn find(&self, filters: &Filters, max: usize, offset: usize) -> Result<Vec<Value>> {
        // Ids are time-sortable, so sorting the names gives newest first
        let mut ids: Vec<String> = self
            .json_files()
            .iter()
            .filter_map(|p| p.file_stem().and_then(|s| s.to_str()).map(str::to_owned))
            .collect();
        ids.sort_unstable_by(|a, b| b.cmp(a));

        let (utime, filters) = split_utime(filters);
        let mut results = Vec::new();
        let mut skipped = 0;
        for (i, id) in ids.iter().enumerate() {
            // Without filters the offset can be applied without reading files
            if filters.is_empty() && utime.is_none() && i < offset {
                skipped += 1;
                continue;
            }
            let data = self.get(id)?;
            let Some(meta) = data.get("__meta") else {
                continue;
            };
            if utime.is_some_and(|t| meta["utime"].as_f64().unwrap_or(0.0) <= t) {
                break;
            }
            if matches_filters(meta, &filters) {
                results.push(meta.clone());
            }
            if results.len() + skipped >= max + offset {
                break;
            }
        }
        Ok(results
            .into_iter()
            .skip(offset - skipped)
            .take(max)
            .collect())
    }

    fn clear(&self) -> Result<()> {
        for path in self.json_files() {
            fs::remove_file(path)?;
        }
        Ok(())
    }

    fn prune(&self, hours: u64) -> Result<()> {
        let Some(cutoff) = SystemTime::now().checked_sub(Duration::from_secs(hours * 3600)) else {
            return Ok(());
        };
        for path in self.json_files() {
            let modified = fs::metadata(&path).and_then(|m| m.modified());
            if modified.is_ok_and(|m| m < cutoff) {
                let _ = fs::remove_file(path);
            }
        }
        Ok(())
    }
}
