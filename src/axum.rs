//! Middleware for [axum](https://docs.rs/axum).
//!
//! ```no_run
//! use axum::{routing::get, Router};
//! use debugbar::axum::{middleware, AxumDebugBar, Debugbar};
//!
//! async fn index(debugbar: Debugbar) -> axum::response::Html<&'static str> {
//!     debugbar.messages().unwrap().info("hello from the handler");
//!     axum::response::Html("<html><body><h1>Hi</h1></body></html>")
//! }
//!
//! # async fn run() {
//! let debugbar = AxumDebugBar::new().enabled(cfg!(debug_assertions));
//! let app: Router = Router::new()
//!     .route("/", get(index))
//!     .layer(axum::middleware::from_fn_with_state(debugbar, middleware));
//! # }
//! ```
//!
//! The middleware creates a [`DebugBar`] per request, injects the bar into HTML
//! documents, sends the request id in the headers of other responses, keeps
//! data across redirects and serves the assets and stored datasets under
//! `/_debugbar`.

use crate::collectors::{MemoryCollector, RequestDataCollector, TimeDataCollector};
use crate::http_driver::{HttpDriver, MemoryHttpDriver};
use crate::storage::{MemoryStorage, Storage};
use crate::util::{parse_query, raw_url_encode, url_decode};
use crate::{AssetHandler, DebugBar, HandlerResponse, JavascriptRenderer, OpenHandler};
use axum::body::Body;
use axum::extract::{ConnectInfo, FromRequestParts, Request, State};
use axum::http::header::{self, HeaderName, HeaderValue};
use axum::http::request::Parts;
use axum::http::{HeaderMap, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use serde_json::{Map, Value};
use std::convert::Infallible;
use std::net::SocketAddr;
use std::ops::Deref;
use std::sync::Arc;

const STACK_COOKIE: &str = "debugbar_stack";

type Factory = Arc<dyn Fn() -> DebugBar + Send + Sync>;

/// Settings of the debug bar middleware. Cheap to clone.
#[derive(Clone)]
pub struct AxumDebugBar {
    enabled: bool,
    prefix: String,
    renderer: Arc<JavascriptRenderer>,
    storage: Option<Arc<dyn Storage>>,
    factory: Factory,
}

impl Default for AxumDebugBar {
    fn default() -> Self {
        Self::new()
    }
}

impl AxumDebugBar {
    /// A standard debug bar, keeping the last 100 requests in memory and
    /// serving its routes under `/_debugbar`.
    pub fn new() -> Self {
        let mut config = Self {
            enabled: true,
            prefix: String::new(),
            renderer: Arc::new(JavascriptRenderer::new()),
            storage: Some(Arc::new(MemoryStorage::default())),
            factory: Arc::new(DebugBar::standard),
        };
        config.set_prefix("/_debugbar");
        config
    }

    fn set_prefix(&mut self, prefix: &str) {
        self.prefix = format!("/{}", prefix.trim_matches('/'));
        let has_storage = self.storage.is_some();
        let (open, assets) = (
            format!("{}/open", self.prefix),
            format!("{}/assets", self.prefix),
        );
        let renderer = Arc::make_mut(&mut self.renderer);
        renderer.set_asset_handler_url(Some(assets));
        renderer.set_open_handler_url(has_storage.then_some(open));
    }

    /// Turns the debug bar on or off. When off, the middleware does nothing.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Path prefix of the debug bar's own routes.
    pub fn prefix(mut self, prefix: &str) -> Self {
        self.set_prefix(prefix);
        self
    }

    /// Sets where collected data is stored. Without a storage, data is sent in
    /// the response headers and previous requests cannot be opened.
    pub fn storage(mut self, storage: Option<Arc<dyn Storage>>) -> Self {
        self.storage = storage;
        let prefix = self.prefix.clone();
        self.set_prefix(&prefix);
        self
    }

    /// Sets the function that creates the debug bar for each request. Use it to
    /// add your own collectors.
    pub fn factory(mut self, factory: impl Fn() -> DebugBar + Send + Sync + 'static) -> Self {
        self.factory = Arc::new(factory);
        self
    }

    /// Changes the renderer settings, such as the theme.
    pub fn configure_renderer(mut self, f: impl FnOnce(&mut JavascriptRenderer)) -> Self {
        f(Arc::make_mut(&mut self.renderer));
        self
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    pub fn renderer(&self) -> &JavascriptRenderer {
        &self.renderer
    }

    fn new_debugbar(&self) -> DebugBar {
        let debugbar = (self.factory)();
        debugbar.set_storage(self.storage.clone());
        debugbar
    }
}

/// Extractor giving handlers access to the debug bar of the current request.
///
/// When the middleware is disabled or missing this is a detached debug bar, so
/// handlers work the same in production; what they record is simply dropped.
#[derive(Clone)]
pub struct Debugbar(pub Arc<DebugBar>);

impl Deref for Debugbar {
    type Target = DebugBar;

    fn deref(&self) -> &DebugBar {
        &self.0
    }
}

impl<S: Send + Sync> FromRequestParts<S> for Debugbar {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        Ok(parts
            .extensions
            .get::<Debugbar>()
            .cloned()
            .unwrap_or_else(|| Debugbar(Arc::new(DebugBar::standard()))))
    }
}

fn handler_response(result: crate::Result<HandlerResponse>) -> Response {
    match result {
        Ok(response) => {
            let mut out = Response::new(Body::from(response.body));
            out.headers_mut().insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static(response.content_type),
            );
            set_headers(out.headers_mut(), response.headers);
            out
        }
        Err(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    }
}

fn set_headers(target: &mut HeaderMap, headers: Vec<(String, String)>) {
    for (name, value) in headers {
        if let (Ok(name), Ok(value)) = (HeaderName::try_from(name), HeaderValue::try_from(value)) {
            target.insert(name, value);
        }
    }
}

fn header_str<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name).and_then(|v| v.to_str().ok())
}

