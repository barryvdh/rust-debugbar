use debugbar::collectors::{ConfigCollector, DataCollector, MessagesCollector, TimeDataCollector};
use debugbar::storage::{MemoryStorage, Storage};
use debugbar::util::url_decode;
use debugbar::{DebugBar, HttpDriver, MemoryHttpDriver};
use serde_json::{json, Map, Value};
use std::sync::Arc;

#[derive(Debug)]
struct MockCollector(&'static str, Value);

impl DataCollector for MockCollector {
    fn name(&self) -> String {
        self.0.to_owned()
    }
    fn collect(&self) -> Value {
        self.1.clone()
    }
}

fn mock() -> MockCollector {
    MockCollector("mock", json!(["foo"]))
}

fn with_session(debugbar: &DebugBar) -> Arc<MemoryHttpDriver> {
    let driver = Arc::new(MemoryHttpDriver::with_session([]));
    debugbar.set_http_driver(driver.clone());
    driver
}

#[test]
fn add_collector() {
    let debugbar = DebugBar::new();
    debugbar.add_collector(mock()).unwrap();
    assert!(debugbar.has_collector("mock"));
    assert_eq!(debugbar.collector("mock").unwrap().name(), "mock");
    assert_eq!(debugbar.collectors().len(), 1);
}

#[test]
fn add_collector_with_same_name_fails() {
    let debugbar = DebugBar::new();
    debugbar.add_collector(mock()).unwrap();
    let err = debugbar.add_collector(mock()).unwrap_err();
    assert_eq!(err.to_string(), "'mock' is already a registered collector");
}

#[test]
fn reserved_and_missing_collectors() {
    let debugbar = DebugBar::new();
    assert!(debugbar
        .add_collector(MockCollector("__meta", json!(null)))
        .is_err());
    assert_eq!(
        debugbar.collector("nope").err().unwrap().to_string(),
        "'nope' is not a registered collector"
    );
    assert!(debugbar.remove_collector("nope").is_err());
    debugbar.add_collector(mock()).unwrap();
    debugbar.remove_collector("mock").unwrap();
    assert!(!debugbar.has_collector("mock"));
}

#[test]
fn typed_access() {
    let debugbar = DebugBar::standard();
    assert!(debugbar.get::<MessagesCollector>("messages").is_some());
    assert!(debugbar.get::<TimeDataCollector>("messages").is_none());
    assert!(debugbar.messages().is_some());
    assert!(debugbar.time().is_some());
    assert!(debugbar.exceptions().is_some());
    let names: Vec<String> = debugbar.collectors().iter().map(|c| c.name()).collect();
    assert_eq!(
        names,
        [
            "rust",
            "messages",
            "request",
            "time",
            "memory",
            "exceptions"
        ]
    );
}

#[test]
fn collect_and_storage() {
    let debugbar = DebugBar::new();
    let storage = Arc::new(MemoryStorage::default());
    debugbar.set_storage(Some(storage.clone()));
    debugbar.add_collector(mock()).unwrap();
    debugbar.set_request("GET", "/foo", Some("10.0.0.1"));
    debugbar.set_correlation_id("abc<>-1.2_3");

    let data = debugbar.collect();
    assert_eq!(data["mock"], json!(["foo"]));
    let meta = &data["__meta"];
    assert_eq!(meta["id"], debugbar.current_request_id());
    assert_eq!(meta["method"], "GET");
    assert_eq!(meta["uri"], "/foo");
    assert_eq!(meta["ip"], "10.0.0.1");
    assert_eq!(meta["rid"], "abc-1.2_3");
    assert!(meta["utime"].as_f64().unwrap() > 1.0e9);
    assert_eq!(meta["datetime"].as_str().unwrap().len(), 19);

    assert_eq!(storage.get(&debugbar.current_request_id()).unwrap(), data);
    assert_eq!(debugbar.data(), data);
}

#[test]
fn cli_meta_data() {
    let meta = DebugBar::new().collect_meta_data();
    assert_eq!(meta["method"], "CLI");
    assert_eq!(meta["ip"], "127.0.0.1");
    assert!(meta.get("rid").is_none());
}

#[test]
fn time_collector_collects_last() {
    let debugbar = DebugBar::standard();
    debugbar.link_time_collector();
    debugbar.messages().unwrap().info("on the timeline");
    let data = debugbar.collect();
    let keys: Vec<&String> = data.as_object().unwrap().keys().collect();
    assert_eq!(
        keys,
        [
            "__meta",
            "rust",
            "messages",
            "request",
            "time",
            "memory",
            "exceptions"
        ]
    );
    assert_eq!(
        data["time"]["measures"][0]["label"],
        "[info]: on the timeline"
    );
    assert_eq!(data["time"]["measures"][0]["collector"], "messages");
    assert_eq!(data["time"]["measures"][0]["group"], "Messages");
}

#[test]
fn reset() {
    let debugbar = DebugBar::standard();
    debugbar.messages().unwrap().info("a");
    let id = debugbar.current_request_id();
    debugbar.collect();
    debugbar.reset();
    assert!(!debugbar.has_collected());
    assert_ne!(debugbar.current_request_id(), id);
    assert_eq!(debugbar.collect()["messages"]["count"], 0);
}

#[test]
fn data_as_headers() {
    let debugbar = DebugBar::new();
    debugbar.add_collector(mock()).unwrap();
    let headers = debugbar.data_as_headers("phpdebugbar", 4096, 250_000);
    assert_eq!(headers.len(), 1);
    assert_eq!(headers[0].0, "phpdebugbar");
    let decoded: Value =
        serde_json::from_str(&url_decode(&headers[0].1.replace('+', "%2B"))).unwrap();
    assert_eq!(decoded["id"], debugbar.current_request_id());
    assert_eq!(decoded["data"]["mock"], json!(["foo"]));

    let chunks = debugbar.data_as_headers("phpdebugbar", 50, 250_000);
    assert!(chunks.len() > 1);
    assert_eq!(chunks[1].0, "phpdebugbar-1");
    assert!(chunks.iter().all(|(_, v)| v.len() <= 50));
    assert_eq!(
        chunks.iter().map(|(_, v)| v.as_str()).collect::<String>(),
        headers[0].1
    );

    let too_big = debugbar.data_as_headers("phpdebugbar", 4096, 10);
    assert!(url_decode(&too_big[0].1).contains("Maximum header size exceeded"));
}

#[test]
fn send_data_in_headers() {
    let debugbar = DebugBar::new();
    let driver = with_session(&debugbar);
    debugbar.add_collector(mock()).unwrap();

    debugbar.send_data_in_headers(None);
    assert_eq!(driver.take_headers()[0].0, "phpdebugbar");

    // With a storage and the open handler only the id is sent
    debugbar.set_storage(Some(Arc::new(MemoryStorage::default())));
    debugbar.send_data_in_headers(Some(true));
    assert_eq!(
        driver.take_headers(),
        vec![("phpdebugbar-id".to_owned(), debugbar.current_request_id())]
    );

    debugbar.set_use_open_handler_for_headers(true);
    debugbar.send_data_in_headers(None);
    assert_eq!(driver.take_headers()[0].0, "phpdebugbar-id");
}

#[test]
fn stacked_data_in_session() {
    let debugbar = DebugBar::new();
    let driver = with_session(&debugbar);
    debugbar.add_collector(mock()).unwrap();
    assert!(!debugbar.has_stacked_data());

    debugbar.stack_data().unwrap();
    let namespace = debugbar.stack_data_session_namespace();
    assert!(driver.has_session_value(&namespace));
    assert!(debugbar.has_stacked_data());

    let id = debugbar.current_request_id();
    let stacked = debugbar.stacked_data(true);
    assert_eq!(stacked.len(), 1);
    assert_eq!(stacked[0].0, id);
    assert_eq!(stacked[0].1["mock"], json!(["foo"]));
    assert!(!driver.has_session_value(&namespace));
    assert!(!debugbar.has_stacked_data());
}

#[test]
fn stacked_data_in_storage() {
    let debugbar = DebugBar::new();
    let driver = with_session(&debugbar);
    debugbar.set_storage(Some(Arc::new(MemoryStorage::default())));
    debugbar.add_collector(mock()).unwrap();
    debugbar.stack_data().unwrap();

    let id = debugbar.current_request_id();
    let namespace = debugbar.stack_data_session_namespace();
    // Only the id is kept in the session
    assert_eq!(
        driver.get_session_value(&namespace),
        Some(json!({ id.clone(): null }))
    );
    assert_eq!(debugbar.stacked_ids(false), std::slice::from_ref(&id));

    debugbar.send_data_in_headers(Some(true));
    let headers = driver.take_headers();
    assert_eq!(
        headers[1],
        ("phpdebugbar-stack".to_owned(), json!([id]).to_string())
    );

    // The headers consumed the stack; stack again and read the data back from the storage
    debugbar.stack_data().unwrap();
    assert_eq!(debugbar.stacked_data(true)[0].1["mock"], json!(["foo"]));
}

#[test]
fn stacking_needs_a_session() {
    let debugbar = DebugBar::new();
    let err = debugbar.stack_data().unwrap_err();
    assert_eq!(
        err.to_string(),
        "Session must be started before using stack data in the debug bar"
    );
    assert!(!debugbar.has_stacked_data());
    assert!(debugbar.stacked_data(true).is_empty());
}

#[test]
fn editor_and_formatter_apply_to_collectors() {
    let debugbar = DebugBar::new();
    debugbar.set_editor("vscode");
    debugbar.set_remote_replacements(vec![("/nope/remote/".into(), "/local/".into())]);
    debugbar.set_data_formatter(debugbar::formatter::DataFormatter::new(
        debugbar::formatter::VarDumper::Text,
    ));

    // Applied to collectors added later
    let config = debugbar
        .add_collector(ConfigCollector::new(Map::new()))
        .unwrap();
    let links = config.base().unwrap().editor_links();
    assert_eq!(links.template(), "vscode://file/%f:%l");
    assert_eq!(links.replacements().len(), 1);
    assert!(!config.base().unwrap().formatter().is_json());

    // ... and to existing ones
    debugbar.set_editor_template("x://%f", true);
    assert!(config
        .base()
        .unwrap()
        .editor_links()
        .template()
        .starts_with("javascript:"));
}
