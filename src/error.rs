use std::fmt;

/// Error type for all debugbar operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DebugBarError(pub String);

impl DebugBarError {
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl fmt::Display for DebugBarError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for DebugBarError {}

impl From<std::io::Error> for DebugBarError {
    fn from(e: std::io::Error) -> Self {
        Self(e.to_string())
    }
}

impl From<serde_json::Error> for DebugBarError {
    fn from(e: serde_json::Error) -> Self {
        Self(e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, DebugBarError>;
