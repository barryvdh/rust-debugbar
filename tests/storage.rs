use debugbar::storage::{FileStorage, Filters, MemoryStorage, Storage};
use debugbar::{DebugBar, OpenHandler};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;

fn dataset(n: u32, uri: &str, method: &str) -> (String, Value) {
    let id = format!("id{n:04}");
    let data = json!({
        "__meta": {"id": id, "utime": 1000.0 + f64::from(n), "datetime": "2026-01-01 00:00:00", "uri": uri, "ip": "127.0.0.1", "method": method, "rid": format!("rid{n}")},
        "payload": n,
    });
    (id, data)
}

fn fill(storage: &dyn Storage) {
    for (n, uri, method) in [
        (1, "/foo", "GET"),
        (2, "/foo/bar", "POST"),
        (3, "/baz", "GET"),
        (4, "/foo/qux", "GET"),
    ] {
        let (id, data) = dataset(n, uri, method);
        storage.save(&id, &data).unwrap();
    }
}

fn filters(pairs: &[(&str, &str)]) -> Filters {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

fn ids(results: &[Value]) -> Vec<String> {
    results
        .iter()
        .map(|m| m["id"].as_str().unwrap().to_owned())
        .collect()
}

/// Behaviour every storage backend shares.
fn check_storage(storage: &dyn Storage) {
    fill(storage);

    assert_eq!(storage.get("id0002").unwrap()["payload"], 2);
    assert_eq!(storage.get("missing").unwrap(), json!({}));

    // Newest first, with paging
    assert_eq!(
        ids(&storage.find(&vec![], 20, 0).unwrap()),
        ["id0004", "id0003", "id0002", "id0001"]
    );
    assert_eq!(
        ids(&storage.find(&vec![], 2, 0).unwrap()),
        ["id0004", "id0003"]
    );
    assert_eq!(
        ids(&storage.find(&vec![], 2, 1).unwrap()),
        ["id0003", "id0002"]
    );
    assert_eq!(ids(&storage.find(&vec![], 20, 3).unwrap()), ["id0001"]);

    // Filters
    assert_eq!(
        ids(&storage.find(&filters(&[("uri", "/foo*")]), 20, 0).unwrap()),
        ["id0004", "id0002", "id0001"]
    );
    assert_eq!(
        ids(&storage.find(&filters(&[("uri", "/foo*")]), 1, 1).unwrap()),
        ["id0002"]
    );
    assert_eq!(
        ids(&storage
            .find(&filters(&[("uri", "/foo"), ("method", "GET")]), 20, 0)
            .unwrap()),
        ["id0001"]
    );
    assert_eq!(
        ids(&storage
            .find(&filters(&[("method", "POST")]), 20, 0)
            .unwrap()),
        ["id0002"]
    );
    assert_eq!(
        ids(&storage.find(&filters(&[("rid", "rid3")]), 20, 0).unwrap()),
        ["id0003"]
    );
    assert_eq!(
        ids(&storage.find(&filters(&[("utime", "1002")]), 20, 0).unwrap()),
        ["id0004", "id0003"]
    );
    assert!(storage
        .find(&filters(&[("ip", "10.*")]), 20, 0)
        .unwrap()
        .is_empty());

    // Saving again replaces
    let (id, mut data) = dataset(2, "/foo/bar", "POST");
    data["payload"] = json!("changed");
    storage.save(&id, &data).unwrap();
    assert_eq!(storage.get("id0002").unwrap()["payload"], "changed");
    assert_eq!(storage.find(&vec![], 20, 0).unwrap().len(), 4);

    // Everything here is far older than an hour
    storage.prune(1).unwrap();
    storage.clear().unwrap();
    assert!(storage.find(&vec![], 20, 0).unwrap().is_empty());
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("debugbar-test-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

#[test]
fn memory_storage() {
    check_storage(&MemoryStorage::default());

    let storage = MemoryStorage::new(2);
    fill(&storage);
    assert_eq!(storage.len(), 2);
    assert_eq!(
        ids(&storage.find(&vec![], 20, 0).unwrap()),
        ["id0004", "id0003"]
    );
    storage.prune(1).unwrap();
    assert!(storage.is_empty());
}

#[test]
fn file_storage() {
    let dir = temp_dir("file");
    let storage = FileStorage::new(&dir);
    storage.set_auto_prune(None, None);
    assert!(storage.find(&vec![], 20, 0).unwrap().is_empty());
    check_storage(&storage);
    assert!(dir.join(".gitignore").exists());

    // Ids cannot escape the directory
    assert_eq!(
        storage.make_filename("../../etc/passwd"),
        dir.join("passwd.json")
    );

    // Files are fresh, so pruning by age keeps them
    fill(&storage);
    storage.prune(1).unwrap();
    assert_eq!(storage.find(&vec![], 20, 0).unwrap().len(), 4);
    storage.prune(0).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
}

#[cfg(feature = "sqlite")]
#[test]
fn sqlite_storage() {
    use debugbar::storage::SqliteStorage;

    let storage = SqliteStorage::in_memory().unwrap();
    storage.set_auto_prune(None, None);
    fill(&storage);
    assert_eq!(storage.count().unwrap(), 4);
    storage.prune(1).unwrap();
    assert_eq!(storage.count().unwrap(), 0);
    check_storage(&storage);

    let dir = temp_dir("sqlite");
    let path = dir.join("nested/debugbar.sqlite");
    {
        let storage = SqliteStorage::new(&path).unwrap();
        fill(&storage);
    }
    assert_eq!(SqliteStorage::new(&path).unwrap().count().unwrap(), 4);
    assert!(SqliteStorage::with_table(&path, "bad name;").is_err());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn open_handler() {
    let debugbar = DebugBar::new();
    assert_eq!(
        OpenHandler::new(&debugbar).err().unwrap().to_string(),
        "DebugBar must have a storage backend to use OpenHandler"
    );

    let storage = Arc::new(MemoryStorage::default());
    fill(storage.as_ref());
    debugbar.set_storage(Some(storage));
    let handler = OpenHandler::new(&debugbar).unwrap();

    let response = handler
        .handle(&[
            ("op", "find"),
            ("max", "2"),
            ("offset", "1"),
            ("uri", "/foo*"),
        ])
        .unwrap();
    assert_eq!(response.content_type, "application/json");
    let found: Value = serde_json::from_str(&response.body).unwrap();
    assert_eq!(ids(found.as_array().unwrap()), ["id0002", "id0001"]);

    let response = handler.handle(&[("op", "get"), ("id", "id0003")]).unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&response.body).unwrap()["payload"],
        3
    );

    assert_eq!(
        handler.handle(&[("op", "get")]).unwrap_err().to_string(),
        "Missing 'id' parameter in 'get' operation"
    );
    assert_eq!(
        handler.handle(&[("op", "nope")]).unwrap_err().to_string(),
        "Invalid operation 'nope'"
    );
    assert_eq!(
        handler.handle(&[("id", "x")]).unwrap_err().to_string(),
        "Missing operation parameter 'op' in request"
    );

    assert_eq!(
        handler.handle(&[("op", "clear")]).unwrap().body,
        "{\"success\":true}"
    );
    assert_eq!(handler.handle(&[("op", "find")]).unwrap().body, "[]");
}
