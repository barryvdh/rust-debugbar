//! Formatting of variables, durations, sizes, SQL and editor links.

mod editor_links;
mod masking;
mod query;

pub use editor_links::EditorLinks;
pub use masking::MaskedKeys;
pub use query::{QueryFormatter, Source};

use crate::util::{round_str, truncate_bytes};
use serde_json::{Map, Value};

/// How variables are prepared for the frontend.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VarDumper {
    /// Values are sent as JSON and rendered as interactive trees in the browser.
    #[default]
    Json,
    /// Values are rendered to plain text on the server.
    Text,
}

/// Formats values collected by the data collectors.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DataFormatter {
    pub var_dumper: VarDumper,
    /// Strings longer than this many bytes are truncated.
    pub max_string: usize,
    /// Arrays and objects with more items than this are cut.
    pub max_items: usize,
    /// Nesting beyond this depth is cut.
    pub max_depth: usize,
}

impl Default for DataFormatter {
    fn default() -> Self {
        Self {
            var_dumper: VarDumper::Json,
            max_string: 10_000,
            max_items: 1000,
            max_depth: 5,
        }
    }
}

impl DataFormatter {
    pub fn new(var_dumper: VarDumper) -> Self {
        Self {
            var_dumper,
            ..Self::default()
        }
    }

    pub fn is_json(&self) -> bool {
        self.var_dumper == VarDumper::Json
    }

    /// Formats a variable for display.
    pub fn format_var(&self, data: &Value) -> Value {
        self.format(data, true)
    }

    /// Formats a variable, keeping only its first level.
    pub fn format_var_shallow(&self, data: &Value) -> Value {
        self.format(data, false)
    }

    fn format(&self, data: &Value, deep: bool) -> Value {
        let max_depth = if deep { self.max_depth } else { 1 };
        match self.var_dumper {
            VarDumper::Json => self.limit(data, 0, max_depth),
            VarDumper::Text => Value::String(match data {
                Value::String(s) => self.limit_string(s, "[truncated ", " chars]"),
                Value::Null | Value::Bool(_) | Value::Number(_) => data.to_string(),
                _ => {
                    let limited = self.limit(data, 0, max_depth);
                    serde_json::to_string_pretty(&limited).unwrap_or_default()
                }
            }),
        }
    }

    fn limit_string(&self, s: &str, prefix: &str, suffix: &str) -> String {
        if s.len() <= self.max_string {
            return s.to_owned();
        }
        let head = truncate_bytes(s, self.max_string);
        format!("{head}{prefix}{}{suffix}", s.len() - head.len())
    }

    fn limit(&self, data: &Value, depth: usize, max_depth: usize) -> Value {
        match data {
            Value::String(s) => Value::String(self.limit_string(s, "[..", "]")),
            Value::Array(items) => {
                if depth > max_depth {
                    return cut_marker(items.len());
                }
                if items.len() <= self.max_items {
                    return Value::Array(
                        items
                            .iter()
                            .map(|v| self.limit(v, depth + 1, max_depth))
                            .collect(),
                    );
                }
                // A list cannot carry the cut marker, so it becomes a keyed object
                let mut map = Map::new();
                for (i, v) in items.iter().take(self.max_items).enumerate() {
                    map.insert(i.to_string(), self.limit(v, depth + 1, max_depth));
                }
                map.insert("_cut".into(), Value::from(items.len() - self.max_items));
                Value::Object(map)
            }
            Value::Object(items) => {
                if depth > max_depth {
                    return cut_marker(items.len());
                }
                let mut map = Map::new();
                for (k, v) in items.iter().take(self.max_items) {
                    map.insert(escape_key(k), self.limit(v, depth + 1, max_depth));
                }
                if items.len() > self.max_items {
                    map.insert("_cut".into(), Value::from(items.len() - self.max_items));
                }
                Value::Object(map)
            }
            other => other.clone(),
        }
    }

    /// Formats a duration given in seconds.
    pub fn format_duration(&self, seconds: f64) -> String {
        format_duration(seconds)
    }

    /// Formats a size given in bytes.
    pub fn format_bytes(&self, size: i64, precision: u32) -> String {
        format_bytes(size, precision)
    }
}

fn cut_marker(count: usize) -> Value {
    let mut map = Map::new();
    if count > 0 {
        map.insert("_cut".into(), Value::from(count));
    }
    Value::Object(map)
}

fn is_meta_key(key: &str) -> bool {
    matches!(
        key.trim_start_matches('\\'),
        "_vd" | "_cut" | "_sd" | "_link"
    )
}

/// Escapes keys that collide with the metadata keys used by the frontend renderer.
pub fn escape_key(key: &str) -> String {
    if is_meta_key(key) {
        format!("\\{key}")
    } else {
        key.to_owned()
    }
}

