use crate::debugbar::DebugBar;
use crate::error::{DebugBarError, Result};
use crate::storage::{Filters, Storage};
use serde_json::{json, Value};
use std::sync::Arc;

/// A response produced by one of the handlers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HandlerResponse {
    pub content_type: &'static str,
    /// Extra headers, besides the content type.
    pub headers: Vec<(String, String)>,
    pub body: String,
}

/// Handler to list and open saved datasets.
///
/// Anyone who can reach this handler can read everything the debug bar has
/// collected, so never expose it in production.
pub struct OpenHandler {
    storage: Arc<dyn Storage>,
}

impl OpenHandler {
    /// Fails when the debug bar has no storage backend.
    pub fn new(debugbar: &DebugBar) -> Result<Self> {
        debugbar.storage().map(Self::with_storage).ok_or_else(|| {
            DebugBarError::new("DebugBar must have a storage backend to use OpenHandler")
        })
    }

    pub fn with_storage(storage: Arc<dyn Storage>) -> Self {
        Self { storage }
    }

    /// Handles a request given its (decoded) parameters and returns JSON.
    pub fn handle<K: AsRef<str>, V: AsRef<str>>(
        &self,
        request: &[(K, V)],
    ) -> Result<HandlerResponse> {
        let param = |name: &str| {
            request
                .iter()
                .find(|(k, _)| k.as_ref() == name)
                .map(|(_, v)| v.as_ref())
        };
        let op = param("op")
            .ok_or_else(|| DebugBarError::new("Missing operation parameter 'op' in request"))?;
        let response = match op {
            "find" => {
                let max = param("max").and_then(|v| v.parse().ok()).unwrap_or(20);
                let offset = param("offset").and_then(|v| v.parse().ok()).unwrap_or(0);
                let filters: Filters = ["utime", "ip", "uri", "method", "rid"]
                    .iter()
                    .filter_map(|key| param(key).map(|v| ((*key).to_owned(), v.to_owned())))
                    .collect();
                Value::Array(self.storage.find(&filters, max, offset)?)
            }
            "get" => {
                let id = param("id").ok_or_else(|| {
                    DebugBarError::new("Missing 'id' parameter in 'get' operation")
                })?;
                self.storage.get(id)?
            }
            "clear" => {
                self.storage.clear()?;
                json!({ "success": true })
            }
            other => return Err(DebugBarError::new(format!("Invalid operation '{other}'"))),
        };
        Ok(HandlerResponse {
            content_type: "application/json",
            headers: Vec::new(),
            body: response.to_string(),
        })
    }
}
