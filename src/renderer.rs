//! Renders the debug bar into HTML.

use crate::collectors::{ucfirst, Assets};
use crate::debugbar::DebugBar;
use crate::error::{DebugBarError, Result};
use crate::util::hash_hex;
use serde_json::{json, Map, Value};

macro_rules! bundled {
    ($($path:literal),* $(,)?) => {
        &[$(($path, include_str!(concat!("../resources/", $path)))),*]
    };
}

/// The frontend files shipped inside the crate.
static BUNDLED: &[(&str, &str)] = bundled![
    "debugbar.css",
    "debugbar.js",
    "dist/debugbar.min.css",
    "dist/debugbar.min.js",
    "highlight.css",
    "icons.css",
    "openhandler.css",
    "openhandler.js",
    "vardumper.css",
    "vardumper.js",
    "vendor/highlightjs/highlight.pack.js",
    "vendor/sql-formatter/sql-formatter.min.js",
    "widgets.css",
    "widgets.js",
    "widgets/http/widget.js",
    "widgets/mails/widget.css",
    "widgets/mails/widget.js",
    "widgets/sqlqueries/widget.css",
    "widgets/sqlqueries/widget.js",
    "widgets/templates/widget.css",
    "widgets/templates/widget.js",
];

/// Files that are part of the minified dist bundle.
const DIST_INCLUDED: &[&str] = &[
    "vendor/highlightjs/highlight.pack.js",
    "vendor/sql-formatter/sql-formatter.min.js",
    "debugbar.js",
    "icons.css",
    "debugbar.css",
    "widgets.js",
    "widgets.css",
    "openhandler.js",
    "openhandler.css",
    "widgets/mails/widget.css",
    "widgets/mails/widget.js",
    "widgets/sqlqueries/widget.css",
    "widgets/sqlqueries/widget.js",
    "widgets/templates/widget.css",
    "widgets/templates/widget.js",
    "widgets/http/widget.js",
    "highlight.css",
    "vardumper.js",
    "vardumper.css",
];

const CSS_FILES: &[&str] = &[
    "debugbar.css",
    "icons.css",
    "widgets.css",
    "openhandler.css",
    "highlight.css",
];
const JS_FILES: &[&str] = &["debugbar.js", "widgets.js", "openhandler.js"];
const JS_VENDORS: &[(&str, &str)] = &[
    ("highlightjs", "vendor/highlightjs/highlight.pack.js"),
    ("sql-formatter", "vendor/sql-formatter/sql-formatter.min.js"),
];

/// Returns the content of a file shipped inside the crate.
pub fn bundled_asset(path: &str) -> Option<&'static str> {
    BUNDLED
        .iter()
        .find(|(name, _)| *name == path)
        .map(|(_, content)| *content)
}

/// What asset paths are made relative to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelativeTo {
    /// The base path: results can be read with [`JavascriptRenderer::dump_assets`].
    Path,
    /// The base URL: results can be used in HTML.
    Url,
}

/// The assets needed to show the debug bar.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AssetList {
    pub css: Vec<String>,
    pub js: Vec<String>,
    pub inline_css: Vec<String>,
    pub inline_js: Vec<String>,
    pub inline_head: Vec<String>,
}

/// Renders the debug bar using the client side JavaScript implementation.
///
/// Generates all the needed initialization code of controls. The renderer only
/// holds settings, so one instance can be shared by all requests.
#[derive(Clone, Debug)]
pub struct JavascriptRenderer {
    base_url: Option<String>,
    base_path: Option<String>,
    include_css_vendors: bool,
    include_js_vendors: bool,
    disabled_vendors: Vec<String>,
    use_dist_files: bool,
    additional_assets: Vec<Assets>,
    javascript_class: String,
    variable_name: String,
    theme: Option<String>,
    hide_empty_tabs: Option<bool>,
    spa_navigation_events: Vec<String>,
    initialize_constructor: bool,
    initialize_controls: bool,
    controls: Vec<(String, Option<Value>)>,
    ignored_collectors: Vec<String>,
    ajax_handler_class: Option<String>,
    ajax_handler_bind_to_fetch: bool,
    ajax_handler_bind_to_xhr: bool,
    ajax_handler_auto_show: bool,
    ajax_handler_enable_tab: bool,
    ajax_handler_capture_streamed: bool,
    ajax_handler_streamed_content_types: Option<Vec<String>>,
    defer_datasets: bool,
    open_handler_class: String,
    open_handler_url: Option<String>,
    asset_handler_url: Option<String>,
    csp_nonce: Option<String>,
}

