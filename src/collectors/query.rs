use super::{lock, Assets, CollectorBase, DataCollector, Widgets};
use crate::alloc;
use crate::formatter::{format_bytes, format_duration, QueryFormatter, Source};
use crate::util::{now, round_str};
use serde_json::{json, Map, Value};
use std::panic::Location;
use std::sync::Mutex;

/// A statement that was executed against a database.
#[derive(Clone, Debug)]
pub struct TracedStatement {
    sql: String,
    query_type: String,
    params: Vec<Value>,
    named_params: Vec<(String, Value)>,
    row_count: u64,
    start_time: f64,
    end_time: f64,
    start_memory: i64,
    end_memory: i64,
    error: Option<(String, String)>,
    source: Option<Source>,
    connection: Option<String>,
}

impl TracedStatement {
    /// Creates a statement and starts timing it.
    #[track_caller]
    pub fn new(sql: impl Into<String>) -> Self {
        let caller = Location::caller();
        let start = now();
        let memory = alloc::current_usage();
        Self {
            sql: sql.into(),
            query_type: String::new(),
            params: Vec::new(),
            named_params: Vec::new(),
            row_count: 0,
            start_time: start,
            end_time: start,
            start_memory: memory,
            end_memory: memory,
            error: None,
            source: Some(Source {
                file: Some(caller.file().to_owned()),
                line: Some(caller.line()),
                ..Source::default()
            }),
            connection: None,
        }
    }

    /// Positional bindings (`?` or `$1`).
    pub fn with_params(mut self, params: Vec<Value>) -> Self {
        self.params = params;
        self
    }

    /// Named bindings (`:name`).
    pub fn with_named_params<K: Into<String>>(mut self, params: Vec<(K, Value)>) -> Self {
        self.named_params = params.into_iter().map(|(k, v)| (k.into(), v)).collect();
        self
    }

    /// A label for the kind of query, e.g. `transaction` or `explain`.
    pub fn with_type(mut self, query_type: impl Into<String>) -> Self {
        self.query_type = query_type.into();
        self
    }

    /// The connection the statement ran on.
    pub fn on_connection(mut self, connection: impl Into<String>) -> Self {
        self.connection = Some(connection.into());
        self
    }

    /// Overrides where the statement was issued from.
    pub fn with_source(mut self, source: Option<Source>) -> Self {
        self.source = source;
        self
    }

    /// Sets explicit start and end times (unix seconds).
    pub fn with_times(mut self, start: f64, end: f64) -> Self {
        self.start_time = start;
        self.end_time = end;
        self
    }

    /// Marks the statement as finished successfully.
    pub fn end(mut self, row_count: u64) -> Self {
        self.end_time = now();
        self.end_memory = alloc::current_usage();
        self.row_count = row_count;
        self
    }

    /// Marks the statement as failed.
    pub fn fail(mut self, code: impl ToString, message: impl ToString) -> Self {
        self.end_time = now();
        self.end_memory = alloc::current_usage();
        self.error = Some((code.to_string(), message.to_string()));
        self
    }

    pub fn sql(&self) -> &str {
        &self.sql
    }

    pub fn duration(&self) -> f64 {
        self.end_time - self.start_time
    }

    pub fn is_success(&self) -> bool {
        self.error.is_none()
    }

    pub fn memory_usage(&self) -> i64 {
        self.end_memory - self.start_memory
    }
}

struct State {
    statements: Vec<TracedStatement>,
    render_sql_with_params: bool,
    duration_background: bool,
    slow_threshold: Option<f64>,
}

/// Collects database queries.
///
/// There is no universal database interface to hook into, so statements are
/// reported by the application or a database integration, either with
/// [`trace`](Self::trace) or by building a [`TracedStatement`].
pub struct QueryCollector {
    name: String,
    base: CollectorBase,
    formatter: QueryFormatter,
    state: Mutex<State>,
}

impl Default for QueryCollector {
    fn default() -> Self {
        Self::new("queries")
    }
}