fn cookies(headers: &HeaderMap) -> Vec<(String, String)> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .map(|(k, v)| (k.to_owned(), url_decode(v)))
        .collect()
}

fn to_object(pairs: impl IntoIterator<Item = (String, String)>) -> Value {
    let mut map = Map::new();
    for (key, value) in pairs {
        map.insert(key, Value::String(value));
    }
    Value::Object(map)
}

fn stack_cookie(value: &str, max_age: u32) -> Option<HeaderValue> {
    HeaderValue::try_from(format!(
        "{STACK_COOKIE}={value}; Path=/; Max-Age={max_age}; HttpOnly; SameSite=Lax"
    ))
    .ok()
}

/// The middleware function; attach it with
/// [`axum::middleware::from_fn_with_state`].
pub async fn middleware(
    State(config): State<AxumDebugBar>,
    mut request: Request,
    next: Next,
) -> Response {
    if !config.enabled {
        return next.run(request).await;
    }

    let path = request.uri().path().to_owned();
    let query = request.uri().query().unwrap_or("").to_owned();

    // The debug bar's own routes
    if let Some(route) = path.strip_prefix(&config.prefix) {
        let params = parse_query(&query);
        match route {
            "/open" => {
                let result = config
                    .storage
                    .clone()
                    .ok_or_else(|| {
                        crate::DebugBarError::new(
                            "DebugBar must have a storage backend to use OpenHandler",
                        )
                    })
                    .and_then(|storage| OpenHandler::with_storage(storage).handle(&params));
                return handler_response(result);
            }
            "/assets" => {
                let debugbar = config.new_debugbar();
                return handler_response(
                    AssetHandler::new(&config.renderer, &debugbar).handle(&params),
                );
            }
            _ => {}
        }
    }

    let debugbar = Arc::new(config.new_debugbar());
    let headers = request.headers();
    let uri = if query.is_empty() {
        path.clone()
    } else {
        format!("{path}?{query}")
    };
    let ip = header_str(headers, "x-forwarded-for")
        .and_then(|v| v.split(',').next())
        .map(|v| v.trim().to_owned())
        .or_else(|| {
            request
                .extensions()
                .get::<ConnectInfo<SocketAddr>>()
                .map(|c| c.0.ip().to_string())
        });
    debugbar.set_request(request.method().as_str(), &uri, ip.as_deref());
    if let Some(rid) = header_str(headers, "phpdebugbar-request-id") {
        debugbar.set_correlation_id(rid);
    }
    let is_ajax = header_str(headers, "x-requested-with")
        .is_some_and(|v| v.eq_ignore_ascii_case("XMLHttpRequest"))
        || header_str(headers, "phpdebugbar-request-id").is_some();

    // Data stacked by previous redirects travels in a cookie holding the request ids
    let request_cookies = cookies(headers);
    let stacked: Map<String, Value> = request_cookies
        .iter()
        .filter(|(name, _)| name == STACK_COOKIE)
        .flat_map(|(_, value)| value.split(','))
        .filter(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric()))
        .take(10)
        .map(|id| (id.to_owned(), Value::Null))
        .collect();
    let had_stack = !stacked.is_empty();
    let namespace = debugbar.stack_data_session_namespace();
    let driver = Arc::new(MemoryHttpDriver::with_session(
        had_stack.then(|| (namespace.clone(), Value::Object(stacked))),
    ));
    debugbar.set_http_driver(driver.clone());

    if let Some(collector) = debugbar.first::<RequestDataCollector>() {
        collector.set("uri", uri.clone());
        collector.set("method", request.method().as_str());
        collector.set("query", to_object(parse_query(&query)));
        collector.set(
            "headers",
            to_object(headers.iter().map(|(k, v)| {
                (
                    k.as_str().to_owned(),
                    String::from_utf8_lossy(v.as_bytes()).into_owned(),
                )
            })),
        );
        collector.set(
            "cookies",
            to_object(
                request_cookies
                    .into_iter()
                    .filter(|(name, _)| name != STACK_COOKIE),
            ),
        );
    }
    if let Some(time) = debugbar.first::<TimeDataCollector>() {
        time.set_request_start_time(None);
    }
    if let Some(memory) = debugbar.first::<MemoryCollector>() {
        memory.reset_memory_baseline();
    }

    request.extensions_mut().insert(Debugbar(debugbar.clone()));
    let response = next.run(request).await;
    let (mut parts, body) = response.into_parts();

    let content_type = header_str(&parts.headers, "content-type")
        .unwrap_or("")
        .to_ascii_lowercase();
    let is_redirect = parts.status.is_redirection() && parts.headers.contains_key(header::LOCATION);

    if is_redirect && config.storage.is_some() {
        // Keep the data for the page the browser is redirected to
        if debugbar.stack_data().is_ok() {
            let ids = debugbar.stacked_ids(false).join(",");
            if let Some(cookie) = stack_cookie(&raw_url_encode(&ids), 60) {
                parts.headers.append(header::SET_COOKIE, cookie);
            }
        }
        return Response::from_parts(parts, body);
    }

    if content_type.starts_with("text/html") && !is_ajax {
        let Ok(bytes) = axum::body::to_bytes(body, usize::MAX).await else {
            return Response::from_parts(parts, Body::empty());
        };
        let html = String::from_utf8_lossy(&bytes);
        // Only full documents get the bar; fragments are reported through headers
        if html.to_ascii_lowercase().contains("</body>") {
            let injected = config
                .renderer
                .inject_in_html_response(&debugbar, &html, true);
            parts.headers.remove(header::CONTENT_LENGTH);
            if had_stack && !driver.has_session_value(&namespace) {
                if let Some(cookie) = stack_cookie("", 0) {
                    parts.headers.append(header::SET_COOKIE, cookie);
                }
            }
            return Response::from_parts(parts, Body::from(injected));
        }
        set_headers(
            &mut parts.headers,
            debugbar.headers(Some(true), "phpdebugbar", 4096),
        );
        return Response::from_parts(parts, Body::from(bytes));
    }

    let data_headers = debugbar.headers(Some(true), "phpdebugbar", 4096);
    if had_stack && !driver.has_session_value(&namespace) {
        if let Some(cookie) = stack_cookie("", 0) {
            parts.headers.append(header::SET_COOKIE, cookie);
        }
    }
    set_headers(&mut parts.headers, data_headers);
    Response::from_parts(parts, body)
}
