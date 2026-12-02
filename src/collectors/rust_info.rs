use super::{DataCollector, Widgets};
use serde_json::{json, Value};

/// Collects info about the Rust toolchain the application was built with.
#[derive(Default)]
pub struct RustInfoCollector;

impl RustInfoCollector {
    pub fn new() -> Self {
        Self
    }

    /// Version of the compiler this crate was built with.
    pub fn version() -> &'static str {
        env!("DEBUGBAR_RUSTC_VERSION")
    }
}

impl DataCollector for RustInfoCollector {
    fn name(&self) -> String {
        "rust".into()
    }

    fn collect(&self) -> Value {
        json!({
            "version": Self::version(),
            "profile": if cfg!(debug_assertions) { "debug" } else { "release" },
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
        })
    }

    fn widgets(&self) -> Widgets {
        vec![(
            "rust_version".into(),
            json!({
                "icon": "code",
                "tooltip": "Rust Version",
                "map": "rust.version",
                "default": "",
            }),
        )]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_compiler_version() {
        let data = RustInfoCollector.collect();
        let version = data["version"].as_str().unwrap();
        assert!(
            version.split('.').count() >= 3,
            "unexpected version {version}"
        );
    }
}
