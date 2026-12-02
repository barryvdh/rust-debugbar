use super::{lock, CollectorBase, DataCollector, Widgets};
use crate::error::{DebugBarError, Result};
use crate::formatter::{format_bytes, format_duration};
use crate::util::{hash_hex, now};
use serde_json::{json, Map, Value};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

struct Started {
    name: String,
    label: String,
    start: f64,
    memory: Option<i64>,
    collector: Option<String>,
    group: Option<String>,
}

struct State {
    request_start: f64,
    request_end: Option<f64>,
    started: Vec<Started>,
    /// Finished measures, keyed by merge hash when merging is enabled.
    measures: Vec<(Option<String>, Map<String, Value>)>,
    memory_measure: bool,
    merge_measures: bool,
}

/// Collects info about the request duration as well as providing
/// a way to log the duration of any operation.
pub struct TimeDataCollector {
    base: CollectorBase,
    state: Mutex<State>,
}

static CLOSURE_ID: AtomicU64 = AtomicU64::new(0);

impl Default for TimeDataCollector {
    fn default() -> Self {
        Self::new(None)
    }
}

impl TimeDataCollector {
    /// Creates the collector. The request start defaults to now.
    pub fn new(request_start_time: Option<f64>) -> Self {
        Self {
            base: CollectorBase::new(),
            state: Mutex::new(State {
                request_start: request_start_time.unwrap_or_else(now),
                request_end: None,
                started: Vec::new(),
                measures: Vec::new(),
                memory_measure: false,
                merge_measures: false,
            }),
        }
    }

    pub fn set_request_start_time(&self, start: Option<f64>) {
        lock(&self.state).request_start = start.unwrap_or_else(now);
    }

    /// Shows memory usage per measure. Requires the
    /// [`TrackingAllocator`](crate::alloc::TrackingAllocator) to be installed.
    pub fn show_memory_usage(&self) {
        lock(&self.state).memory_measure = true;
    }

    /// Merges measures with the same label, params, group and collector into one row.
    pub fn merge_repeated_measures(&self) {
        lock(&self.state).merge_measures = true;
    }

    /// Starts a measure.
    pub fn start_measure(&self, name: &str, label: Option<&str>) {
        self.start_measure_in(name, label, None, None);
    }

    /// Starts a measure attributed to a collector and group.
    pub fn start_measure_in(
        &self,
        name: &str,
        label: Option<&str>,
        collector: Option<&str>,
        group: Option<&str>,
    ) {
        let start = now();
        let mut state = lock(&self.state);
        state.started.retain(|s| s.name != name);
        let memory = state.memory_measure.then(crate::alloc::current_usage);
        state.started.push(Started {
            name: name.to_owned(),
            label: label.filter(|l| !l.is_empty()).unwrap_or(name).to_owned(),
            start,
            memory,
            collector: collector.map(str::to_owned),
            group: group.map(str::to_owned),
        });
    }

    /// Checks if a measure was started and not stopped yet.
    pub fn has_started_measure(&self, name: &str) -> bool {
        lock(&self.state).started.iter().any(|s| s.name == name)
    }

    /// Stops a measure.
    pub fn stop_measure(&self, name: &str) -> Result<()> {
        self.stop_measure_with(name, Map::new())
    }

    /// Stops a measure, attaching params that are shown in the timeline.
    pub fn stop_measure_with(&self, name: &str, params: Map<String, Value>) -> Result<()> {
        let end = now();
        let started = {
            let mut state = lock(&self.state);
            let pos = state
                .started
                .iter()
                .position(|s| s.name == name)
                .ok_or_else(|| {
                    DebugBarError::new(format!(
                        "Failed stopping measure '{name}' because it hasn't been started"
                    ))
                })?;
            state.started.remove(pos)
        };
        let memory = started.memory.map(|m| crate::alloc::current_usage() - m);
        self.push_measure(
            &started.label,
            started.start,
            end,
            params,
            started.collector.as_deref(),
            started.group.as_deref(),
            memory,
        );
        Ok(())
    }

