# Rust Debug Bar

Displays a debug bar in the browser with information from your Rust web application.
A port of [php-debugbar](https://github.com/php-debugbar/php-debugbar): the data
collectors and server side are rewritten in Rust, the JavaScript frontend is the same.

- Collectors for messages, timeline, memory, errors, database queries, templates,
  outgoing HTTP requests, request data, config and counters
- Captures AJAX requests and keeps data across redirects
- Stores previous requests (memory, files or SQLite) and lets you open them from the bar
- Framework agnostic core with almost no dependencies, plus a middleware for axum
- Easy to extend with your own collectors

> The debug bar exposes application internals. Only enable it in development.

## Installation

```toml
[dependencies]
debugbar = { version = "0.1", features = ["axum"] }
```

| Feature  | Adds                                 |
|----------|--------------------------------------|
| `axum`   | Middleware and extractor for axum 0.8 |
| `sqlite` | `SqliteStorage`                      |

## Quick start with axum

```rust
use axum::{response::Html, routing::get, Router};
use debugbar::axum::{middleware, AxumDebugBar, Debugbar};

async fn index(debugbar: Debugbar) -> Html<&'static str> {
    debugbar.messages().unwrap().info("hello world!");
    Html("<html><body><h1>Hi</h1></body></html>")
}

#[tokio::main]
async fn main() {
    let debugbar = AxumDebugBar::new().enabled(cfg!(debug_assertions));

    let app = Router::new()
        .route("/", get(index))
        .layer(axum::middleware::from_fn_with_state(debugbar, middleware));

    let listener = tokio::net::TcpListener::bind("127.0.0.1:8000").await.unwrap();
    axum::serve(listener, app).await.unwrap();
}
```

The middleware creates a `DebugBar` for every request and:

- injects the bar into HTML documents,
- adds a `phpdebugbar-id` header to other responses, which the frontend uses to load
  the data of AJAX requests,
- carries data across redirects,
- serves the assets and stored requests under `/_debugbar`.

Use `AxumDebugBar::factory` to add your own collectors, `storage` to pick a storage
backend and `configure_renderer` to change the look.

Run the demo with:

```sh
cargo run --example demo --features axum,sqlite
```

## Using it without a framework

```rust
use debugbar::{DebugBar, JavascriptRenderer};

let debugbar = DebugBar::standard();
debugbar.messages().unwrap().info("hello world!");

let renderer = JavascriptRenderer::new();
let html = format!(
    "<html><head>{}</head><body>...{}</body></html>",
    renderer.render_head(&debugbar),
    renderer.render(&debugbar, true, true),
);
```

Without further settings the CSS and JavaScript are inlined in the page. Set
`set_asset_handler_url` and serve `AssetHandler` there, or `set_base_url` when you
serve the files in `resources/` yourself.

Other integrations need three things: create a `DebugBar` per request and describe
the request with `set_request`, render or send headers when the response is ready
(`JavascriptRenderer::inject_in_html_response`, `DebugBar::headers`), and expose
`OpenHandler` and `AssetHandler`. `src/axum.rs` is a complete example in about 250 lines.

## Collectors

| Collector               | Name           | Shows                                              |
|-------------------------|----------------|----------------------------------------------------|
| `MessagesCollector`     | `messages`     | Log messages with levels and context               |
| `TimeDataCollector`     | `time`         | Request duration and a timeline of measures        |
| `MemoryCollector`       | `memory`       | Peak memory usage                                  |
| `ExceptionsCollector`   | `exceptions`   | Errors, warnings and panics                        |
| `QueryCollector`        | `queries`      | SQL statements with bindings, duration and errors  |
| `TemplateCollector`     | `templates`    | Rendered templates and their data                  |
| `HttpCollector`         | `http`         | Outgoing HTTP requests                             |
| `RequestDataCollector`  | `request`      | URI, query, headers and cookies                    |
| `ConfigCollector`       | `config`       | Any key/value data                                 |
| `ObjectCountCollector`  | `counter`      | Counts per type                                    |
| `LocalizationCollector` | `localization` | Locale and translation domain                      |
| `RustInfoCollector`     | `rust`         | Compiler version                                   |
| `AggregatedCollector`   | custom         | Merges the data of several collectors              |

```rust
use debugbar::DebugBar;
use debugbar::collectors::QueryCollector;
use serde_json::json;

let debugbar = DebugBar::standard();
let queries = debugbar.add_collector(QueryCollector::default()).unwrap();
debugbar.link_time_collector(); // show queries and messages on the timeline
debugbar.set_editor("vscode");  // links to source files

let rows: Result<Vec<&str>, std::io::Error> = queries.trace(
    "select name from users where id = ?",
    vec![json!(1)],
    || Ok(vec!["barry"]),          // run the query here
    |rows| rows.len() as u64,
);

debugbar.time().unwrap().measure("render", || { /* ... */ });
debugbar.exceptions().unwrap().add_error(&std::io::Error::other("oops"));
```

Sensitive keys (`password`, `secret`, `token`, `authorization`, cookies) are masked
in request, config and HTTP data. Add your own with `base().add_masked_keys(...)`.

Write your own collector by implementing `DataCollector`: return the data from
`collect` and describe the tab or indicator in `widgets`.

### Memory usage

Rust cannot report how much memory a program uses, so memory figures are zero unless
you install the tracking allocator:

```rust
use debugbar::alloc::TrackingAllocator;

#[global_allocator]
static GLOBAL: TrackingAllocator = TrackingAllocator::system();
```

Usage is tracked for the whole process, so with concurrent requests the figures
include what other requests allocate.

## Differences from php-debugbar

- **No global state.** PHP reads the request from superglobals and wraps PDO. Here the
  integration fills the request collector and queries are reported with
  `QueryCollector::trace` or a `TracedStatement`.
- **Values are `serde_json::Value`.** Variables are rendered by the JSON var dumper in
  the browser. Symfony's HTML dumper is not ported; a plain text mode is available
  (`VarDumper::Text`).
- **Assets are embedded** in the binary, so there is nothing to publish.
- **Storage:** memory (new), files and SQLite. The Redis, Memcached and generic PDO
  storages are not ported.
- **Datetimes are UTC.**
- Errors carry no stack trace in Rust. `ExceptionsCollector` records where
  `add_error` was called and can capture a backtrace at that point.
- The frontend still uses the `PhpDebugBar` JavaScript namespace and `phpdebugbar`
  header names, so it stays compatible with upstream assets.

## License

MIT. The frontend and the original design are from
[php-debugbar](https://github.com/php-debugbar/php-debugbar) by Maxime Bouroumeau-Fuseau
and Barry vd. Heuvel.
