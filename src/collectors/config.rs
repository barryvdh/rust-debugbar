use super::{lock, variable_list_widget, CollectorBase, DataCollector, Widgets};
use serde_json::{json, Map, Value};
use std::sync::Mutex;

/// Collects a set of key/value pairs, such as the application configuration.
pub struct ConfigCollector {
    name: String,
    base: CollectorBase,
    data: Mutex<Map<String, Value>>,
}

impl ConfigCollector {
    pub fn new(data: Map<String, Value>) -> Self {
        Self::with_name(data, "config")
    }

    pub fn with_name(data: Map<String, Value>, name: &str) -> Self {
        Self {
            name: name.to_owned(),
            base: CollectorBase::new(),
            data: Mutex::new(data),
        }
    }

    /// Replaces the data.
    pub fn set_data(&self, data: Map<String, Value>) {
        *lock(&self.data) = data;
    }
}

impl DataCollector for ConfigCollector {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn collect(&self) -> Value {
        let formatter = self.base.formatter();
        let masked = self
            .base
            .masked_keys()
            .hide(&Value::Object(lock(&self.data).clone()));
        match masked {
            Value::Object(map) => Value::Object(
                map.iter()
                    .map(|(k, v)| (k.clone(), formatter.format_var(v)))
                    .collect(),
            ),
            other => other,
        }
    }

    fn widgets(&self) -> Widgets {
        vec![(
            self.name.clone(),
            json!({
                "icon": "adjustments",
                "widget": variable_list_widget(&self.base.formatter()),
                "map": self.name,
                "default": "{}",
            }),
        )]
    }

    fn reset(&self) {
        lock(&self.data).clear();
    }

    fn base(&self) -> Option<&CollectorBase> {
        Some(&self.base)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formatter::{DataFormatter, VarDumper};

    fn map(value: Value) -> Map<String, Value> {
        value.as_object().cloned().unwrap()
    }

    #[test]
    fn collects_and_masks() {
        let c = ConfigCollector::new(map(
            json!({"s": "bar", "a": [], "o": {"k": 1}, "db_password": "hunter2"}),
        ));
        assert_eq!(
            c.collect(),
            json!({"s": "bar", "a": [], "o": {"k": 1}, "db_password": "hu***"})
        );
        assert_eq!(
            c.widgets()[0].1["widget"],
            "PhpDebugBar.Widgets.JsonVariableListWidget"
        );
    }

    #[test]
    fn text_dumper_and_name() {
        let c = ConfigCollector::with_name(map(json!({"n": 1, "a": [1]})), "settings");
        c.base()
            .unwrap()
            .set_formatter(DataFormatter::new(VarDumper::Text));
        assert_eq!(c.name(), "settings");
        assert_eq!(c.collect(), json!({"n": "1", "a": "[\n  1\n]"}));
        assert_eq!(
            c.widgets()[0].1["widget"],
            "PhpDebugBar.Widgets.VariableListWidget"
        );
        assert_eq!(c.widgets()[0].1["map"], "settings");
    }

    #[test]
    fn set_data_and_reset() {
        let c = ConfigCollector::new(Map::new());
        c.set_data(map(json!({"a": 1})));
        assert_eq!(c.collect(), json!({"a": 1}));
        c.reset();
        assert_eq!(c.collect(), json!({}));
    }
}
