use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::Mutex;

/// Abstraction over the response headers and session of the host framework.
///
/// The session is only needed to [stack data](crate::DebugBar::stack_data)
/// across redirects.
pub trait HttpDriver: Send + Sync {
    /// Sets HTTP headers on the response.
    fn set_headers(&self, headers: Vec<(String, String)>);

    /// Checks if the session is started.
    fn is_session_started(&self) -> bool;

    fn set_session_value(&self, name: &str, value: Value);

    fn has_session_value(&self, name: &str) -> bool;

    fn get_session_value(&self, name: &str) -> Option<Value>;

    fn delete_session_value(&self, name: &str);
}

#[derive(Default)]
struct State {
    headers: Vec<(String, String)>,
    session: BTreeMap<String, Value>,
    session_started: bool,
}

/// An [`HttpDriver`] that keeps headers and session values in memory.
///
/// Framework integrations read the headers back after the request and persist
/// the session wherever suits them; it is also handy in tests.
#[derive(Default)]
pub struct MemoryHttpDriver {
    state: Mutex<State>,
}

impl MemoryHttpDriver {
    /// A driver without a session.
    pub fn new() -> Self {
        Self::default()
    }

    /// A driver with a started session holding the given values.
    pub fn with_session(values: impl IntoIterator<Item = (String, Value)>) -> Self {
        Self {
            state: Mutex::new(State {
                headers: Vec::new(),
                session: values.into_iter().collect(),
                session_started: true,
            }),
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Headers set so far.
    pub fn headers(&self) -> Vec<(String, String)> {
        self.state().headers.clone()
    }

    /// Removes and returns the headers set so far.
    pub fn take_headers(&self) -> Vec<(String, String)> {
        std::mem::take(&mut self.state().headers)
    }

    /// A copy of the session values.
    pub fn session(&self) -> BTreeMap<String, Value> {
        self.state().session.clone()
    }
}

impl HttpDriver for MemoryHttpDriver {
    fn set_headers(&self, headers: Vec<(String, String)>) {
        let mut state = self.state();
        for (name, value) in headers {
            state
                .headers
                .retain(|(n, _)| !n.eq_ignore_ascii_case(&name));
            state.headers.push((name, value));
        }
    }

    fn is_session_started(&self) -> bool {
        self.state().session_started
    }

    fn set_session_value(&self, name: &str, value: Value) {
        self.state().session.insert(name.to_owned(), value);
    }

    fn has_session_value(&self, name: &str) -> bool {
        self.state().session.contains_key(name)
    }

    fn get_session_value(&self, name: &str) -> Option<Value> {
        self.state().session.get(name).cloned()
    }

    fn delete_session_value(&self, name: &str) {
        self.state().session.remove(name);
    }
}