impl QueryCollector {
    pub fn new(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            base: CollectorBase::new(),
            formatter: QueryFormatter,
            state: Mutex::new(State {
                statements: Vec::new(),
                render_sql_with_params: true,
                duration_background: true,
                slow_threshold: None,
            }),
        }
    }

    /// Whether bindings are rendered into the SQL shown in the bar.
    pub fn set_render_sql_with_params(&self, enabled: bool) {
        lock(&self.state).render_sql_with_params = enabled;
    }

    /// Whether the relative duration is shown as a background bar.
    pub fn set_duration_background(&self, enabled: bool) {
        lock(&self.state).duration_background = enabled;
    }

    /// Highlights statements slower than the threshold, in milliseconds.
    pub fn set_slow_threshold(&self, milliseconds: f64) {
        lock(&self.state).slow_threshold = Some(milliseconds / 1000.0);
    }

    /// Adds a finished statement.
    pub fn add_statement(&self, statement: TracedStatement) {
        let connection = match statement.connection.as_deref() {
            None | Some("default") => self.name.clone(),
            Some(name) => format!("{} {name}", self.name),
        };
        self.base.add_time_measure(
            &self.name,
            &statement.sql,
            Some(statement.start_time),
            Some(statement.end_time),
            Some(&connection),
        );
        lock(&self.state).statements.push(statement);
    }

    /// Runs and records a statement. The closure returns the number of affected
    /// or returned rows together with its result.
    ///
    /// ```
    /// # use debugbar::collectors::QueryCollector;
    /// # use serde_json::json;
    /// let queries = QueryCollector::default();
    /// let rows: Result<Vec<&str>, std::io::Error> = queries.trace(
    ///     "select name from users where id = ?",
    ///     vec![json!(1)],
    ///     || Ok(vec!["barry"]),
    ///     |rows| rows.len() as u64,
    /// );
    /// assert_eq!(rows.unwrap(), ["barry"]);
    /// ```
    #[track_caller]
    pub fn trace<T, E: std::fmt::Display>(
        &self,
        sql: &str,
        params: Vec<Value>,
        run: impl FnOnce() -> Result<T, E>,
        row_count: impl FnOnce(&T) -> u64,
    ) -> Result<T, E> {
        let statement = TracedStatement::new(sql).with_params(params);
        let result = run();
        self.add_statement(match &result {
            Ok(value) => statement.end(row_count(value)),
            Err(e) => statement.fail(0, e),
        });
        result
    }

    /// Returns the recorded statements.
    pub fn statements(&self) -> Vec<TracedStatement> {
        lock(&self.state).statements.clone()
    }
}

impl DataCollector for QueryCollector {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn collect(&self) -> Value {
        let links = self.base.editor_links();
        let state = lock(&self.state);
        let total: f64 = state.statements.iter().map(TracedStatement::duration).sum();
        let memory: i64 = state
            .statements
            .iter()
            .map(TracedStatement::memory_usage)
            .sum();
        let peak_memory = state
            .statements
            .iter()
            .map(|s| s.end_memory)
            .max()
            .unwrap_or(0);
        let failed = state.statements.iter().filter(|s| !s.is_success()).count();

        let mut start_percent = 0.0;
        let statements: Vec<Value> = state
            .statements
            .iter()
            .map(|stmt| {
                let sql = if !state.render_sql_with_params {
                    self.formatter.format_sql(&stmt.sql)
                } else if !stmt.named_params.is_empty() {
                    self.formatter
                        .format_sql_with_named_bindings(&stmt.sql, &stmt.named_params)
                } else {
                    self.formatter
                        .format_sql_with_bindings(&stmt.sql, &stmt.params)
                };
                let params: Map<String, Value> = if stmt.named_params.is_empty() {
                    stmt.params
                        .iter()
                        .enumerate()
                        .map(|(i, v)| (i.to_string(), v.clone()))
                        .collect()
                } else {
                    stmt.named_params.iter().cloned().collect()
                };
                let duration = stmt.duration();
                let source = stmt.source.as_ref();
                let file = source.and_then(|s| s.file.as_deref());
                let mut out = json!({
                    "sql": sql,
                    "type": stmt.query_type,
                    "row_count": stmt.row_count,
                    "params": params,
                    "duration": duration,
                    "duration_str": format_duration(duration),
                    "memory": stmt.memory_usage(),
                    "memory_str": format_bytes(stmt.memory_usage(), 2),
                    "end_memory": stmt.end_memory,
                    "end_memory_str": format_bytes(stmt.end_memory, 2),
                    "is_success": stmt.is_success(),
                    "error_code": stmt.error.as_ref().map_or("0", |e| e.0.as_str()),
                    "error_message": stmt.error.as_ref().map_or("", |e| e.1.as_str()),
                    "backtrace": null,
                    "filename": source.map(|s| self.formatter.format_source(Some(s), true)),
                    "xdebug_link": file.and_then(|f| links.link(f, source.and_then(|s| s.line))),
                    "slow": state.slow_threshold.is_some_and(|t| t <= duration),
                    "connection": stmt.connection.as_deref().unwrap_or("default"),
                });
                if state.duration_background && total > 0.0 {
                    let width_percent = duration / total * 100.0;
                    out["start_percent"] =
                        json!(round_str(start_percent, 3).parse::<f64>().unwrap_or(0.0));
                    out["width_percent"] =
                        json!(round_str(width_percent, 3).parse::<f64>().unwrap_or(0.0));
                    start_percent += width_percent;
                }
                out
            })
            .collect();

