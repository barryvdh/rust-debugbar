use crate::collectors::{
    DataCollector, ExceptionsCollector, MemoryCollector, MessagesCollector, RequestDataCollector,
    RustInfoCollector, TimeDataCollector,
};
use crate::error::{DebugBarError, Result};
use crate::formatter::DataFormatter;
use crate::http_driver::{HttpDriver, MemoryHttpDriver};
use crate::request_id::{DefaultRequestIdGenerator, RequestIdGenerator};
use crate::storage::Storage;
use crate::util::{format_datetime, now, raw_url_encode};
use serde_json::{json, Map, Value};
use std::any::Any;
use std::sync::{Arc, Mutex, MutexGuard};

#[derive(Clone)]
enum Editor {
    Name(String),
    Template(String),
}

struct Inner {
    collectors: Vec<Arc<dyn DataCollector>>,
    data: Option<Value>,
    request_id: Option<String>,
    id_generator: Arc<dyn RequestIdGenerator>,
    storage: Option<Arc<dyn Storage>>,
    http_driver: Arc<dyn HttpDriver>,
    stack_namespace: String,
    stack_always_use_session: bool,
    use_open_handler_for_headers: bool,
    formatter: Option<DataFormatter>,
    editor: Option<Editor>,
    replacements: Option<Vec<(String, String)>>,
    method: Option<String>,
    uri: Option<String>,
    ip: Option<String>,
    rid: Option<String>,
}

/// Main debug bar object. Manages data collectors.
///
/// A debug bar describes a single request. All methods take `&self`, so it can
/// be shared (in an `Arc`) with everything that takes part in the request.
///
/// ```
/// use debugbar::DebugBar;
/// use debugbar::collectors::MessagesCollector;
///
/// let debugbar = DebugBar::new();
/// let messages = debugbar.add_collector(MessagesCollector::default()).unwrap();
/// messages.info("foobar");
/// assert_eq!(debugbar.collect()["messages"]["count"], 1);
/// ```
pub struct DebugBar {
    inner: Mutex<Inner>,
}

impl Default for DebugBar {
    fn default() -> Self {
        Self::new()
    }
}