/// Reverses [`escape_key`].
pub fn unescape_key(key: &str) -> &str {
    match key.strip_prefix('\\') {
        Some(rest) if is_meta_key(key) => rest,
        _ => key,
    }
}

/// Formats a duration given in seconds.
pub fn format_duration(seconds: f64) -> String {
    if seconds < 0.001 {
        format!("{}μs", round_str(seconds * 1_000_000.0, 0))
    } else if seconds < 0.1 {
        format!("{}ms", round_str(seconds * 1000.0, 2))
    } else if seconds < 1.0 {
        format!("{}ms", round_str(seconds * 1000.0, 0))
    } else {
        format!("{}s", round_str(seconds, 2))
    }
}

/// Formats a size given in bytes.
pub fn format_bytes(size: i64, precision: u32) -> String {
    if size == 0 {
        return "0B".into();
    }
    let sign = if size < 0 { "-" } else { "" };
    let mut value = size.unsigned_abs() as f64;
    let suffixes = ["B", "KB", "MB", "GB", "TB"];
    let mut idx = 0;
    while value >= 1024.0 && idx < suffixes.len() - 1 {
        value /= 1024.0;
        idx += 1;
    }
    format!("{sign}{}{}", round_str(value, precision), suffixes[idx])
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn durations() {
        assert_eq!(format_duration(0.0001), "100μs");
        assert_eq!(format_duration(0.0125), "12.5ms");
        assert_eq!(format_duration(0.3), "300ms");
        assert_eq!(format_duration(1.0), "1s");
        assert_eq!(format_duration(1.5), "1.5s");
        assert_eq!(format_duration(1.239), "1.24s");
    }

    #[test]
    fn bytes() {
        assert_eq!(format_bytes(0, 2), "0B");
        assert_eq!(format_bytes(1024, 2), "1KB");
        assert_eq!(format_bytes(1536, 2), "1.5KB");
        assert_eq!(format_bytes(-1536, 2), "-1.5KB");
        assert_eq!(format_bytes(2 * 1024 * 1024, 0), "2MB");
        assert_eq!(format_bytes(999, 2), "999B");
    }

    #[test]
    fn json_scalars_pass_through() {
        let f = DataFormatter::default();
        assert_eq!(f.format_var(&json!("foo")), json!("foo"));
        assert_eq!(f.format_var(&json!(1.5)), json!(1.5));
        assert_eq!(f.format_var(&json!(null)), json!(null));
        assert_eq!(
            f.format_var(&json!({"a": [1, true]})),
            json!({"a": [1, true]})
        );
    }

    #[test]
    fn json_limits() {
        let f = DataFormatter {
            max_string: 3,
            max_items: 2,
            max_depth: 1,
            ..Default::default()
        };
        assert_eq!(f.format_var(&json!("abcdef")), json!("abc[..3]"));
        assert_eq!(
            f.format_var(&json!([1, 2, 3, 4])),
            json!({"0": 1, "1": 2, "_cut": 2})
        );
        assert_eq!(
            f.format_var(&json!({"a": 1, "b": 2, "c": 3})),
            json!({"a": 1, "b": 2, "_cut": 1})
        );
        assert_eq!(
            f.format_var(&json!({"a": {"b": {"c": 1}}})),
            json!({"a": {"b": {"_cut": 1}}})
        );
        assert_eq!(
            f.format_var(&json!({"a": {"b": {}}})),
            json!({"a": {"b": {}}})
        );
    }

    #[test]
    fn multibyte_truncation_keeps_char_boundaries() {
        let f = DataFormatter {
            max_string: 2,
            ..Default::default()
        };
        assert_eq!(f.format_var(&json!("aüb")), json!("a[..3]"));
    }

    #[test]
    fn meta_keys_are_escaped() {
        let f = DataFormatter::default();
        assert_eq!(
            f.format_var(&json!({"_cut": 1, "\\_vd": 2, "x": 3})),
            json!({"\\_cut": 1, "\\\\_vd": 2, "x": 3})
        );
        assert_eq!(unescape_key("\\_cut"), "_cut");
        assert_eq!(unescape_key("_cut"), "_cut");
        assert_eq!(unescape_key("\\other"), "\\other");
    }

    #[test]
    fn text_dumper() {
        let f = DataFormatter::new(VarDumper::Text);
        assert_eq!(f.format_var(&json!("foo")), json!("foo"));
        assert_eq!(f.format_var(&json!(true)), json!("true"));
        assert_eq!(f.format_var(&json!(null)), json!("null"));
        assert_eq!(f.format_var(&json!([1])), json!("[\n  1\n]"));
        let f = DataFormatter { max_string: 3, ..f };
        assert_eq!(
            f.format_var(&json!("abcdef")),
            json!("abc[truncated 3 chars]")
        );
    }
}
