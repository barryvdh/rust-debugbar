use super::{lock, CollectorBase, DataCollector, Widgets};
use crate::util::{html_escape, now, truncate_bytes};
use serde_json::{json, Map, Value};
use std::panic::Location;
use std::sync::{Arc, Mutex};

/// A message that can be added to the [`MessagesCollector`].
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// A plain string.
    Text(String),
    /// Any other value, rendered as an expandable tree.
    Value(Value),
    /// A clickable link.
    Link { text: String, url: String },
}

impl From<&str> for Message {
    fn from(s: &str) -> Self {
        Message::Text(s.to_owned())
    }
}

impl From<String> for Message {
    fn from(s: String) -> Self {
        Message::Text(s)
    }
}

impl From<&String> for Message {
    fn from(s: &String) -> Self {
        Message::Text(s.clone())
    }
}

impl From<Value> for Message {
    fn from(value: Value) -> Self {
        match value {
            Value::String(s) => Message::Text(s),
            other => Message::Value(other),
        }
    }
}

impl From<&Value> for Message {
    fn from(value: &Value) -> Self {
        value.clone().into()
    }
}

/// A source of messages that can be merged into a [`MessagesCollector`].
pub trait MessagesAggregate: Send + Sync {
    fn name(&self) -> String;
    /// Messages in the format produced by [`MessagesCollector::messages`].
    fn messages(&self) -> Vec<Value>;
}

struct State {
    messages: Vec<Value>,
    aggregates: Vec<Arc<dyn MessagesAggregate>>,
    collect_file: bool,
}

/// Provides a way to log messages.
pub struct MessagesCollector {
    name: String,
    base: CollectorBase,
    state: Mutex<State>,
}

impl Default for MessagesCollector {
    fn default() -> Self {
        Self::new("messages")
    }
}

