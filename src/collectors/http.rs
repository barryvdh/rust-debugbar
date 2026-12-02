use super::{lock, Assets, CollectorBase, DataCollector, Widgets};
use crate::formatter::format_duration;
use crate::util::now;
use serde_json::{json, Map, Value};
use std::sync::Mutex;

/// Collects outgoing HTTP requests.
pub struct HttpCollector {
    name: String,
    base: CollectorBase,
    requests: Mutex<Vec<Value>>,
}

impl Default for HttpCollector {
    fn default() -> Self {
        Self::new("http")
    }
}

impl HttpCollector {
    pub fn new(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            base: CollectorBase::new(),
            requests: Mutex::new(Vec::new()),
        }
    }

    /// Adds a request. `duration` is in seconds; `details` can hold anything
    /// worth showing, such as headers or the response.
    pub fn add_request(
        &self,
        method: &str,
        url: &str,
        status: Option<u16>,
        duration: Option<f64>,
        details: Map<String, Value>,
    ) {
        let formatter = self.base.formatter();
        let details = match self.base.masked_keys().hide(&Value::Object(details)) {
            Value::Object(map) => map
                .iter()
                .map(|(k, v)| (k.clone(), formatter.format_var(v)))
                .collect(),
            _ => Map::new(),
        };
        let duration = duration.filter(|d| *d > 0.0);
        lock(&self.requests).push(json!({
            "method": method,
            "url": url,
            "status": status,
            "duration": duration.map(format_duration),
            "details": details,
            "details_html": false,
        }));
        let end = now();
        let start = end - duration.unwrap_or(0.0);
        self.base.add_time_measure(
            &self.name,
            &format!("{method} {url}"),
            Some(start),
            Some(end),
            None,
        );
    }
}

impl DataCollector for HttpCollector {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn collect(&self) -> Value {
        let requests = lock(&self.requests).clone();
        json!({ "nb_requests": requests.len(), "requests": requests })
    }

    fn widgets(&self) -> Widgets {
        let name = &self.name;
        vec![
            (
                name.clone(),
                json!({
                    "icon": "mobiledata",
                    "widget": "PhpDebugBar.Widgets.HttpWidget",
                    "map": format!("{name}.requests"),
                    "default": "[]",
                }),
            ),
            (
                format!("{name}:badge"),
                json!({ "map": format!("{name}.nb_requests"), "default": 0 }),
            ),
        ]
    }

    fn assets(&self) -> Option<Assets> {
        Some(Assets::bundled(&[], &["widgets/http/widget.js"]))
    }

    fn reset(&self) {
        lock(&self.requests).clear();
    }

    fn base(&self) -> Option<&CollectorBase> {
        Some(&self.base)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collects_requests() {
        let c = HttpCollector::default();
        let details = json!({"headers": {"Authorization": "Bearer abcdefgh", "Accept": "*/*"}});
        c.add_request(
            "GET",
            "https://example.com",
            Some(200),
            Some(0.00684),
            details.as_object().cloned().unwrap(),
        );
        c.add_request("POST", "https://example.com", None, None, Map::new());
        let data = c.collect();
        assert_eq!(data["nb_requests"], 2);
        assert_eq!(data["requests"][0]["duration"], "6.84ms");
        assert_eq!(
            data["requests"][0]["details"]["headers"],
            json!({"Authorization": "Be***gh", "Accept": "*/*"})
        );
        assert_eq!(data["requests"][1]["status"], Value::Null);
        assert_eq!(data["requests"][1]["duration"], Value::Null);
    }
}
