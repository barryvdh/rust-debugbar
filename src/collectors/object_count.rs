use super::{lock, DataCollector, Widgets};
use serde_json::{json, Map, Value};
use std::sync::Mutex;

struct State {
    count: i64,
    /// Type name to counts per key, in insertion order.
    list: Vec<(String, Vec<(String, i64)>)>,
    summary: Vec<(String, i64)>,
    collect_summary: bool,
    key_map: Value,
}

/// Counts occurrences of things by type, e.g. models loaded or events fired.
pub struct ObjectCountCollector {
    name: String,
    icon: String,
    state: Mutex<State>,
}

impl Default for ObjectCountCollector {
    fn default() -> Self {
        Self::new("counter", "box")
    }
}

fn bump(list: &mut Vec<(String, i64)>, key: &str, count: i64) {
    match list.iter_mut().find(|(k, _)| k == key) {
        Some((_, total)) => *total += count,
        None => list.push((key.to_owned(), count)),
    }
}

impl ObjectCountCollector {
    pub fn new(name: &str, icon: &str) -> Self {
        Self {
            name: name.to_owned(),
            icon: icon.to_owned(),
            state: Mutex::new(State {
                count: 0,
                list: Vec::new(),
                summary: Vec::new(),
                collect_summary: false,
                key_map: json!({"value": "Count"}),
            }),
        }
    }

    /// Sets the columns to show: either a list of keys or an object of key to label.
    pub fn set_key_map(&self, key_map: Value) {
        lock(&self.state).key_map = key_map;
    }

    /// Shows totals per key as badges.
    pub fn collect_count_summary(&self, enable: bool) {
        lock(&self.state).collect_summary = enable;
    }

    /// Counts a type by name, under the default `value` key.
    pub fn count(&self, class: &str) {
        self.count_class(class, 1, "value");
    }

    /// Counts a Rust type under the default `value` key.
    pub fn count_type<T: ?Sized>(&self) {
        self.count_class(std::any::type_name::<T>(), 1, "value");
    }

    /// Adds `count` to the given key of a type.
    pub fn count_class(&self, class: &str, count: i64, key: &str) {
        let mut state = lock(&self.state);
        if state.collect_summary {
            bump(&mut state.summary, key, count);
        }
        let pos = match state.list.iter().position(|(c, _)| c == class) {
            Some(pos) => pos,
            None => {
                state.list.push((class.to_owned(), Vec::new()));
                state.list.len() - 1
            }
        };
        bump(&mut state.list[pos].1, key, count);
        state.count += count;
    }
}

fn to_map(list: &[(String, i64)]) -> Map<String, Value> {
    list.iter().map(|(k, v)| (k.clone(), json!(v))).collect()
}

impl DataCollector for ObjectCountCollector {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn collect(&self) -> Value {
        let mut state = lock(&self.state);
        state.list.sort_by_key(|(_, counts)| {
            std::cmp::Reverse(counts.iter().map(|(_, n)| *n).sum::<i64>())
        });
        let data: Map<String, Value> = state
            .list
            .iter()
            .map(|(class, counts)| (class.clone(), Value::Object(to_map(counts))))
            .collect();
        let mut collect = json!({
            "data": data,
            "count": state.count,
            "key_map": state.key_map,
            "is_counter": true,
        });
        if state.collect_summary {
            collect["badges"] = Value::Object(to_map(&state.summary));
        }
        collect
    }

    fn widgets(&self) -> Widgets {
        let name = &self.name;
        vec![
            (
                name.clone(),
                json!({
                    "icon": self.icon,
                    "widget": "PhpDebugBar.Widgets.TableVariableListWidget",
                    "map": name,
                    "default": "{}",
                }),
            ),
            (
                format!("{name}:badge"),
                json!({ "map": format!("{name}.count"), "default": 0 }),
            ),
        ]
    }

    fn reset(&self) {
        let mut state = lock(&self.state);
        state.list.clear();
        state.summary.clear();
        state.count = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_and_sorts() {
        let c = ObjectCountCollector::default();
        c.collect_count_summary(true);
        c.count("User");
        c.count_class("Post", 2, "retrieved");
        c.count_class("Post", 1, "saved");
        c.count_type::<String>();
        let data = c.collect();
        assert_eq!(data["count"], 5);
        assert_eq!(data["is_counter"], true);
        let keys: Vec<&String> = data["data"].as_object().unwrap().keys().collect();
        assert_eq!(keys[0], "Post");
        assert_eq!(data["data"]["Post"], json!({"retrieved": 2, "saved": 1}));
        assert_eq!(data["data"]["alloc::string::String"], json!({"value": 1}));
        assert_eq!(
            data["badges"],
            json!({"value": 2, "retrieved": 2, "saved": 1})
        );
        c.reset();
        assert_eq!(c.collect()["count"], 0);
    }
}
