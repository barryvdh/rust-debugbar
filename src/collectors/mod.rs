//! Data collectors gather information during a request.

mod aggregated;
mod config;
mod exceptions;
mod http;
mod localization;
mod memory;
mod messages;
mod object_count;
mod query;
mod request;
mod rust_info;
mod template;
mod time;

pub use aggregated::{AggregatedCollector, Sort};
pub use config::ConfigCollector;
pub use exceptions::ExceptionsCollector;
pub use http::HttpCollector;
pub use localization::LocalizationCollector;
pub use memory::MemoryCollector;
pub use messages::{Message, MessagesAggregate, MessagesCollector};
pub use object_count::ObjectCountCollector;
pub use query::{QueryCollector, TracedStatement};
pub use request::RequestDataCollector;
pub use rust_info::RustInfoCollector;
pub use template::{CollectData, TemplateCollector, TemplateGrouping};
pub use time::TimeDataCollector;

use crate::formatter::{DataFormatter, EditorLinks, MaskedKeys};
use serde_json::{Map, Value};
use std::any::Any;
use std::sync::{Arc, Mutex, MutexGuard, RwLock};

/// Controls (tabs and indicators) a collector adds to the debug bar, in order.
/// Each entry is the control name and its options.
pub type Widgets = Vec<(String, Value)>;

/// Extra frontend assets needed by a collector or added to the renderer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Assets {
    /// Directory on disk the `css` and `js` files are relative to.
    /// When unset the files bundled with this crate are used.
    pub base_path: Option<String>,
    /// URL the `css` and `js` files are relative to.
    pub base_url: Option<String>,
    pub css: Vec<String>,
    pub js: Vec<String>,
    pub inline_css: Vec<String>,
    pub inline_js: Vec<String>,
    pub inline_head: Vec<String>,
}

impl Assets {
    /// Assets shipped with this crate, relative to the resources directory.
    pub fn bundled(css: &[&str], js: &[&str]) -> Self {
        Self {
            css: css.iter().map(|s| (*s).to_owned()).collect(),
            js: js.iter().map(|s| (*s).to_owned()).collect(),
            ..Self::default()
        }
    }
}

/// A data collector.
///
/// Collectors are shared between the application and the debug bar, so every
/// method takes `&self`; implementations use interior mutability.
pub trait DataCollector: Any + Send + Sync {
    /// Unique name of the collector.
    fn name(&self) -> String;

    /// Called by the debug bar when data needs to be collected.
    fn collect(&self) -> Value;

    /// Controls to show in the debug bar for this collector.
    fn widgets(&self) -> Widgets {
        Vec::new()
    }

    /// Extra frontend assets this collector needs.
    fn assets(&self) -> Option<Assets> {
        None
    }

    /// Clears collected data so the collector can be reused for another request.
    fn reset(&self) {}

    /// Shared settings (formatter, editor links, masking), if the collector has them.
    fn base(&self) -> Option<&CollectorBase> {
        None
    }

    /// Late collectors run after all others, to catch what those add while collecting.
    fn collects_late(&self) -> bool {
        false
    }
}

#[derive(Clone, Default)]
struct BaseState {
    formatter: DataFormatter,
    links: EditorLinks,
    masked: MaskedKeys,
    time: Option<Arc<TimeDataCollector>>,
}

/// Settings shared by most collectors: the data formatter, editor links,
/// masked keys and an optional link to the timeline.
#[derive(Default)]
pub struct CollectorBase {
    state: RwLock<BaseState>,
}

impl CollectorBase {
    pub fn new() -> Self {
        Self::default()
    }

    fn read(&self) -> BaseState {
        self.state.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn write<R>(&self, f: impl FnOnce(&mut BaseState) -> R) -> R {
        f(&mut self.state.write().unwrap_or_else(|e| e.into_inner()))
    }

    pub fn formatter(&self) -> DataFormatter {
        self.read().formatter
    }

    pub fn set_formatter(&self, formatter: DataFormatter) {
        self.write(|s| s.formatter = formatter);
    }

    pub fn editor_links(&self) -> EditorLinks {
        self.read().links
    }

    /// Changes how links to source files are built.
    pub fn configure_editor_links(&self, f: impl FnOnce(&mut EditorLinks)) {
        self.write(|s| f(&mut s.links));
    }

    pub fn masked_keys(&self) -> MaskedKeys {
        self.read().masked
    }

    /// Adds keys whose values are hidden. Case-insensitive, glob wildcards allowed.
    pub fn add_masked_keys<I, S>(&self, keys: I)
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        self.write(|s| s.masked.add(keys));
    }

    /// Links a timeline so the collector's events show up as measures.
    pub fn set_time_collector(&self, time: Option<Arc<TimeDataCollector>>) {
        self.write(|s| s.time = time);
    }

    pub fn time_collector(&self) -> Option<Arc<TimeDataCollector>> {
        self.read().time
    }

    /// Adds a measure to the linked timeline, if any.
    pub(crate) fn add_time_measure(
        &self,
        collector: &str,
        label: &str,
        start: Option<f64>,
        end: Option<f64>,
        group: Option<&str>,
    ) {
        if let Some(time) = self.time_collector() {
            let default_group = ucfirst(collector);
            time.add_measure(
                label,
                start,
                end,
                Map::new(),
                Some(collector),
                Some(group.unwrap_or(&default_group)),
            );
        }
    }
}

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

pub(crate) fn ucfirst(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// Picks the widget that renders a list of variables for the given formatter.
pub(crate) fn variable_list_widget(formatter: &DataFormatter) -> &'static str {
    if formatter.is_json() {
        "PhpDebugBar.Widgets.JsonVariableListWidget"
    } else {
        "PhpDebugBar.Widgets.VariableListWidget"
    }
}