        json!({
            "nb_statements": statements.len(),
            "nb_failed_statements": failed,
            "accumulated_duration": total,
            "accumulated_duration_str": format_duration(total),
            "memory_usage": memory,
            "memory_usage_str": format_bytes(memory, 2),
            "peak_memory_usage": peak_memory,
            "peak_memory_usage_str": format_bytes(peak_memory, 2),
            "statements": statements,
        })
    }

    fn widgets(&self) -> Widgets {
        let name = &self.name;
        vec![
            (
                "database".into(),
                json!({
                    "icon": "database",
                    "widget": "PhpDebugBar.Widgets.SQLQueriesWidget",
                    "map": name,
                    "default": "[]",
                }),
            ),
            (
                "database:badge".into(),
                json!({ "map": format!("{name}.nb_statements"), "default": 0 }),
            ),
        ]
    }

    fn assets(&self) -> Option<Assets> {
        Some(Assets::bundled(
            &["widgets/sqlqueries/widget.css"],
            &["widgets/sqlqueries/widget.js"],
        ))
    }

    fn reset(&self) {
        lock(&self.state).statements.clear();
    }

    fn base(&self) -> Option<&CollectorBase> {
        Some(&self.base)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collects_statements() {
        let c = QueryCollector::default();
        c.set_slow_threshold(500.0);
        c.add_statement(
            TracedStatement::new("select * from users where id = ? and name = ?")
                .with_params(vec![json!(1), json!("Barry")])
                .with_times(100.0, 100.25)
                .end(3)
                .with_times(100.0, 100.25),
        );
        c.add_statement(
            TracedStatement::new("update users set name = :name")
                .with_named_params(vec![(":name", json!("x"))])
                .on_connection("replica")
                .fail("23000", "constraint failed")
                .with_times(101.0, 101.75),
        );
        let data = c.collect();
        assert_eq!(data["nb_statements"], 2);
        assert_eq!(data["nb_failed_statements"], 1);
        assert_eq!(data["accumulated_duration"], 1.0);
        assert_eq!(data["accumulated_duration_str"], "1s");

        let first = &data["statements"][0];
        assert_eq!(
            first["sql"],
            "select * from users where id = 1 and name = 'Barry'"
        );
        assert_eq!(first["params"], json!({"0": 1, "1": "Barry"}));
        assert_eq!(first["row_count"], 3);
        assert_eq!(first["is_success"], true);
        assert_eq!(first["slow"], false);
        assert_eq!(first["start_percent"], 0.0);
        assert_eq!(first["width_percent"], 25.0);
        assert_eq!(first["connection"], "default");
        assert!(first["filename"].as_str().unwrap().starts_with("query.rs:"));

        let second = &data["statements"][1];
        assert_eq!(second["sql"], "update users set name = 'x'");
        assert_eq!(second["is_success"], false);
        assert_eq!(second["error_code"], "23000");
        assert_eq!(second["error_message"], "constraint failed");
        assert_eq!(second["slow"], true);
        assert_eq!(second["start_percent"], 25.0);
        assert_eq!(second["connection"], "replica");
    }

    #[test]
    fn trace_records_success_and_failure() {
        let c = QueryCollector::default();
        c.set_render_sql_with_params(false);
        let ok: Result<Vec<i32>, std::io::Error> = c.trace(
            "select ?",
            vec![json!(1)],
            || Ok(vec![1, 2]),
            |r| r.len() as u64,
        );
        assert_eq!(ok.unwrap(), [1, 2]);
        let err: Result<(), std::io::Error> =
            c.trace("boom", vec![], || Err(std::io::Error::other("nope")), |_| 0);
        assert!(err.is_err());
        let data = c.collect();
        assert_eq!(data["statements"][0]["sql"], "select ?");
        assert_eq!(data["statements"][0]["row_count"], 2);
        assert_eq!(data["statements"][1]["error_message"], "nope");
        c.reset();
        assert_eq!(c.collect()["nb_statements"], 0);
    }
}
