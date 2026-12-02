use super::{AutoPrune, Filters, Storage};
use crate::error::{DebugBarError, Result};
use crate::util::now;
use rusqlite::{params_from_iter, types::Value as SqlValue, Connection};
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Mutex;

impl From<rusqlite::Error> for DebugBarError {
    fn from(e: rusqlite::Error) -> Self {
        Self(e.to_string())
    }
}

/// Stores collected data in a SQLite database.
pub struct SqliteStorage {
    conn: Mutex<Connection>,
    table: String,
    auto_prune: AutoPrune,
}

impl SqliteStorage {
    /// Opens (and creates if needed) the database file, using the `debugbar` table.
    pub fn new(filepath: impl AsRef<Path>) -> Result<Self> {
        Self::with_table(filepath, "debugbar")
    }

    /// Opens the database file using a custom table name.
    pub fn with_table(filepath: impl AsRef<Path>, table: &str) -> Result<Self> {
        if let Some(dir) = filepath
            .as_ref()
            .parent()
            .filter(|d| !d.as_os_str().is_empty())
        {
            std::fs::create_dir_all(dir).map_err(|e| {
                DebugBarError::new(format!("Cannot create directory: {}: {e}", dir.display()))
            })?;
        }
        Self::from_connection(Connection::open(filepath)?, table)
    }

    /// An in-memory database, lost when the storage is dropped.
    pub fn in_memory() -> Result<Self> {
        Self::from_connection(Connection::open_in_memory()?, "debugbar")
    }

    /// Uses an existing connection.
    pub fn from_connection(conn: Connection, table: &str) -> Result<Self> {
        if table.is_empty() || !table.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Err(DebugBarError::new(format!("Invalid table name: {table}")));
        }
        conn.execute_batch(&format!(
            "CREATE TABLE IF NOT EXISTS {table} (
                id TEXT PRIMARY KEY,
                data TEXT,
                meta_utime DOUBLE,
                meta_datetime TEXT,
                meta_uri TEXT,
                meta_ip TEXT,
                meta_method TEXT,
                meta_rid TEXT
            );
            CREATE INDEX IF NOT EXISTS idx_{table}_utime ON {table} (meta_utime);
            CREATE INDEX IF NOT EXISTS idx_{table}_uri ON {table} (meta_uri);
            CREATE INDEX IF NOT EXISTS idx_{table}_ip ON {table} (meta_ip);
            CREATE INDEX IF NOT EXISTS idx_{table}_method ON {table} (meta_method);
            CREATE INDEX IF NOT EXISTS idx_{table}_rid ON {table} (meta_rid);"
        ))?;
        Ok(Self {
            conn: Mutex::new(conn),
            table: table.to_owned(),
            auto_prune: AutoPrune::default(),
        })
    }

    /// Configures automatic pruning: lifetime in hours (`None` to disable) and
    /// the chance in percent that a save prunes old rows.
    pub fn set_auto_prune(&self, hours: Option<u64>, probability: Option<u8>) {
        self.auto_prune.set(hours, probability);
    }

    fn conn(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Number of stored datasets.
    pub fn count(&self) -> Result<u64> {
        Ok(self
            .conn()
            .query_row(&format!("SELECT COUNT(*) FROM {}", self.table), [], |row| {
                row.get(0)
            })?)
    }

    /// Reclaims unused space in the database file.
    pub fn optimize(&self) -> Result<()> {
        self.conn().execute_batch("VACUUM")?;
        Ok(())
    }
}

/// Converts a glob pattern to a SQL `LIKE` pattern escaped with a backslash.
fn glob_to_sql(pattern: &str) -> String {
    let mut out = String::with_capacity(pattern.len());
    for c in pattern.chars() {
        match c {
            '%' | '_' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            '*' => out.push('%'),
            '?' => out.push('_'),
            c => out.push(c),
        }
    }
    out
}

impl Storage for SqliteStorage {
    fn save(&self, id: &str, data: &Value) -> Result<()> {
        let meta = &data["__meta"];
        let text = |key: &str| meta[key].as_str().map(str::to_owned);
        self.conn().execute(
            &format!(
                "INSERT OR REPLACE INTO {} (id, data, meta_utime, meta_datetime, meta_uri, meta_ip, meta_method, meta_rid) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
                self.table
            ),
            rusqlite::params![
                id,
                serde_json::to_string(data)?,
                meta["utime"].as_f64().unwrap_or_else(now),
                text("datetime"),
                text("uri"),
                text("ip"),
                text("method"),
                text("rid"),
            ],
        )?;
        if let Some(hours) = self.auto_prune.roll() {
            self.prune(hours)?;
        }
        Ok(())
    }

    fn get(&self, id: &str) -> Result<Value> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!("SELECT data FROM {} WHERE id = ?", self.table))?;
        let mut rows = stmt.query([id])?;
        match rows.next()? {
            Some(row) => {
                let data: String = row.get(0)?;
                Ok(serde_json::from_str(&data).unwrap_or_else(|_| json!({})))
            }
            None => Ok(json!({})),
        }
    }

    fn find(&self, filters: &Filters, max: usize, offset: usize) -> Result<Vec<Value>> {
        let mut clauses = Vec::new();
        let mut params: Vec<SqlValue> = Vec::new();
        for (key, value) in filters {
            match key.as_str() {
                "utime" => {
                    clauses.push("meta_utime > ?".to_owned());
                    params.push(SqlValue::Real(value.parse().unwrap_or(0.0)));
                }
                "datetime" | "uri" | "ip" | "method" | "rid" => {
                    if value.contains(['*', '?']) {
                        clauses.push(format!("meta_{key} LIKE ? ESCAPE '\\'"));
                        params.push(SqlValue::Text(glob_to_sql(value)));
                    } else {
                        clauses.push(format!("meta_{key} = ?"));
                        params.push(SqlValue::Text(value.clone()));
                    }
                }
                _ => {}
            }
        }
        let where_sql = if clauses.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", clauses.join(" AND "))
        };
        let sql = format!(
            "SELECT data FROM {}{where_sql} ORDER BY meta_utime DESC, id DESC LIMIT {} OFFSET {}",
            self.table,
            max.clamp(1, 200),
            offset
        );
        let conn = self.conn();
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(params), |row| row.get::<_, String>(0))?;
        let mut results = Vec::new();
        for row in rows {
            if let Ok(data) = serde_json::from_str::<Value>(&row?) {
                if let Some(meta) = data.get("__meta") {
                    results.push(meta.clone());
                }
            }
        }
        Ok(results)
    }

    fn clear(&self) -> Result<()> {
        self.conn()
            .execute(&format!("DELETE FROM {}", self.table), [])?;
        self.optimize()
    }

    fn prune(&self, hours: u64) -> Result<()> {
        let cutoff = now() - hours as f64 * 3600.0;
        self.conn().execute(
            &format!("DELETE FROM {} WHERE meta_utime <= ?", self.table),
            [cutoff],
        )?;
        self.optimize()
    }
}