impl DebugBar {
    /// Creates a debug bar without collectors.
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(Inner {
                collectors: Vec::new(),
                data: None,
                request_id: None,
                id_generator: Arc::new(DefaultRequestIdGenerator),
                storage: None,
                http_driver: Arc::new(MemoryHttpDriver::new()),
                stack_namespace: "PHPDEBUGBAR_STACK_DATA".into(),
                stack_always_use_session: false,
                use_open_handler_for_headers: false,
                formatter: None,
                editor: None,
                replacements: None,
                method: None,
                uri: None,
                ip: None,
                rid: None,
            }),
        }
    }

    /// Creates a debug bar with the standard collectors: Rust info, messages,
    /// request data, time, memory and exceptions.
    pub fn standard() -> Self {
        let debugbar = Self::new();
        let added = debugbar
            .add_collector(RustInfoCollector::new())
            .and_then(|_| {
                debugbar
                    .add_collector(MessagesCollector::default())
                    .map(drop)
            })
            .and_then(|_| {
                debugbar
                    .add_collector(RequestDataCollector::new())
                    .map(drop)
            })
            .and_then(|_| {
                debugbar
                    .add_collector(TimeDataCollector::default())
                    .map(drop)
            })
            .and_then(|_| debugbar.add_collector(MemoryCollector::new()).map(drop))
            .and_then(|_| {
                debugbar
                    .add_collector(ExceptionsCollector::default())
                    .map(drop)
            });
        debug_assert!(added.is_ok());
        debugbar
    }

    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    // ------------------------------------------------------------------
    // Collectors

    /// Adds a data collector and returns a shared handle to it.
    pub fn add_collector<C: DataCollector>(&self, collector: C) -> Result<Arc<C>> {
        let collector = Arc::new(collector);
        self.add_shared_collector(collector.clone())?;
        Ok(collector)
    }

    /// Adds a data collector that is already shared.
    pub fn add_shared_collector(&self, collector: Arc<dyn DataCollector>) -> Result<()> {
        let name = collector.name();
        if name == "__meta" {
            return Err(DebugBarError::new(
                "'__meta' is a reserved name and cannot be used as a collector name",
            ));
        }
        let mut inner = self.inner();
        if inner.collectors.iter().any(|c| c.name() == name) {
            return Err(DebugBarError::new(format!(
                "'{name}' is already a registered collector"
            )));
        }
        if let Some(base) = collector.base() {
            if let Some(formatter) = &inner.formatter {
                base.set_formatter(formatter.clone());
            }
            let (editor, replacements) = (inner.editor.clone(), inner.replacements.clone());
            base.configure_editor_links(|links| {
                match &editor {
                    Some(Editor::Name(name)) => {
                        links.set_editor(name);
                    }
                    Some(Editor::Template(template)) => links.set_template(template, false),
                    None => {}
                }
                if let Some(replacements) = replacements {
                    links.set_replacements(replacements);
                }
            });
        }
        inner.collectors.push(collector);
        Ok(())
    }

    /// Checks if a data collector has been added.
    pub fn has_collector(&self, name: &str) -> bool {
        self.inner().collectors.iter().any(|c| c.name() == name)
    }

    /// Returns a data collector by name.
    pub fn collector(&self, name: &str) -> Result<Arc<dyn DataCollector>> {
        self.inner()
            .collectors
            .iter()
            .find(|c| c.name() == name)
            .cloned()
            .ok_or_else(|| DebugBarError::new(format!("'{name}' is not a registered collector")))
    }

    /// Returns a data collector by name with its concrete type, or `None` when
    /// it is missing or of another type.
    pub fn get<C: DataCollector>(&self, name: &str) -> Option<Arc<C>> {
        let collector: Arc<dyn Any + Send + Sync> = self.collector(name).ok()?;
        collector.downcast::<C>().ok()
    }

    /// Returns the first data collector of the given type.
    pub fn first<C: DataCollector>(&self) -> Option<Arc<C>> {
        self.collectors().into_iter().find_map(|c| {
            let any: Arc<dyn Any + Send + Sync> = c;
            any.downcast::<C>().ok()
        })
    }

    /// The messages collector, if one was added.
    pub fn messages(&self) -> Option<Arc<MessagesCollector>> {
        self.first()
    }

    /// The time collector, if one was added.
    pub fn time(&self) -> Option<Arc<TimeDataCollector>> {
        self.first()
    }

    /// The exceptions collector, if one was added.
    pub fn exceptions(&self) -> Option<Arc<ExceptionsCollector>> {
        self.first()
    }

    /// Removes a data collector.
    pub fn remove_collector(&self, name: &str) -> Result<()> {
        let mut inner = self.inner();
        let before = inner.collectors.len();
        inner.collectors.retain(|c| c.name() != name);
        if inner.collectors.len() == before {
            return Err(DebugBarError::new(format!(
                "'{name}' is not a registered collector"
            )));
        }
        Ok(())
    }

    /// Returns all data collectors, in the order they were added.
    pub fn collectors(&self) -> Vec<Arc<dyn DataCollector>> {
        self.inner().collectors.clone()
    }

    /// Shows what the other collectors record on the timeline. Call this after
    /// adding the collectors.
    pub fn link_time_collector(&self) {
        let Some(time) = self.time() else {
            return;
        };
        for collector in self.collectors() {
            let is_time = collector.name() == time.name();
            if let Some(base) = collector.base().filter(|_| !is_time) {
                base.set_time_collector(Some(time.clone()));
            }
        }
    }

    // ------------------------------------------------------------------
    // Settings

    /// Sets the formatter used by all current and future collectors.
    pub fn set_data_formatter(&self, formatter: DataFormatter) {
        self.inner().formatter = Some(formatter.clone());
        for collector in self.collectors() {
            if let Some(base) = collector.base() {
                base.set_formatter(formatter.clone());
            }
        }
    }

    /// Sets the request id generator.
    pub fn set_request_id_generator(&self, generator: Arc<dyn RequestIdGenerator>) {
        self.inner().id_generator = generator;
    }

    /// Returns the id of the current request.
    pub fn current_request_id(&self) -> String {
        let mut inner = self.inner();
        if inner.request_id.is_none() {
            inner.request_id = Some(inner.id_generator.generate());
        }
        inner.request_id.clone().unwrap_or_default()
    }

    /// Sets the storage backend used to persist the collected data.
    pub fn set_storage(&self, storage: Option<Arc<dyn Storage>>) {
        self.inner().storage = storage;
    }

    pub fn storage(&self) -> Option<Arc<dyn Storage>> {
        self.inner().storage.clone()
    }

    /// Checks if the data will be persisted.
    pub fn is_data_persisted(&self) -> bool {
        self.inner().storage.is_some()
    }

    /// Sets the HTTP driver.
    pub fn set_http_driver(&self, driver: Arc<dyn HttpDriver>) {
        self.inner().http_driver = driver;
    }

    pub fn http_driver(&self) -> Arc<dyn HttpDriver> {
        self.inner().http_driver.clone()
    }

    /// Describes the request being handled, for the metadata of the dataset.
    /// Without it the dataset is attributed to the command line.
    pub fn set_request(&self, method: &str, uri: &str, ip: Option<&str>) {
        let mut inner = self.inner();
        inner.method = Some(method.to_owned());
        inner.uri = Some(uri.to_owned());
        inner.ip = ip.map(str::to_owned);
    }

    /// Sets the correlation id the frontend sent in the `phpdebugbar-request-id`
    /// header. It is sanitized and limited to 64 characters.
    pub fn set_correlation_id(&self, rid: &str) {
        let rid: String = rid
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
            .take(64)
            .collect();
        self.inner().rid = Some(rid).filter(|r| !r.is_empty());
    }

    /// Sends only the request id in the headers when a storage is set, so the
    /// frontend loads the data through the open handler.
    pub fn set_use_open_handler_for_headers(&self, enabled: bool) {
        self.inner().use_open_handler_for_headers = enabled;
    }

    /// Sets the editor used for links to source files, e.g. `vscode`.
    pub fn set_editor(&self, editor: &str) {
        self.inner().editor = Some(Editor::Name(editor.to_owned()));
        for collector in self.collectors() {
            if let Some(base) = collector.base() {
                base.configure_editor_links(|links| {
                    links.set_editor(editor);
                });
            }
        }
    }

    /// Sets a custom editor link template; `%f` is the file and `%l` the line,
    /// e.g. `vscode://file/%f:%l`.
    pub fn set_editor_template(&self, template: &str, use_ajax: bool) {
        let template = if use_ajax {
            format!("javascript:(()=>{{let r=new XMLHttpRequest;r.open('get','{template}');r.send();}})()")
        } else {
            template.to_owned()
        };
        self.inner().editor = Some(Editor::Template(template.clone()));
        for collector in self.collectors() {
            if let Some(base) = collector.base() {
                base.configure_editor_links(|links| links.set_template(&template, false));
            }
        }
    }

    /// Maps server paths to local paths in editor links, e.g.
    /// `/var/www/remote/` to `/home/local/`.
    pub fn set_remote_replacements(&self, replacements: Vec<(String, String)>) {
        self.inner().replacements = Some(replacements.clone());
        for collector in self.collectors() {
            if let Some(base) = collector.base() {
                base.configure_editor_links(|links| links.set_replacements(replacements.clone()));
            }
        }
    }

    // ------------------------------------------------------------------
    // Collecting

    /// Collects metadata about the current request.
    pub fn collect_meta_data(&self) -> Value {
        let id = self.current_request_id();
        let utime = now();
        let inner = self.inner();
        let mut meta = Map::new();
        meta.insert("id".into(), json!(id));
        meta.insert("datetime".into(), json!(format_datetime(utime)));
        meta.insert("utime".into(), json!(utime));
        if let Some(rid) = &inner.rid {
            meta.insert("rid".into(), json!(rid));
        }
        if inner.method.is_some() || inner.uri.is_some() {
            meta.insert("method".into(), json!(inner.method));
            meta.insert("uri".into(), json!(inner.uri));
            meta.insert("ip".into(), json!(inner.ip));
        } else {
            let exe = std::env::current_exe()
                .ok()
                .and_then(|p| p.to_str().map(str::to_owned));
            meta.insert("method".into(), json!("CLI"));
            meta.insert("uri".into(), json!(exe));
            meta.insert("ip".into(), json!("127.0.0.1"));
        }
        Value::Object(meta)
    }

    /// Collects the data from the collectors and saves it to the storage, if any.
    pub fn collect(&self) -> Value {
        let mut data = Map::new();
        data.insert("__meta".into(), self.collect_meta_data());

        let collectors = self.collectors();
        // Late collectors (the timeline) run last to catch items added during collection
        for late in [false, true] {
            for collector in collectors.iter().filter(|c| c.collects_late() == late) {
                data.insert(collector.name(), collector.collect());
            }
        }
        // Keep the order in which the collectors were added
        let mut ordered = Map::new();
        ordered.insert(
            "__meta".into(),
            data.remove("__meta").unwrap_or(Value::Null),
        );
        for collector in &collectors {
            if let Some((name, value)) = data.remove_entry(&collector.name()) {
                ordered.insert(name, value);
            }
        }
        let data = Value::Object(ordered);

        let id = self.current_request_id();
        let storage = {
            let mut inner = self.inner();
            inner.data = Some(data.clone());
            inner.storage.clone()
        };
        if let Some(storage) = storage {
            // A failing storage must never break the request being debugged
            let _ = storage.save(&id, &data);
        }
        data
    }

    /// Returns collected data, collecting it if that has not happened yet.
    pub fn data(&self) -> Value {
        let data = self.inner().data.clone();
        data.unwrap_or_else(|| self.collect())
    }

    /// Whether data has been collected for the current request.
    pub fn has_collected(&self) -> bool {
        self.inner().data.is_some()
    }

    /// Clears the collected data and resets all collectors for a new request.
    pub fn reset(&self) {
        {
            let mut inner = self.inner();
            inner.request_id = None;
            inner.data = None;
            inner.rid = None;
        }
        for collector in self.collectors() {
            collector.reset();
        }
    }

    // ------------------------------------------------------------------
    // Headers

    /// Returns HTTP headers containing the data, split in chunks.
    pub fn data_as_headers(
        &self,
        header_name: &str,
        max_header_length: usize,
        max_total_header_length: usize,
    ) -> Vec<(String, String)> {
        let json = json!({ "id": self.current_request_id(), "data": self.data() }).to_string();
        let mut data = raw_url_encode(&json);
        if data.len() > max_total_header_length {
            data = raw_url_encode(&json!({ "error": "Maximum header size exceeded" }).to_string());
        }
        // The encoded data is ASCII, so it can be split at any byte
        data.as_bytes()
            .chunks(max_header_length.max(1))
            .enumerate()
            .map(|(i, chunk)| {
                let name = if i == 0 {
                    header_name.to_owned()
                } else {
                    format!("{header_name}-{i}")
                };
                (name, String::from_utf8_lossy(chunk).into_owned())
            })
            .collect()
    }

    /// Returns the headers to add to an AJAX response: either the data itself,
    /// or just the request id when the open handler is used and a storage is set.
    pub fn headers(
        &self,
        use_open_handler: Option<bool>,
        header_name: &str,
        max_header_length: usize,
    ) -> Vec<(String, String)> {
        let (use_open_handler, stack_in_session) = {
            let inner = self.inner();
            (
                use_open_handler.unwrap_or(inner.use_open_handler_for_headers),
                inner.stack_always_use_session,
            )
        };
        if use_open_handler && self.is_data_persisted() {
            self.data();
            let mut headers = vec![(format!("{header_name}-id"), self.current_request_id())];
            // Stacked data can only be loaded by id when it is in the storage
            if !stack_in_session && self.has_stacked_data() {
                let ids = self.stacked_ids(true);
                if !ids.is_empty() {
                    headers.push((format!("{header_name}-stack"), json!(ids).to_string()));
                }
            }
            headers
        } else {
            self.data_as_headers(header_name, max_header_length, 250_000)
        }
    }

    /// Sends the data through the HTTP headers, using the HTTP driver.
    pub fn send_data_in_headers(&self, use_open_handler: Option<bool>) {
        let headers = self.headers(use_open_handler, "phpdebugbar", 4096);
        self.http_driver().set_headers(headers);
    }

    // ------------------------------------------------------------------
    // Stacked data

    fn init_stack_session(&self) -> Result<(Arc<dyn HttpDriver>, String)> {
        let (http, namespace) = {
            let inner = self.inner();
            (inner.http_driver.clone(), inner.stack_namespace.clone())
        };
        if !http.is_session_started() {
            return Err(DebugBarError::new(
                "Session must be started before using stack data in the debug bar",
            ));
        }
        if !http.has_session_value(&namespace) {
            http.set_session_value(&namespace, json!({}));
        }
        Ok((http, namespace))
    }

    /// Stacks the data in the session for later rendering, e.g. before a redirect.
    pub fn stack_data(&self) -> Result<()> {
        let (http, namespace) = self.init_stack_session()?;
        let in_session = !self.is_data_persisted() || self.inner().stack_always_use_session;
        let data = if in_session {
            self.data()
        } else {
            if !self.has_collected() {
                self.collect();
            }
            Value::Null
        };
        let mut stack = match http.get_session_value(&namespace) {
            Some(Value::Object(stack)) => stack,
            _ => Map::new(),
        };
        stack.insert(self.current_request_id(), data);
        http.set_session_value(&namespace, Value::Object(stack));
        Ok(())
    }

    fn stacked_value(&self, delete: bool) -> Result<Map<String, Value>> {
        let (http, namespace) = self.init_stack_session()?;
        let stacked = http.get_session_value(&namespace);
        if delete {
            http.delete_session_value(&namespace);
        }
        Ok(match stacked {
            Some(Value::Object(stack)) => stack,
            _ => Map::new(),
        })
    }

    /// Checks if there is stacked data in the session.
    pub fn has_stacked_data(&self) -> bool {
        self.stacked_value(false)
            .is_ok_and(|stack| !stack.is_empty())
    }

    /// Returns the data stacked in the session as `(id, data)` pairs,
    /// optionally removing it from the session.
    pub fn stacked_data(&self, delete: bool) -> Vec<(String, Value)> {
        let Ok(stacked) = self.stacked_value(delete) else {
            return Vec::new();
        };
        let storage = self
            .storage()
            .filter(|_| !self.inner().stack_always_use_session);
        stacked
            .into_iter()
            .map(|(id, data)| match &storage {
                Some(storage) => {
                    let data = storage.get(&id).unwrap_or(Value::Null);
                    (id, data)
                }
                None => (id, data),
            })
            .filter(|(_, data)| match data {
                Value::Null => false,
                Value::Object(map) => !map.is_empty(),
                _ => true,
            })
            .collect()
    }

    /// Returns the ids of the data stacked in the session.
    pub fn stacked_ids(&self, delete: bool) -> Vec<String> {
        self.stacked_value(delete)
            .map(|stack| stack.keys().cloned().collect())
            .unwrap_or_default()
    }

    /// Sets the key used in the session for stacked data.
    pub fn set_stack_data_session_namespace(&self, namespace: &str) {
        self.inner().stack_namespace = namespace.to_owned();
    }

    pub fn stack_data_session_namespace(&self) -> String {
        self.inner().stack_namespace.clone()
    }

    /// Keeps stacked data in the session even if a storage is set.
    pub fn set_stack_always_use_session_storage(&self, enabled: bool) {
        self.inner().stack_always_use_session = enabled;
    }

    pub fn is_stack_always_use_session_storage(&self) -> bool {
        self.inner().stack_always_use_session
    }
}
