use super::{lock, DataCollector};
use serde_json::Value;
use std::cmp::Ordering;
use std::sync::{Arc, Mutex};

/// How aggregated data is sorted.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Sort {
    #[default]
    None,
    /// Sort the values themselves.
    Values,
    /// Sort by a property of each item.
    Property(String),
}

struct State {
    merge_property: Option<String>,
    sort: Sort,
    collectors: Vec<Arc<dyn DataCollector>>,
}

/// Aggregates data from multiple collectors into one.
///
/// ```
/// use debugbar::collectors::{AggregatedCollector, DataCollector, MessagesCollector, Sort};
/// use std::sync::Arc;
///
/// let aggregated = AggregatedCollector::new("all_messages", Some("messages"), Sort::Property("time".into()));
/// aggregated.add_collector(Arc::new(MessagesCollector::new("mails")));
/// aggregated.add_collector(Arc::new(MessagesCollector::new("logs")));
/// assert!(aggregated.collect().is_array());
/// ```
pub struct AggregatedCollector {
    name: String,
    state: Mutex<State>,
}

impl AggregatedCollector {
    /// `merge_property` selects the property of each collector's data to merge.
    pub fn new(name: &str, merge_property: Option<&str>, sort: Sort) -> Self {
        Self {
            name: name.to_owned(),
            state: Mutex::new(State {
                merge_property: merge_property.map(str::to_owned),
                sort,
                collectors: Vec::new(),
            }),
        }
    }

    pub fn add_collector(&self, collector: Arc<dyn DataCollector>) {
        let mut state = lock(&self.state);
        let name = collector.name();
        state.collectors.retain(|c| c.name() != name);
        state.collectors.push(collector);
    }

    pub fn collectors(&self) -> Vec<Arc<dyn DataCollector>> {
        lock(&self.state).collectors.clone()
    }

    pub fn collector(&self, name: &str) -> Option<Arc<dyn DataCollector>> {
        lock(&self.state)
            .collectors
            .iter()
            .find(|c| c.name() == name)
            .cloned()
    }

    pub fn set_merge_property(&self, property: Option<&str>) {
        lock(&self.state).merge_property = property.map(str::to_owned);
    }

    pub fn set_sort(&self, sort: Sort) {
        lock(&self.state).sort = sort;
    }
}

fn compare(a: &Value, b: &Value) -> Ordering {
    match (a, b) {
        (Value::Number(a), Value::Number(b)) => a
            .as_f64()
            .unwrap_or(0.0)
            .total_cmp(&b.as_f64().unwrap_or(0.0)),
        (Value::String(a), Value::String(b)) => a.cmp(b),
        (Value::Bool(a), Value::Bool(b)) => a.cmp(b),
        _ => a.to_string().cmp(&b.to_string()),
    }
}

impl DataCollector for AggregatedCollector {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn collect(&self) -> Value {
        let (collectors, merge_property, sort) = {
            let state = lock(&self.state);
            (
                state.collectors.clone(),
                state.merge_property.clone(),
                state.sort.clone(),
            )
        };
        let mut items = Vec::new();
        let mut map = serde_json::Map::new();
        for collector in collectors {
            let mut data = collector.collect();
            if let Some(property) = &merge_property {
                data = data.get(property).cloned().unwrap_or(Value::Null);
            }
            match data {
                Value::Array(list) => items.extend(list),
                Value::Object(object) => map.extend(object),
                Value::Null => {}
                other => items.push(other),
            }
        }
        if items.is_empty() && !map.is_empty() && sort == Sort::None {
            return Value::Object(map);
        }
        items.extend(map.into_iter().map(|(_, v)| v));
        match sort {
            Sort::None => {}
            Sort::Values => items.sort_by(compare),
            Sort::Property(property) => items.sort_by(|a, b| {
                compare(
                    a.get(&property).unwrap_or(&Value::Null),
                    b.get(&property).unwrap_or(&Value::Null),
                )
            }),
        }
        Value::Array(items)
    }

    fn reset(&self) {
        for collector in self.collectors() {
            collector.reset();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct Mock(&'static str, Value);

    impl DataCollector for Mock {
        fn name(&self) -> String {
            self.0.into()
        }
        fn collect(&self) -> Value {
            self.1.clone()
        }
    }

    #[test]
    fn add_collector() {
        let c = AggregatedCollector::new("test", None, Sort::None);
        c.add_collector(Arc::new(Mock("mock", json!([]))));
        assert_eq!(c.collectors().len(), 1);
        assert!(c.collector("mock").is_some());
        assert!(c.collector("nope").is_none());
    }

    #[test]
    fn collects() {
        let c = AggregatedCollector::new("test", None, Sort::None);
        c.add_collector(Arc::new(Mock("m1", json!(["foo", "bar"]))));
        c.add_collector(Arc::new(Mock("m2", json!(["bar", "foo"]))));
        assert_eq!(c.collect(), json!(["foo", "bar", "bar", "foo"]));
    }

    #[test]
    fn merges_property() {
        let c = AggregatedCollector::new("test", Some("foo"), Sort::None);
        c.add_collector(Arc::new(Mock("m1", json!({"foo": ["bar"], "id": 1}))));
        c.add_collector(Arc::new(Mock("m2", json!({"foo": ["foo"], "id": 2}))));
        assert_eq!(c.collect(), json!(["bar", "foo"]));
    }

    #[test]
    fn sorts() {
        let c = AggregatedCollector::new("test", None, Sort::Property("foo".into()));
        c.add_collector(Arc::new(Mock(
            "m1",
            json!([{"foo": 1, "id": 1}, {"foo": 5, "id": 1}]),
        )));
        c.add_collector(Arc::new(Mock(
            "m2",
            json!([{"foo": 4, "id": 2}, {"foo": 3, "id": 2}]),
        )));
        let foos: Vec<i64> = c
            .collect()
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v["foo"].as_i64().unwrap())
            .collect();
        assert_eq!(foos, [1, 3, 4, 5]);

        c.set_sort(Sort::Values);
        c.set_merge_property(None);
        let c2 = AggregatedCollector::new("test", None, Sort::Values);
        c2.add_collector(Arc::new(Mock("m1", json!(["b", "c"]))));
        c2.add_collector(Arc::new(Mock("m2", json!(["a"]))));
        assert_eq!(c2.collect(), json!(["a", "b", "c"]));
    }

    #[test]
    fn merges_objects() {
        let c = AggregatedCollector::new("test", None, Sort::None);
        c.add_collector(Arc::new(Mock("m1", json!({"a": 1}))));
        c.add_collector(Arc::new(Mock("m2", json!({"b": 2}))));
        assert_eq!(c.collect(), json!({"a": 1, "b": 2}));
    }
}
