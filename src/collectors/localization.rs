use super::{lock, DataCollector, Widgets};
use serde_json::{json, Value};
use std::sync::Mutex;

/// Collects the locale and translation domain in use.
pub struct LocalizationCollector {
    state: Mutex<(String, String)>,
}

impl Default for LocalizationCollector {
    fn default() -> Self {
        Self::from_env()
    }
}

impl LocalizationCollector {
    pub fn new(locale: &str, domain: &str) -> Self {
        Self {
            state: Mutex::new((locale.to_owned(), domain.to_owned())),
        }
    }

    /// Reads the locale from `LC_ALL`, `LC_MESSAGES` or `LANG` and the domain from `TEXTDOMAIN`.
    pub fn from_env() -> Self {
        let locale = ["LC_ALL", "LC_MESSAGES", "LANG"]
            .iter()
            .find_map(|key| std::env::var(key).ok().filter(|v| !v.is_empty()))
            .unwrap_or_else(|| "C".into());
        let domain = std::env::var("TEXTDOMAIN").unwrap_or_else(|_| "messages".into());
        Self::new(&locale, &domain)
    }

    pub fn set_locale(&self, locale: &str) {
        lock(&self.state).0 = locale.to_owned();
    }

    pub fn set_domain(&self, domain: &str) {
        lock(&self.state).1 = domain.to_owned();
    }
}

impl DataCollector for LocalizationCollector {
    fn name(&self) -> String {
        "localization".into()
    }

    fn collect(&self) -> Value {
        let state = lock(&self.state);
        json!({ "locale": state.0, "domain": state.1 })
    }

    fn widgets(&self) -> Widgets {
        vec![
            (
                "domain".into(),
                json!({ "icon": "bookmark", "map": "localization.domain" }),
            ),
            (
                "locale".into(),
                json!({ "icon": "flag", "map": "localization.locale" }),
            ),
        ]
    }
}
