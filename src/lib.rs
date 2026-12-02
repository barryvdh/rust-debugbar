//! Debug bar in the browser for Rust web applications.
//!
//! A port of [php-debugbar](https://github.com/php-debugbar/php-debugbar): data
//! collectors gather information during a request, and the JavaScript frontend
//! shows it in a bar at the bottom of the page.
//!
//! ```
//! use debugbar::{DebugBar, JavascriptRenderer};
//!
//! let debugbar = DebugBar::standard();
//! debugbar.messages().unwrap().info("hello world!");
//!
//! let renderer = JavascriptRenderer::new();
//! let html = format!(
//!     "<html><head>{}</head><body>{}</body></html>",
//!     renderer.render_head(&debugbar),
//!     renderer.render(&debugbar, true, true),
//! );
//! assert!(html.contains("hello world!"));
//! ```
//!
//! The debug bar exposes application internals. Only enable it in development.

pub mod alloc;
mod asset_handler;
pub mod collectors;
mod debugbar;
mod error;
pub mod formatter;
mod http_driver;
mod open_handler;
pub mod renderer;
mod request_id;
pub mod storage;
pub mod util;

#[cfg(feature = "axum")]
pub mod axum;

pub use asset_handler::AssetHandler;
pub use debugbar::DebugBar;
pub use error::{DebugBarError, Result};
pub use http_driver::{HttpDriver, MemoryHttpDriver};
pub use open_handler::{HandlerResponse, OpenHandler};
pub use renderer::JavascriptRenderer;
pub use request_id::{DefaultRequestIdGenerator, RequestIdGenerator};