    /// Adds a measure. `start` defaults to now and `end` to `start`.
    pub fn add_measure(
        &self,
        label: &str,
        start: Option<f64>,
        end: Option<f64>,
        params: Map<String, Value>,
        collector: Option<&str>,
        group: Option<&str>,
    ) {
        let start = start.unwrap_or_else(now);
        self.push_measure(
            label,
            start,
            end.unwrap_or(start),
            params,
            collector,
            group,
            None,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn push_measure(
        &self,
        label: &str,
        start: f64,
        end: f64,
        params: Map<String, Value>,
        collector: Option<&str>,
        group: Option<&str>,
        memory: Option<i64>,
    ) {
        let formatter = self.base.formatter();
        let mut state = lock(&self.state);
        let memory = if state.memory_measure {
            memory.unwrap_or(0)
        } else {
            0
        };
        let merge_key = state.merge_measures.then(|| {
            let params_json = Value::Object(params.clone()).to_string();
            hash_hex(
                format!(
                    "{label}-{params_json}-{}-{}",
                    group.unwrap_or(""),
                    collector.unwrap_or("")
                )
                .as_bytes(),
            )
        });
        let duration = end - start;
        let relative_start = start - state.request_start;

        if let Some(key) = &merge_key {
            if let Some((_, old)) = state
                .measures
                .iter_mut()
                .find(|(k, _)| k.as_ref() == Some(key))
            {
                if !old.contains_key("values") {
                    let first = json!({"relative_start": old["relative_start"], "duration": old["duration"]});
                    old.insert("values".into(), json!([first]));
                }
                if let Some(Value::Array(values)) = old.get_mut("values") {
                    values.push(json!({"relative_start": relative_start, "duration": duration}));
                }
                let old_start = old["start"].as_f64().unwrap_or(start);
                let old_end = old["end"].as_f64().unwrap_or(end);
                let total_memory = old["memory"].as_i64().unwrap_or(0) + memory;
                let total_duration = old["duration"].as_f64().unwrap_or(0.0) + duration;
                old.insert("start".into(), json!(old_start.min(start)));
                old.insert("end".into(), json!(old_end.max(end)));
                old.insert("memory".into(), json!(total_memory));
                old.insert("memory_str".into(), json!(format_bytes(total_memory, 2)));
                old.insert("duration".into(), json!(total_duration));
                old.insert(
                    "duration_str".into(),
                    json!(format_duration(total_duration)),
                );
                return;
            }
        }

        let params: Map<String, Value> = params
            .iter()
            .map(|(k, v)| (k.clone(), formatter.format_var(v)))
            .collect();
        let measure = json!({
            "label": label,
            "start": start,
            "relative_start": relative_start,
            "end": end,
            "relative_end": end - state.request_start,
            "duration": duration,
            "duration_str": format_duration(duration),
            "memory": memory,
            "memory_str": format_bytes(memory, 2),
            "params": params,
            "params_html": false,
            "collector": collector,
            "group": group,
        });
        if let Value::Object(measure) = measure {
            state.measures.push((merge_key, measure));
        }
    }

    /// Measures the execution of a closure.
    pub fn measure<T>(&self, label: &str, f: impl FnOnce() -> T) -> T {
        self.measure_in(label, None, None, f)
    }

    /// Measures the execution of a closure, attributed to a collector and group.
    pub fn measure_in<T>(
        &self,
        label: &str,
        collector: Option<&str>,
        group: Option<&str>,
        f: impl FnOnce() -> T,
    ) -> T {
        let name = format!("#{}", CLOSURE_ID.fetch_add(1, Ordering::Relaxed));
        self.start_measure_in(&name, Some(label), collector, group);
        let result = f();
        let _ = self.stop_measure(&name);
        result
    }

    /// Returns all finished measures.
    pub fn measures(&self) -> Vec<Value> {
        lock(&self.state)
            .measures
            .iter()
            .map(|(_, m)| Value::Object(m.clone()))
            .collect()
    }

    pub fn request_start_time(&self) -> f64 {
        lock(&self.state).request_start
    }

    pub fn request_end_time(&self) -> Option<f64> {
        lock(&self.state).request_end
    }

    /// Duration of the request so far, or until it was collected.
    pub fn request_duration(&self) -> f64 {
        let state = lock(&self.state);
        state.request_end.unwrap_or_else(now) - state.request_start
    }
}

impl DataCollector for TimeDataCollector {
    fn name(&self) -> String {
        "time".into()
    }

    fn collect(&self) -> Value {
        let end = now();
        let pending: Vec<String> = {
            let mut state = lock(&self.state);
            state.request_end = Some(end);
            state.started.iter().map(|s| s.name.clone()).collect()
        };
        for name in pending {
            let _ = self.stop_measure(&name);
        }
        let mut state = lock(&self.state);
        state.measures.sort_by(|a, b| {
            let (a, b) = (
                a.1["start"].as_f64().unwrap_or(0.0),
                b.1["start"].as_f64().unwrap_or(0.0),
            );
            a.total_cmp(&b)
        });
        let duration = end - state.request_start;
        json!({
            "count": state.measures.len(),
            "start": state.request_start,
            "end": end,
            "duration": duration,
            "duration_str": format_duration(duration),
            "measures": state.measures.iter().map(|(_, m)| Value::Object(m.clone())).collect::<Vec<_>>(),
        })
    }

    fn widgets(&self) -> Widgets {
        vec![
            (
                "time".into(),
                json!({
                    "icon": "clock",
                    "tooltip": "Request Duration",
                    "map": "time.duration_str",
                    "link": "timeline",
                    "default": "'0ms'",
                }),
            ),
            (
                "timeline".into(),
                json!({
                    "icon": "chart-infographic",
                    "widget": "PhpDebugBar.Widgets.TimelineWidget",
                    "map": "time",
                    "default": "{}",
                }),
            ),
        ]
    }

    fn reset(&self) {
        let mut state = lock(&self.state);
        state.measures.clear();
        state.started.clear();
        state.request_start = now();
        state.request_end = None;
    }

    fn base(&self) -> Option<&CollectorBase> {
        Some(&self.base)
    }

    fn collects_late(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_stop_measure() {
        let c = TimeDataCollector::new(Some(now()));
        c.start_measure("foo", Some("bar"));
        assert!(c.has_started_measure("foo"));
        c.stop_measure_with("foo", Map::from_iter([("bar".to_owned(), json!("baz"))]))
            .unwrap();
        assert!(!c.has_started_measure("foo"));
        let m = c.measures();
        assert_eq!(m.len(), 1);
        assert_eq!(m[0]["label"], "bar");
        assert_eq!(m[0]["params"], json!({"bar": "baz"}));
        assert!(m[0]["start"].as_f64().unwrap() <= m[0]["end"].as_f64().unwrap());
    }

    #[test]
    fn stopping_unknown_measure_fails() {
        let c = TimeDataCollector::default();
        let err = c.stop_measure("nope").unwrap_err();
        assert_eq!(
            err.to_string(),
            "Failed stopping measure 'nope' because it hasn't been started"
        );
    }

    #[test]
    fn measure_closure() {
        let c = TimeDataCollector::default();
        let result = c.measure("bar", || "returnedValue");
        assert_eq!(result, "returnedValue");
        assert_eq!(c.measures()[0]["label"], "bar");
    }

    #[test]
    fn collect_stops_running_measures_and_sorts() {
        let start = now();
        let c = TimeDataCollector::new(Some(start));
        c.add_measure(
            "late",
            Some(start + 2.0),
            Some(start + 3.0),
            Map::new(),
            None,
            None,
        );
        c.add_measure(
            "early",
            Some(start + 1.0),
            Some(start + 1.5),
            Map::new(),
            Some("db"),
            Some("Db"),
        );
        c.start_measure("running", None);
        let data = c.collect();
        assert_eq!(data["count"], 3);
        assert_eq!(data["start"], start);
        assert!(data["duration"].as_f64().unwrap() >= 0.0);
        let labels: Vec<&str> = data["measures"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["label"].as_str().unwrap())
            .collect();
        assert_eq!(labels, ["running", "early", "late"]);
        assert_eq!(data["measures"][1]["duration_str"], "500ms");
        assert_eq!(data["measures"][1]["collector"], "db");
        assert_eq!(data["measures"][1]["relative_start"], 1.0);
        assert_eq!(c.request_end_time(), data["end"].as_f64());
    }

    #[test]
    fn merges_repeated_measures() {
        let start = now();
        let c = TimeDataCollector::new(Some(start));
        c.merge_repeated_measures();
        c.add_measure("q", Some(start), Some(start + 1.0), Map::new(), None, None);
        c.add_measure(
            "q",
            Some(start + 2.0),
            Some(start + 4.0),
            Map::new(),
            None,
            None,
        );
        c.add_measure("other", Some(start), Some(start), Map::new(), None, None);
        let m = c.measures();
        assert_eq!(m.len(), 2);
        assert_eq!(m[0]["duration"], 3.0);
        assert_eq!(m[0]["duration_str"], "3s");
        assert_eq!(m[0]["end"], start + 4.0);
        assert_eq!(m[0]["values"].as_array().unwrap().len(), 2);
        assert!(m[1].get("values").is_none());
    }

    #[test]
    fn reset_clears_measures() {
        let c = TimeDataCollector::default();
        c.add_measure("a", None, None, Map::new(), None, None);
        c.start_measure("b", None);
        c.reset();
        assert!(c.measures().is_empty());
        assert!(!c.has_started_measure("b"));
    }
}
