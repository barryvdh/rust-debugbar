use super::{lock, CollectorBase, DataCollector, Widgets};
use serde_json::{json, Value};
use std::backtrace::Backtrace;
use std::error::Error;
use std::panic::Location;
use std::sync::Mutex;

struct State {
    exceptions: Vec<Value>,
    /// Maps a warning signature to its index in `exceptions`.
    warnings: Vec<(String, usize)>,
    chain: bool,
    backtrace: bool,
}

/// Collects info about errors.
pub struct ExceptionsCollector {
    name: String,
    icon: String,
    base: CollectorBase,
    state: Mutex<State>,
}

impl Default for ExceptionsCollector {
    fn default() -> Self {
        Self::new("exceptions", "bug")
    }
}

impl ExceptionsCollector {
    pub fn new(name: &str, icon: &str) -> Self {
        Self {
            name: name.to_owned(),
            icon: icon.to_owned(),
            base: CollectorBase::new(),
            state: Mutex::new(State {
                exceptions: Vec::new(),
                warnings: Vec::new(),
                chain: false,
                backtrace: false,
            }),
        }
    }

    /// Also adds the errors returned by [`Error::source`], recursively.
    pub fn set_chain_errors(&self, chain: bool) {
        lock(&self.state).chain = chain;
    }

    /// Captures a backtrace when an error is added. The backtrace shows where the
    /// error was reported, which is not necessarily where it was created.
    pub fn capture_backtrace(&self, enabled: bool) {
        lock(&self.state).backtrace = enabled;
    }

    /// Adds an error. The location of the caller is recorded as its origin.
    #[track_caller]
    pub fn add_error<E: Error + ?Sized>(&self, error: &E) {
        let caller = Location::caller();
        self.add_error_at(error, caller.file(), caller.line());
    }

    /// Adds an error that originated at the given file and line.
    pub fn add_error_at<E: Error + ?Sized>(&self, error: &E, file: &str, line: u32) {
        let (chain, capture) = {
            let state = lock(&self.state);
            (state.chain, state.backtrace)
        };
        let trace = capture.then(|| Backtrace::force_capture().to_string());
        self.push(
            std::any::type_name::<E>(),
            &error.to_string(),
            file,
            line,
            trace.as_deref(),
        );
        if chain {
            let mut source = error.source();
            while let Some(inner) = source {
                self.push("source", &inner.to_string(), file, line, None);
                source = inner.source();
            }
        }
    }

    /// Adds a panic, for use in a panic hook.
    pub fn add_panic(&self, info: &std::panic::PanicHookInfo<'_>) {
        let payload = info.payload();
        let message = payload
            .downcast_ref::<&str>()
            .map(|s| (*s).to_owned())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "Box<dyn Any>".to_owned());
        let (file, line) = info
            .location()
            .map(|l| (l.file(), l.line()))
            .unwrap_or(("", 0));
        let trace = Backtrace::force_capture().to_string();
        self.push("panic", &message, file, line, Some(&trace));
    }

    fn push(&self, type_name: &str, message: &str, file: &str, line: u32, trace: Option<&str>) {
        let formatter = self.base.formatter();
        let links = self.base.editor_links();

        let lines: Vec<String> = match std::fs::read_to_string(file) {
            Ok(content) if !file.is_empty() => {
                let start = (line as usize).saturating_sub(4);
                content
                    .split_inclusive('\n')
                    .skip(start)
                    .take(7)
                    .map(str::to_owned)
                    .collect()
            }
            _ => vec![format!(
                "Cannot open the file ({}) in which the exception occurred",
                links.normalize_file_path(file)
            )],
        };

        let (mut stack_trace, mut stack_trace_json) = (Value::Null, Value::Null);
        if let Some(trace) = trace.filter(|t| !t.trim().is_empty()) {
            if formatter.is_json() {
                let frames: Vec<Value> = trace
                    .lines()
                    .map(|l| Value::String(l.trim().to_owned()))
                    .collect();
                stack_trace_json = formatter.format_var(&Value::Array(frames));
            }
            stack_trace = Value::String(trace.trim_end().to_owned());
        }

        lock(&self.state).exceptions.push(json!({
            "type": type_name,
            "message": message,
            "code": 0,
            "file": links.normalize_file_path(file),
            "line": line,
            "stack_trace": stack_trace,
            "stack_trace_html": null,
            "stack_trace_json": stack_trace_json,
            "surrounding_lines": lines,
            "xdebug_link": links.link(file, Some(line)),
        }));
    }

    /// Adds a warning. Identical warnings are counted instead of repeated.
    pub fn add_warning(&self, level: &str, message: &str, file: &str, line: u32) {
        let links = self.base.editor_links();
        let signature = format!("{level}-{message}-{file}-{line}");
        let mut state = lock(&self.state);
        if let Some(index) = state
            .warnings
            .iter()
            .find(|(s, _)| *s == signature)
            .map(|(_, i)| *i)
        {
            if let Some(warning) = state.exceptions.get_mut(index) {
                warning["count"] = json!(warning["count"].as_u64().unwrap_or(1) + 1);
            }
            return;
        }
        let index = state.exceptions.len();
        state.exceptions.push(json!({
            "count": 1,
            "type": level,
            "message": message,
            "code": 0,
            "file": links.normalize_file_path(file),
            "line": line,
            "xdebug_link": links.link(file, Some(line)),
        }));
        state.warnings.push((signature, index));
    }

    /// Returns the collected errors.
    pub fn exceptions(&self) -> Vec<Value> {
        lock(&self.state).exceptions.clone()
    }
}

