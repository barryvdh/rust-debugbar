use super::{lock, variable_list_widget, CollectorBase, DataCollector, Widgets};
use serde_json::{json, Map, Value};
use std::sync::Mutex;

struct State {
    data: Map<String, Value>,
    show_uri_indicator: bool,
}

/// Collects info about the current request.
///
/// A Rust application has no global request state, so the framework integration
/// (or your own code) fills this collector through [`set`](Self::set).
pub struct RequestDataCollector {
    base: CollectorBase,
    state: Mutex<State>,
}

impl Default for RequestDataCollector {
    fn default() -> Self {
        Self::new()
    }
}

impl RequestDataCollector {
    pub fn new() -> Self {
        let base = CollectorBase::new();
        base.add_masked_keys(["cookie", "set-cookie", "x-api-key"]);
        Self {
            base,
            state: Mutex::new(State {
                data: Map::new(),
                show_uri_indicator: false,
            }),
        }
    }

    /// Sets one section of the request data, e.g. `uri`, `query`, `headers` or `cookies`.
    pub fn set(&self, key: &str, value: impl Into<Value>) {
        lock(&self.state).data.insert(key.to_owned(), value.into());
    }

    /// Replaces all request data.
    pub fn set_data(&self, data: Map<String, Value>) {
        lock(&self.state).data = data;
    }

    /// Shows the request URI as an indicator in the bar.
    pub fn set_show_uri_indicator(&self, show: bool) {
        lock(&self.state).show_uri_indicator = show;
    }

    /// Hides the values of the given keys.
    pub fn hide_keys<I, S>(&self, keys: I)
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        self.base.add_masked_keys(keys);
    }
}

impl DataCollector for RequestDataCollector {
    fn name(&self) -> String {
        "request".into()
    }

    fn collect(&self) -> Value {
        let formatter = self.base.formatter();
        let data = Value::Object(lock(&self.state).data.clone());
        let data = match self.base.masked_keys().hide(&data) {
            Value::Object(map) => Value::Object(
                map.iter()
                    .map(|(k, v)| (k.clone(), formatter.format_var(v)))
                    .collect(),
            ),
            other => other,
        };
        json!({ "data": data, "tooltip": null, "badge": null })
    }

    fn widgets(&self) -> Widgets {
        let mut widgets = vec![
            (
                "request".to_owned(),
                json!({
                    "icon": "arrows-left-right",
                    "widget": variable_list_widget(&self.base.formatter()),
                    "map": "request.data",
                    "default": "{}",
                }),
            ),
            (
                "request:badge".to_owned(),
                json!({ "map": "request.badge", "default": "null" }),
            ),
        ];
        if lock(&self.state).show_uri_indicator {
            widgets.push((
                "request_uri".into(),
                json!({
                    "icon": "share-3",
                    "map": "request.data.uri",
                    "link": "request",
                    "default": "",
                }),
            ));
            widgets.push((
                "request_uri:tooltip".into(),
                json!({ "map": "request.tooltip", "default": "{}" }),
            ));
        }
        widgets
    }

    fn reset(&self) {
        lock(&self.state).data.clear();
    }

    fn base(&self) -> Option<&CollectorBase> {
        Some(&self.base)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collects_and_masks() {
        let c = RequestDataCollector::new();
        c.set("uri", "/foo?bar=1");
        c.set("query", json!({"bar": "1", "token": "abcdefghijkl"}));
        c.set("headers", json!({"accept": "*/*", "cookie": "session=abcdefgh", "authorization": "Bearer abcdefgh"}));
        let data = c.collect();
        assert_eq!(data["data"]["uri"], "/foo?bar=1");
        assert_eq!(
            data["data"]["query"],
            json!({"bar": "1", "token": "ab***kl"})
        );
        assert_eq!(
            data["data"]["headers"],
            json!({"accept": "*/*", "cookie": "se***gh", "authorization": "Be***gh"})
        );
        assert_eq!(data["badge"], Value::Null);
    }

    #[test]
    fn uri_indicator() {
        let c = RequestDataCollector::new();
        assert_eq!(c.widgets().len(), 2);
        c.set_show_uri_indicator(true);
        let names: Vec<String> = c.widgets().into_iter().map(|w| w.0).collect();
        assert_eq!(
            names,
            [
                "request",
                "request:badge",
                "request_uri",
                "request_uri:tooltip"
            ]
        );
    }
}