impl Default for JavascriptRenderer {
    fn default() -> Self {
        Self::new()
    }
}

macro_rules! setters {
    ($($(#[$doc:meta])* $name:ident: $ty:ty => $field:ident),* $(,)?) => {
        $(
            $(#[$doc])*
            pub fn $name(&mut self, value: $ty) -> &mut Self {
                self.$field = value;
                self
            }
        )*
    };
}

impl JavascriptRenderer {
    pub fn new() -> Self {
        Self {
            base_url: None,
            base_path: None,
            include_css_vendors: true,
            include_js_vendors: true,
            disabled_vendors: Vec::new(),
            use_dist_files: true,
            additional_assets: Vec::new(),
            javascript_class: "PhpDebugBar.DebugBar".into(),
            variable_name: "phpdebugbar".into(),
            theme: None,
            hide_empty_tabs: None,
            spa_navigation_events: vec![
                "livewire:navigated".into(),
                "turbo:load".into(),
                "htmx:afterSettle".into(),
            ],
            initialize_constructor: true,
            initialize_controls: true,
            controls: Vec::new(),
            ignored_collectors: Vec::new(),
            ajax_handler_class: Some("PhpDebugBar.AjaxHandler".into()),
            ajax_handler_bind_to_fetch: true,
            ajax_handler_bind_to_xhr: true,
            ajax_handler_auto_show: true,
            ajax_handler_enable_tab: false,
            ajax_handler_capture_streamed: false,
            ajax_handler_streamed_content_types: None,
            defer_datasets: false,
            open_handler_class: "PhpDebugBar.OpenHandler".into(),
            open_handler_url: None,
            asset_handler_url: None,
            csp_nonce: None,
        }
    }

    setters! {
        /// Whether to use the minified bundle instead of the individual files.
        set_use_dist_files: bool => use_dist_files,
        /// Theme of the bar: `auto`, `light` or `dark`.
        set_theme: Option<String> => theme,
        /// Hides tabs without data.
        set_hide_empty_tabs: Option<bool> => hide_empty_tabs,
        /// Browser events after which the bar re-attaches itself (for SPA-like navigation).
        set_spa_navigation_events: Vec<String> => spa_navigation_events,
        /// Class name of the ajax handler; `None` disables it.
        set_ajax_handler_class: Option<String> => ajax_handler_class,
        /// Whether `fetch()` requests are picked up.
        set_bind_ajax_handler_to_fetch: bool => ajax_handler_bind_to_fetch,
        /// Whether `XMLHttpRequest` requests are picked up.
        set_bind_ajax_handler_to_xhr: bool => ajax_handler_bind_to_xhr,
        /// Whether the bar switches to the dataset of a new ajax request.
        set_ajax_handler_auto_show: bool => ajax_handler_auto_show,
        /// Adds a tab listing the ajax requests.
        set_ajax_handler_enable_tab: bool => ajax_handler_enable_tab,
        /// Loads data for streamed responses (which cannot carry headers) by correlation id.
        set_ajax_handler_capture_streamed: bool => ajax_handler_capture_streamed,
        /// Content types that are treated as streamed responses.
        set_ajax_handler_streamed_content_types: Option<Vec<String>> => ajax_handler_streamed_content_types,
        /// Loads datasets through the open handler instead of embedding them in the page.
        set_defer_datasets: bool => defer_datasets,
        /// URL of the open handler; `None` disables it.
        set_open_handler_url: Option<String> => open_handler_url,
        /// URL of the asset handler. When set, assets are loaded from it.
        set_asset_handler_url: Option<String> => asset_handler_url,
        /// Nonce added to the generated script and style tags.
        set_csp_nonce: Option<String> => csp_nonce,
        /// URL the asset files are served from by your own web server.
        set_base_url: Option<String> => base_url,
        /// Directory to read the asset files from instead of the bundled copies.
        set_base_path: Option<String> => base_path,
    }

    /// Whether the constructor and the controls are part of the initialization code.
    pub fn set_initialization(&mut self, constructor: bool, controls: bool) -> &mut Self {
        self.initialize_constructor = constructor;
        self.initialize_controls = controls;
        self
    }

    /// Whether vendor CSS and JavaScript are included.
    pub fn set_include_vendors(&mut self, css: bool, js: bool) -> &mut Self {
        self.include_css_vendors = css;
        self.include_js_vendors = js;
        self
    }

    /// Excludes a single vendor (`highlightjs` or `sql-formatter`).
    pub fn disable_vendor(&mut self, name: &str) -> &mut Self {
        self.disabled_vendors.push(name.to_owned());
        self
    }

    /// Sets the JavaScript class name of the debug bar.
    pub fn set_javascript_class(&mut self, class_name: &str) -> &mut Self {
        self.javascript_class = class_name.to_owned();
        self
    }

    /// Sets the name of the JavaScript variable holding the debug bar.
    pub fn set_variable_name(&mut self, name: &str) -> &mut Self {
        self.variable_name = name.to_owned();
        self
    }

    pub fn set_open_handler_class(&mut self, class_name: &str) -> &mut Self {
        self.open_handler_class = class_name.to_owned();
        self
    }

    pub fn variable_name(&self) -> &str {
        &self.variable_name
    }

    pub fn open_handler_url(&self) -> Option<&str> {
        self.open_handler_url.as_deref()
    }

    pub fn asset_handler_url(&self) -> Option<&str> {
        self.asset_handler_url.as_deref()
    }

    /// Adds a control (tab or indicator) to the bar.
    ///
    /// Options: `icon`, `tooltip`, `widget`, `tab`, `indicator`, `map`,
    /// `default`, `position`, `order`. At least one of `icon`, `widget`, `tab`
    /// or `indicator` is needed.
    pub fn add_control(&mut self, name: &str, options: Value) -> Result<&mut Self> {
        let valid = options.as_object().is_some_and(|o| {
            ["icon", "widget", "tab", "indicator"]
                .iter()
                .any(|k| o.contains_key(*k))
        });
        if !valid {
            return Err(DebugBarError::new(format!(
                "Not enough options for control '{name}'"
            )));
        }
        self.set_control(name, Some(options));
        Ok(self)
    }

    /// Disables a control, including one provided by a collector.
    pub fn disable_control(&mut self, name: &str) -> &mut Self {
        self.set_control(name, None);
        self
    }

    fn set_control(&mut self, name: &str, options: Option<Value>) {
        match self.controls.iter_mut().find(|(n, _)| n == name) {
            Some(entry) => entry.1 = options,
            None => self.controls.push((name.to_owned(), options)),
        }
    }

    /// Ignores a collector: its controls and assets are left out.
    pub fn ignore_collector(&mut self, name: &str) -> &mut Self {
        self.ignored_collectors.push(name.to_owned());
        self
    }

    /// Adds extra assets to load with the debug bar.
    pub fn add_assets(&mut self, assets: Assets) -> &mut Self {
        self.additional_assets.push(assets);
        self
    }

    // ------------------------------------------------------------------
    // Assets

    fn relative_root(
        relative_to: RelativeTo,
        base_path: Option<&str>,
        base_url: Option<&str>,
    ) -> Option<String> {
        match relative_to {
            RelativeTo::Path => base_path.map(str::to_owned),
            RelativeTo::Url => base_url.filter(|u| !u.is_empty()).map(str::to_owned),
        }
    }

    fn is_absolute(uri: &str) -> bool {
        if uri.starts_with('/') {
            return true;
        }
        let scheme_len = uri.chars().take_while(char::is_ascii_alphabetic).count();
        let rest = &uri[scheme_len..];
        (scheme_len > 0 && rest.starts_with("://"))
            || (scheme_len == 1 && (rest.starts_with(":/") || rest.starts_with(":\\")))
    }

    fn relative(uri: &str, root: Option<&str>) -> String {
        match root {
            Some(root) if !Self::is_absolute(uri) => {
                format!("{}/{uri}", root.trim_end_matches('/'))
            }
            _ => uri.to_owned(),
        }
    }

    /// Returns the list of asset files and inline assets.
    pub fn assets(&self, debugbar: &DebugBar, relative_to: RelativeTo) -> AssetList {
        let mut css: Vec<String> = CSS_FILES.iter().map(|s| (*s).to_owned()).collect();
        let mut js: Vec<String> = Vec::new();
        if self.include_js_vendors {
            js.extend(
                JS_VENDORS
                    .iter()
                    .filter(|(name, _)| !self.disabled_vendors.iter().any(|d| d == name))
                    .map(|(_, f)| (*f).to_owned()),
            );
        }
        js.extend(JS_FILES.iter().map(|s| (*s).to_owned()));

        if self.use_dist_files {
            css.retain(|f| !DIST_INCLUDED.contains(&f.as_str()));
            js.retain(|f| !DIST_INCLUDED.contains(&f.as_str()));
            css.insert(0, "dist/debugbar.min.css".into());
            js.insert(0, "dist/debugbar.min.js".into());
        }

        let root = Self::relative_root(
            relative_to,
            self.base_path.as_deref(),
            self.base_url.as_deref(),
        );
        let mut list = AssetList {
            css: css
                .iter()
                .map(|f| Self::relative(f, root.as_deref()))
                .collect(),
            js: js
                .iter()
                .map(|f| Self::relative(f, root.as_deref()))
                .collect(),
            ..AssetList::default()
        };

        let mut additional = self.additional_assets.clone();
        let mut needs_vardumper = false;
        for collector in debugbar.collectors() {
            if self.ignored_collectors.contains(&collector.name()) {
                continue;
            }
            additional.extend(collector.assets());
            needs_vardumper |= collector.base().is_some_and(|b| b.formatter().is_json());
        }
        if needs_vardumper {
            additional.push(Assets::bundled(&["vardumper.css"], &["vardumper.js"]));
        }

        for assets in additional {
            let own_path = assets.base_path.as_deref().unwrap_or("");
            let base_path = match (own_path, self.base_path.as_deref()) {
                ("", base) => base.map(str::to_owned),
                (own, base) => Some(Self::relative(own, base)),
            };
            let base_url = Self::relative(
                assets.base_url.as_deref().unwrap_or(""),
                self.base_url.as_deref(),
            );
            let root = Self::relative_root(relative_to, base_path.as_deref(), Some(&base_url));
            let in_dist = |asset: &str| {
                self.use_dist_files && own_path.is_empty() && DIST_INCLUDED.contains(&asset)
            };
            for asset in assets.css.iter().filter(|a| !in_dist(a)) {
                list.css.push(Self::relative(asset, root.as_deref()));
            }
            for asset in assets.js.iter().filter(|a| !in_dist(a)) {
                list.js.push(Self::relative(asset, root.as_deref()));
            }
            list.inline_css.extend(assets.inline_css);
            list.inline_js.extend(assets.inline_js);
            list.inline_head.extend(assets.inline_head);
        }

        dedupe(&mut list.css);
        dedupe(&mut list.js);
        list
    }

    fn read_asset(&self, file: &str) -> Result<String> {
        if self.base_path.is_none() {
            if let Some(content) = bundled_asset(file) {
                return Ok(content.to_owned());
            }
        }
        std::fs::read_to_string(file)
            .map_err(|e| DebugBarError::new(format!("Unable to read asset '{file}': {e}")))
    }

    /// Concatenates asset files (as returned for [`RelativeTo::Path`]) and inline content.
    pub fn dump_assets(&self, files: &[String], content: &[String]) -> Result<String> {
        let mut dumped = String::new();
        for file in files {
            dumped.push_str(&self.read_asset(file)?);
            dumped.push('\n');
        }
        for item in content {
            dumped.push_str(item);
            dumped.push('\n');
        }
        Ok(dumped)
    }

    /// Returns all CSS needed by the debug bar.
    pub fn dump_css_assets(&self, debugbar: &DebugBar) -> Result<String> {
        let assets = self.assets(debugbar, RelativeTo::Path);
        self.dump_assets(&assets.css, &assets.inline_css)
    }

    /// Returns all JavaScript needed by the debug bar.
    pub fn dump_js_assets(&self, debugbar: &DebugBar) -> Result<String> {
        let assets = self.assets(debugbar, RelativeTo::Path);
        self.dump_assets(&assets.js, &assets.inline_js)
    }

    /// Returns the inline HTML that belongs in the head.
    pub fn dump_head_assets(&self, debugbar: &DebugBar) -> Result<String> {
        self.dump_assets(&[], &self.assets(debugbar, RelativeTo::Path).inline_head)
    }

    fn nonce_attribute(&self) -> String {
        match self.csp_nonce.as_deref().filter(|n| !n.is_empty()) {
            Some(nonce) => format!(" nonce=\"{}\"", crate::util::html_escape(nonce)),
            None => String::new(),
        }
    }

    /// Renders the HTML to include in the head: stylesheets and scripts.
    ///
    /// Assets are loaded from the asset handler URL when set, otherwise from the
    /// base URL when set. With neither, they are inlined into the page so the
    /// debug bar works without any routes.
    pub fn render_head(&self, debugbar: &DebugBar) -> String {
        let nonce = self.nonce_attribute();
        let paths = self.assets(debugbar, RelativeTo::Path);
        let mut html = String::new();
        let (mut css_files, mut js_files) = (Vec::new(), Vec::new());
        let (mut inline_css, mut inline_js) = (Vec::new(), Vec::new());

        if let Some(url) = &self.asset_handler_url {
            let separator = if url.contains('?') { '&' } else { '?' };
            let version = |files: &[String]| {
                hash_hex(self.dump_assets(files, &[]).unwrap_or_default().as_bytes())
            };
            css_files.push(format!(
                "{url}{separator}type=css&v={}",
                version(&paths.css)
            ));
            js_files.push(format!("{url}{separator}type=js&v={}", version(&paths.js)));
        } else if self.base_url.is_some() {
            let urls = self.assets(debugbar, RelativeTo::Url);
            css_files = urls.css;
            js_files = urls.js;
        } else {
            inline_css.push(
                self.dump_assets(&paths.css, &[])
                    .unwrap_or_default()
                    .replace("</style", "<\\/style"),
            );
            inline_js.push(
                self.dump_assets(&paths.js, &[])
                    .unwrap_or_default()
                    .replace("</script", "<\\/script"),
            );
        }
        inline_css.extend(paths.inline_css);
        inline_js.extend(paths.inline_js);

        for file in css_files {
            html.push_str(&format!(
                "<link rel=\"stylesheet\" type=\"text/css\"{nonce} href=\"{file}\">\n"
            ));
        }
        for content in inline_css {
            html.push_str(&format!("<style{nonce}>{content}</style>\n"));
        }
        for file in js_files {
            html.push_str(&format!(
                "<script type=\"text/javascript\"{nonce} src=\"{file}\"></script>\n"
            ));
        }
        for content in inline_js {
            html.push_str(&format!(
                "<script type=\"text/javascript\"{nonce}>{content}</script>\n"
            ));
        }
        for content in paths.inline_head {
            html.push_str(&if nonce.is_empty() {
                content
            } else {
                add_nonce(&content, &nonce)
            });
            html.push('\n');
        }
        html
    }

    /// Injects the debug bar before the closing body tag of an HTML document.
    pub fn inject_in_html_response(
        &self,
        debugbar: &DebugBar,
        content: &str,
        with_head: bool,
    ) -> String {
        let mut widget = String::from("<!-- Debugbar Widget -->\n");
        if with_head {
            widget.push_str(&self.render_head(debugbar));
        }
        widget.push_str(&self.render(debugbar, true, true));
        match content.to_ascii_lowercase().rfind("</body>") {
            Some(pos) => format!("{}{widget}{}", &content[..pos], &content[pos..]),
            None => format!("{content}{widget}"),
        }
    }

    /// Returns the code needed to display the debug bar.
    ///
    /// AJAX requests should not initialize the bar again; pass `false` for
    /// `initialize` to only add their dataset.
    pub fn render(
        &self,
        debugbar: &DebugBar,
        initialize: bool,
        render_stacked_data: bool,
    ) -> String {
        let js = if initialize {
            self.js_initialization_code(debugbar)
        } else {
            String::new()
        };

        let mut load_js = String::new();
        if render_stacked_data && debugbar.has_stacked_data() {
            for (id, data) in debugbar.stacked_data(true) {
                if self.defer_datasets {
                    load_js.push_str(&self.load_dataset_code(&id, "(stacked)", false));
                } else {
                    load_js.push_str(&self.add_dataset_code(&id, &data, "(stacked)", false));
                }
            }
        }

        let suffix = if initialize { "" } else { "(ajax)" };
        let data = debugbar.data();
        let id = debugbar.current_request_id();
        if self.defer_datasets {
            load_js.push_str(&self.load_dataset_code(&id, suffix, true));
        } else {
            load_js.push_str(&self.add_dataset_code(&id, &data, suffix, true));
        }

        let nonce = self.nonce_attribute();
        format!(
            "<script type=\"text/javascript\"{nonce}>
(function () {{
    function renderDebugbar() {{\n{js}loadDebugbarData();\n    }};
    function loadDebugbarData() {{\n{load_js}    }};
    if (window.PhpDebugBar?.instance) {{
        window.PhpDebugBar.instance.appendTo(document.body);
        loadDebugbarData();
    }} else if (document.readyState === 'loading') {{
        document.addEventListener('DOMContentLoaded', renderDebugbar, {{ once: true }});
    }} else {{
        renderDebugbar();
    }}
}})();
</script>"
        )
    }

    fn js_initialization_code(&self, debugbar: &DebugBar) -> String {
        let var = &self.variable_name;
        let mut js = String::new();
        if self.initialize_constructor {
            let mut options = Map::new();
            if let Some(theme) = &self.theme {
                options.insert("theme".into(), json!(theme));
            }
            if let Some(hide) = self.hide_empty_tabs {
                options.insert("hideEmptyTabs".into(), json!(hide));
            }
            options.insert(
                "spaNavigationEvents".into(),
                json!(self.spa_navigation_events),
            );
            js.push_str(&format!(
                "const {var} = new {}({});\n",
                self.javascript_class,
                js_json(&Value::Object(options))
            ));
        }
        if self.initialize_controls {
            js.push_str(&self.js_controls_definition_code(debugbar));
        }
        if let Some(class) = self.ajax_handler_class.as_deref().filter(|c| !c.is_empty()) {
            js.push_str(&format!(
                "{var}.ajaxHandler = new {class}({var}, undefined, {});\n",
                self.ajax_handler_auto_show
            ));
            if self.ajax_handler_capture_streamed {
                js.push_str(&format!("{var}.ajaxHandler.captureStreamed = true;\n"));
                if let Some(types) = &self.ajax_handler_streamed_content_types {
                    js.push_str(&format!(
                        "{var}.ajaxHandler.streamedContentTypes = {};\n",
                        js_json(&json!(types))
                    ));
                }
            }
            if self.ajax_handler_bind_to_fetch {
                js.push_str(&format!("{var}.ajaxHandler.bindToFetch();\n"));
            }
            if self.ajax_handler_bind_to_xhr {
                js.push_str(&format!("{var}.ajaxHandler.bindToXHR();\n"));
            }
        }
        if let Some(url) = &self.open_handler_url {
            js.push_str(&format!(
                "{var}.setOpenHandler(new {}({}));\n",
                self.open_handler_class,
                js_json(&json!({ "url": url }))
            ));
        }
        js.push_str(&format!("window.PhpDebugBar.instance = {var};\n"));
        js.push_str(&format!("window.{var} = {var};\n"));
        js
    }

    /// Returns the JavaScript that registers all controls.
    fn js_controls_definition_code(&self, debugbar: &DebugBar) -> String {
        const EXCLUDED: [&str; 6] = ["indicator", "tab", "map", "default", "widget", "position"];
        let var = &self.variable_name;

        // Collector widgets first; controls set on the renderer override them in place
        let mut controls: Vec<(String, Option<Value>)> = Vec::new();
        let mut put = |name: String, options: Option<Value>| match controls
            .iter_mut()
            .find(|(n, _)| *n == name)
        {
            Some(entry) => entry.1 = options,
            None => controls.push((name, options)),
        };
        for collector in debugbar.collectors() {
            if !self.ignored_collectors.contains(&collector.name()) {
                for (name, options) in collector.widgets() {
                    put(name, Some(options));
                }
            }
        }
        for (name, options) in &self.controls {
            put(name.clone(), options.clone());
        }
        let order = |options: &Option<Value>| {
            options
                .as_ref()
                .and_then(|o| o.get("order"))
                .and_then(Value::as_f64)
                .unwrap_or(0.0)
        };
        controls.sort_by(|a, b| order(&a.1).total_cmp(&order(&b.1)));

        let mut js = String::new();
        let mut data_map = Vec::new();
        for (name, options) in &controls {
            let Some(Value::Object(options)) = options else {
                continue;
            };
            let class = |key: &str| options.get(key).and_then(Value::as_str);
            let mut opts: Map<String, Value> = options
                .iter()
                .filter(|(k, _)| !EXCLUDED.contains(&k.as_str()))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            let name_json = js_json(&json!(name));
            if class("tab").is_some() || class("widget").is_some() {
                if !opts.contains_key("title") {
                    opts.insert("title".into(), json!(ucfirst(&name.replace('_', " "))));
                }
                let json = js_json(&Value::Object(opts));
                let widget = class("widget")
                    .map(|w| format!(", \"widget\": new {w}()"))
                    .unwrap_or_default();
                js.push_str(&format!(
                    "{var}.addTab({name_json}, new {}({{{}{widget}}}));\n",
                    class("tab").unwrap_or("PhpDebugBar.DebugBar.Tab"),
                    &json[1..json.len() - 1],
                ));
            } else if class("indicator").is_some() || options.contains_key("icon") {
                js.push_str(&format!(
                    "{var}.addIndicator({name_json}, new {}({}), {});\n",
                    class("indicator").unwrap_or("PhpDebugBar.DebugBar.Indicator"),
                    js_json(&Value::Object(opts)),
                    js_json(&json!(class("position").unwrap_or("right"))),
                ));
            }
            if let (Some(map), Some(default)) = (
                class("map"),
                options.get("default").filter(|d| !d.is_null()),
            ) {
                // The default is a JavaScript expression
                let default = match default {
                    Value::String(expr) => expr.clone(),
                    other => other.to_string(),
                };
                data_map.push(format!(
                    "{name_json}: [{}, {default}]",
                    js_json(&json!(map))
                ));
            }
        }
        js.push_str(&format!(
            "{var}.setDataMap({{\n{}\n}});\n",
            data_map.join(",\n")
        ));
        js.push_str(&format!("{var}.restoreState();\n"));
        if self.ajax_handler_enable_tab {
            js.push_str(&format!("{var}.enableAjaxHandlerTab();\n"));
        }
        js
    }

    fn add_dataset_code(&self, request_id: &str, data: &Value, suffix: &str, show: bool) -> String {
        format!(
            "window.{}.addDataSet({}, {}, {}, {show});\n",
            self.variable_name,
            js_json(data),
            js_json(&json!(request_id)),
            js_json(&json!(suffix)),
        )
    }

    fn load_dataset_code(&self, request_id: &str, suffix: &str, show: bool) -> String {
        format!(
            "window.{}.loadDataSet({}, {}, null, {show});\n",
            self.variable_name,
            js_json(&json!(request_id)),
            js_json(&json!(suffix)),
        )
    }
}

fn dedupe(items: &mut Vec<String>) {
    let mut seen = std::collections::HashSet::new();
    items.retain(|item| seen.insert(item.clone()));
}

/// Encodes JSON so it is safe to embed inside a script tag.
fn js_json(value: &Value) -> String {
    let json = value.to_string();
    let mut out = String::with_capacity(json.len());
    for c in json.chars() {
        match c {
            '<' => out.push_str("\\u003C"),
            '>' => out.push_str("\\u003E"),
            '&' => out.push_str("\\u0026"),
            '\'' => out.push_str("\\u0027"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            c => out.push(c),
        }
    }
    out
}

/// Adds a nonce attribute to script and style tags that have none.
fn add_nonce(content: &str, nonce: &str) -> String {
    let lower = content.to_ascii_lowercase();
    let mut out = String::with_capacity(content.len() + nonce.len());
    let mut pos = 0;
    while let Some(found) = lower[pos..].find('<') {
        let start = pos + found;
        let tag = ["<script", "<style"]
            .into_iter()
            .find(|t| lower[start..].starts_with(t));
        let Some(tag) = tag else {
            out.push_str(&content[pos..=start]);
            pos = start + 1;
            continue;
        };
        let tag_end = start + tag.len();
        let close = lower[tag_end..]
            .find('>')
            .map_or(lower.len(), |i| tag_end + i);
        out.push_str(&content[pos..tag_end]);
        if !lower[tag_end..close].contains("nonce=") {
            out.push_str(nonce);
        }
        pos = tag_end;
    }
    out.push_str(&content[pos..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_is_safe_for_script_tags() {
        assert_eq!(
            js_json(&json!("</script><!--&'")),
            "\"\\u003C/script\\u003E\\u003C!--\\u0026\\u0027\""
        );
    }

    #[test]
    fn nonce_is_added_to_tags_without_one() {
        let html = "<script>a</script><STYLE media=x>b</style><script nonce=\"z\">c</script><p>";
        assert_eq!(
            add_nonce(html, " nonce=\"n\""),
            "<script nonce=\"n\">a</script><STYLE nonce=\"n\" media=x>b</style><script nonce=\"z\">c</script><p>"
        );
    }

    #[test]
    fn absolute_uris() {
        assert!(JavascriptRenderer::is_absolute("/foo"));
        assert!(JavascriptRenderer::is_absolute("https://x/y.js"));
        assert!(JavascriptRenderer::is_absolute("C:\\x\\y.js"));
        assert!(JavascriptRenderer::is_absolute("C:/x/y.js"));
        assert!(!JavascriptRenderer::is_absolute("foo/bar.js"));
        assert_eq!(
            JavascriptRenderer::relative("a.js", Some("/base/")),
            "/base/a.js"
        );
        assert_eq!(
            JavascriptRenderer::relative("/a.js", Some("/base/")),
            "/a.js"
        );
    }

    #[test]
    fn all_dist_included_files_are_bundled() {
        for file in DIST_INCLUDED.iter().chain(CSS_FILES).chain(JS_FILES) {
            assert!(bundled_asset(file).is_some(), "{file} is not bundled");
        }
    }
}