impl DataCollector for ExceptionsCollector {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn collect(&self) -> Value {
        let exceptions = self.exceptions();
        json!({ "count": exceptions.len(), "exceptions": exceptions })
    }

    fn widgets(&self) -> Widgets {
        let name = &self.name;
        vec![
            (
                name.clone(),
                json!({
                    "icon": self.icon,
                    "widget": "PhpDebugBar.Widgets.ExceptionsWidget",
                    "map": format!("{name}.exceptions"),
                    "default": "[]",
                }),
            ),
            (
                format!("{name}:badge"),
                json!({ "map": format!("{name}.count"), "default": "null" }),
            ),
        ]
    }

    fn reset(&self) {
        let mut state = lock(&self.state);
        state.exceptions.clear();
        state.warnings.clear();
    }

    fn base(&self) -> Option<&CollectorBase> {
        Some(&self.base)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fmt;

    #[derive(Debug)]
    struct Outer(std::io::Error);

    impl fmt::Display for Outer {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("outer failed")
        }
    }

    impl Error for Outer {
        fn source(&self) -> Option<&(dyn Error + 'static)> {
            Some(&self.0)
        }
    }

    fn outer() -> Outer {
        Outer(std::io::Error::other("inner failed"))
    }

    #[test]
    fn adds_errors_with_location_and_source_lines() {
        let c = ExceptionsCollector::default();
        let line = line!() + 1;
        c.add_error(&outer());
        let data = c.collect();
        assert_eq!(data["count"], 1);
        let e = &data["exceptions"][0];
        assert_eq!(e["message"], "outer failed");
        assert!(e["type"].as_str().unwrap().ends_with("Outer"));
        assert_eq!(e["line"], line);
        assert!(e["file"]
            .as_str()
            .unwrap()
            .ends_with("src/collectors/exceptions.rs"));
        let lines = e["surrounding_lines"].as_array().unwrap();
        assert_eq!(lines.len(), 7);
        assert!(lines[3]
            .as_str()
            .unwrap()
            .contains("c.add_error(&outer());"));
        assert_eq!(e["stack_trace"], Value::Null);
    }

    #[test]
    fn chains_sources() {
        let c = ExceptionsCollector::default();
        c.set_chain_errors(true);
        c.add_error(&outer());
        let messages: Vec<String> = c
            .exceptions()
            .iter()
            .map(|e| e["message"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(messages, ["outer failed", "inner failed"]);
    }

    #[test]
    fn missing_file_and_dyn_errors() {
        let c = ExceptionsCollector::default();
        let boxed: Box<dyn Error> = Box::new(outer());
        c.add_error_at(boxed.as_ref(), "/nope/missing.rs", 3);
        let e = &c.exceptions()[0];
        assert_eq!(
            e["surrounding_lines"],
            json!(["Cannot open the file (nope/missing.rs) in which the exception occurred"])
        );
        assert_eq!(e["file"], "nope/missing.rs");
    }

    #[test]
    fn captures_backtraces() {
        let c = ExceptionsCollector::default();
        c.capture_backtrace(true);
        c.add_error(&outer());
        let e = &c.exceptions()[0];
        assert!(e["stack_trace"].as_str().is_some_and(|s| !s.is_empty()));
        assert!(e["stack_trace_json"].is_array() || e["stack_trace_json"].is_object());
    }

    #[test]
    fn counts_repeated_warnings() {
        let c = ExceptionsCollector::default();
        c.add_warning("deprecated", "old api", "src/a.rs", 1);
        c.add_warning("deprecated", "old api", "src/a.rs", 1);
        c.add_warning("deprecated", "old api", "src/a.rs", 2);
        let all = c.exceptions();
        assert_eq!(all.len(), 2);
        assert_eq!(all[0]["count"], 2);
        assert_eq!(all[1]["count"], 1);
        c.reset();
        assert_eq!(c.collect()["count"], 0);
    }
}