macro_rules! level_methods {
    ($($(#[$doc:meta])* $name:ident),* $(,)?) => {
        $(
            $(#[$doc])*
            #[track_caller]
            pub fn $name(&self, message: impl Into<Message>) {
                self.push(message.into(), stringify!($name), None, Location::caller());
            }
        )*
    };
}

impl MessagesCollector {
    pub fn new(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            base: CollectorBase::new(),
            state: Mutex::new(State {
                messages: Vec::new(),
                aggregates: Vec::new(),
                collect_file: false,
            }),
        }
    }

    /// Links each message to the place in the source it was added from.
    /// Requires an editor to be configured on the debug bar.
    pub fn collect_file_trace(&self, enabled: bool) {
        lock(&self.state).collect_file = enabled;
    }

    /// Adds a message with a label (`info`, `warning`, `error`, ...).
    #[track_caller]
    pub fn add_message(&self, message: impl Into<Message>, label: &str) {
        self.push(message.into(), label, None, Location::caller());
    }

    /// Adds a message with context. `{key}` placeholders in a text message are
    /// replaced by the matching context values.
    #[track_caller]
    pub fn add_message_with_context(
        &self,
        message: impl Into<Message>,
        label: &str,
        context: Map<String, Value>,
    ) {
        self.push(message.into(), label, Some(context), Location::caller());
    }

    /// Adds a clickable link.
    #[track_caller]
    pub fn add_link(&self, text: &str, url: &str, label: &str) {
        self.push(
            Message::Link {
                text: text.to_owned(),
                url: url.to_owned(),
            },
            label,
            None,
            Location::caller(),
        );
    }

    /// PSR-3 style logging.
    #[track_caller]
    pub fn log(&self, level: &str, message: impl Into<Message>, context: Map<String, Value>) {
        self.push(message.into(), level, Some(context), Location::caller());
    }

    level_methods!(emergency, alert, critical, error, warning, notice, info, debug);

    fn push(
        &self,
        message: Message,
        label: &str,
        context: Option<Map<String, Value>>,
        caller: &Location<'_>,
    ) {
        let formatter = self.base.formatter();
        let context = context.filter(|c| !c.is_empty());

        let message = match (message, &context) {
            (Message::Text(text), Some(context)) => Message::Text(interpolate(&text, context)),
            (message, _) => message,
        };

        let is_string = matches!(message, Message::Text(_));
        let (mut text, mut html, mut message_json) = (Value::Null, Value::Null, Value::Null);
        let plain = match &message {
            Message::Text(s) => {
                text = formatter.format_var(&Value::String(s.clone()));
                s.clone()
            }
            Message::Link {
                text: link_text,
                url,
            } => {
                text = Value::String(format!("{link_text}: {url}"));
                html = Value::String(format!(
                    "<a href=\"{}\" target=\"_blank\" class=\"phpdebugbar-widgets-external-link\">{}</a>",
                    html_escape(url),
                    html_escape(link_text)
                ));
                link_text.clone()
            }
            Message::Value(value) => {
                let formatted = formatter.format_var(value);
                if formatter.is_json() && (formatted.is_object() || formatted.is_array()) {
                    message_json = formatted;
                } else {
                    // Scalars are shown as text in both modes
                    text = Value::String(plain_text(value));
                }
                plain_text(value)
            }
        };

        let (mut context_out, mut context_json) = (Value::Null, Value::Null);
        if let Some(context) = context {
            let mut plain_map = Map::new();
            let mut json_map = Map::new();
            for (key, value) in context {
                let formatted = formatter.format_var(&value);
                if formatter.is_json() {
                    json_map.insert(key.clone(), formatted);
                    plain_map.insert(key, Value::Null);
                } else {
                    plain_map.insert(
                        key,
                        Value::String(html_escape(formatted.as_str().unwrap_or_default())),
                    );
                }
            }
            context_out = Value::Object(plain_map);
            if formatter.is_json() {
                context_json = Value::Object(json_map);
            }
        }

        let time = now();
        let mut state = lock(&self.state);
        let link = if state.collect_file {
            self.base
                .editor_links()
                .link(caller.file(), Some(caller.line()))
                .unwrap_or(Value::Null)
        } else {
            Value::Null
        };
        state.messages.push(json!({
            "message": text,
            "message_html": html,
            "message_json": message_json,
            "is_string": is_string,
            "context": context_out,
            "context_json": context_json,
            "label": label,
            "time": time,
            "xdebug_link": link,
        }));
        drop(state);

        let measure = format!("[{label}]: {}", truncate_bytes(&plain, 100));
        self.base
            .add_time_measure(&self.name, &measure, Some(time), None, None);
    }

    /// Merges messages from another source into this collector.
    pub fn aggregate(&self, messages: Arc<dyn MessagesAggregate>) {
        lock(&self.state).aggregates.push(messages);
    }

    /// Returns all messages, including aggregated ones, ordered by time.
    pub fn messages(&self) -> Vec<Value> {
        let state = lock(&self.state);
        let mut messages = state.messages.clone();
        for aggregate in &state.aggregates {
            let name = aggregate.name();
            messages.extend(aggregate.messages().into_iter().map(|mut m| {
                if let Value::Object(map) = &mut m {
                    map.insert("collector".into(), Value::String(name.clone()));
                }
                m
            }));
        }
        messages.sort_by(|a, b| {
            a["time"]
                .as_f64()
                .unwrap_or(0.0)
                .total_cmp(&b["time"].as_f64().unwrap_or(0.0))
        });
        messages
    }

    /// Deletes all messages.
    pub fn clear(&self) {
        lock(&self.state).messages.clear();
    }
}

impl MessagesAggregate for MessagesCollector {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn messages(&self) -> Vec<Value> {
        MessagesCollector::messages(self)
    }
}

fn plain_text(value: &Value) -> String {
    match value {
        Value::Null => "null".into(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        Value::Array(items) => format!("array({})", items.len()),
        Value::Object(items) => format!("object({})", items.len()),
    }
}

/// Replaces `{key}` placeholders in a message with values from the context.
pub fn interpolate(message: &str, context: &Map<String, Value>) -> String {
    let mut out = String::with_capacity(message.len());
    let mut rest = message;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let replacement = after.find('}').and_then(|close| {
            context.get(&after[..close]).map(|value| {
                let rendered = match value {
                    Value::String(s) => s.clone(),
                    Value::Null => String::new(),
                    Value::Bool(_) | Value::Number(_) => value.to_string(),
                    Value::Array(_) | Value::Object(_) => format!("array{value}"),
                };
                (rendered, close)
            })
        });
        match replacement {
            Some((rendered, close)) => {
                out.push_str(&rendered);
                rest = &after[close + 1..];
            }
            None => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

impl DataCollector for MessagesCollector {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn collect(&self) -> Value {
        let messages = MessagesCollector::messages(self);
        json!({ "count": messages.len(), "messages": messages })
    }

    fn widgets(&self) -> Widgets {
        let name = &self.name;
        vec![
            (
                name.clone(),
                json!({
                    "icon": "logs",
                    "widget": "PhpDebugBar.Widgets.MessagesWidget",
                    "map": format!("{name}.messages"),
                    "default": "[]",
                }),
            ),
            (
                format!("{name}:badge"),
                json!({
                    "map": format!("{name}.count"),
                    "default": "null",
                }),
            ),
        ]
    }

    fn reset(&self) {
        lock(&self.state).messages.clear();
    }

    fn base(&self) -> Option<&CollectorBase> {
        Some(&self.base)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formatter::{DataFormatter, VarDumper};

    fn context(value: Value) -> Map<String, Value> {
        value.as_object().cloned().unwrap()
    }

    #[test]
    fn adds_messages() {
        let c = MessagesCollector::default();
        c.add_message("foobar", "info");
        let msgs = c.messages();
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0]["message"], "foobar");
        assert_eq!(msgs[0]["label"], "info");
        assert_eq!(msgs[0]["is_string"], true);
        assert_eq!(msgs[0]["context"], Value::Null);
    }

    #[test]
    fn level_helpers() {
        let c = MessagesCollector::default();
        c.debug("a");
        c.warning(String::from("b"));
        let labels: Vec<String> = c
            .messages()
            .iter()
            .map(|m| m["label"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(labels, ["debug", "warning"]);
    }

    #[test]
    fn structured_messages_use_json() {
        let c = MessagesCollector::default();
        c.add_message(json!({"toto": ["titi"]}), "debug");
        c.add_message(json!(42), "debug");
        let msgs = c.messages();
        assert_eq!(msgs[0]["message"], Value::Null);
        assert_eq!(msgs[0]["message_json"], json!({"toto": ["titi"]}));
        assert_eq!(msgs[0]["is_string"], false);
        assert_eq!(msgs[1]["message"], "42");
        assert_eq!(msgs[1]["message_json"], Value::Null);
    }

    #[test]
    fn text_dumper_renders_values_as_text() {
        let c = MessagesCollector::default();
        c.base()
            .unwrap()
            .set_formatter(DataFormatter::new(VarDumper::Text));
        c.add_message_with_context(json!(["a"]), "info", context(json!({"html": "<b>"})));
        let msgs = c.messages();
        assert_eq!(msgs[0]["message"], "array(1)");
        assert_eq!(msgs[0]["context"], json!({"html": "&lt;b&gt;"}));
        assert_eq!(msgs[0]["context_json"], Value::Null);
    }

    #[test]
    fn context_and_interpolation() {
        let c = MessagesCollector::default();
        c.log(
            "info",
            "Hello {name}! {missing} {n}",
            context(json!({"name": "World", "location": "Earth", "n": 3})),
        );
        let msg = &c.messages()[0];
        assert_eq!(msg["message"], "Hello World! {missing} 3");
        assert_eq!(
            msg["context"],
            json!({"name": null, "location": null, "n": null})
        );
        assert_eq!(
            msg["context_json"],
            json!({"name": "World", "location": "Earth", "n": 3})
        );
    }

    #[test]
    fn interpolates_complex_values() {
        let ctx = context(json!({"a": [1, 2], "b": null, "c": true}));
        assert_eq!(interpolate("{a}|{b}|{c}|{", &ctx), "array[1,2]||true|{");
    }

    #[test]
    fn links() {
        let c = MessagesCollector::default();
        c.add_link("Docs <1>", "https://example.com/?a=1&b=\"2\"", "info");
        let msg = &c.messages()[0];
        assert_eq!(msg["message"], "Docs <1>: https://example.com/?a=1&b=\"2\"");
        assert_eq!(
            msg["message_html"],
            "<a href=\"https://example.com/?a=1&amp;b=&quot;2&quot;\" target=\"_blank\" class=\"phpdebugbar-widgets-external-link\">Docs &lt;1&gt;</a>"
        );
    }

    #[test]
    fn aggregates_other_collectors() {
        let a = MessagesCollector::default();
        let b = Arc::new(MessagesCollector::new("other"));
        a.add_message("first", "info");
        b.add_message("second", "info");
        a.aggregate(b.clone());
        let msgs = a.messages();
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[1]["message"], "second");
        assert_eq!(msgs[1]["collector"], "other");
        assert_eq!(a.collect()["count"], 2);
    }

    #[test]
    fn file_trace_links() {
        let c = MessagesCollector::default();
        c.collect_file_trace(true);
        c.base().unwrap().configure_editor_links(|l| {
            l.set_editor("vscode");
        });
        c.info("here");
        let link = &c.messages()[0]["xdebug_link"];
        assert_eq!(link["filename"], "messages.rs");
        assert!(link["url"].as_str().unwrap().starts_with("vscode://file/"));
    }

    #[test]
    fn reset_and_clear() {
        let c = MessagesCollector::default();
        c.info("a");
        c.clear();
        assert!(c.messages().is_empty());
        c.info("a");
        c.reset();
        assert_eq!(c.collect()["count"], 0);
    }
}
