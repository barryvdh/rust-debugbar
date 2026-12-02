//! Demo application: `cargo run --example demo --features axum,sqlite`
//! and open <http://localhost:8000>.

use axum::extract::Query;
use axum::http::{header, StatusCode};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::get;
use axum::Router;
use debugbar::alloc::TrackingAllocator;
use debugbar::axum::{middleware, AxumDebugBar, Debugbar};
use debugbar::collectors::{
    HttpCollector, ObjectCountCollector, QueryCollector, TemplateCollector, TracedStatement,
};
use debugbar::storage::FileStorage;
use debugbar::DebugBar;
use rusqlite::Connection;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

#[global_allocator]
static GLOBAL: TrackingAllocator = TrackingAllocator::system();

fn object(value: Value) -> Map<String, Value> {
    value.as_object().cloned().unwrap_or_default()
}

/// Builds the debug bar for a request: the standard collectors plus a few more.
fn create_debugbar() -> DebugBar {
    let debugbar = DebugBar::standard();
    debugbar
        .add_collector(QueryCollector::default())
        .expect("unique name");
    debugbar
        .add_collector(TemplateCollector::default())
        .expect("unique name");
    debugbar
        .add_collector(HttpCollector::default())
        .expect("unique name");
    let counter = debugbar
        .add_collector(ObjectCountCollector::default())
        .expect("unique name");
    counter.collect_count_summary(true);
    counter.set_key_map(json!(["Retrieved", "Saved", "Deleted"]));

    debugbar.set_editor("vscode");
    debugbar.link_time_collector();
    if let Some(messages) = debugbar.messages() {
        messages.collect_file_trace(true);
    }
    if let Some(time) = debugbar.time() {
        time.show_memory_usage();
    }
    debugbar
}

fn run_queries(debugbar: &DebugBar) -> rusqlite::Result<()> {
    let Some(queries) = debugbar.get::<QueryCollector>("queries") else {
        return Ok(());
    };
    queries.set_slow_threshold(5.0);
    let conn = Connection::open_in_memory()?;

    queries.trace(
        "create table users (id integer primary key, name varchar, email varchar)",
        vec![],
        || {
            conn.execute(
                "create table users (id integer primary key, name varchar, email varchar)",
                [],
            )
        },
        |rows| *rows as u64,
    )?;
    for (name, email) in [("foo", "foo@example.com"), ("bar", "bar@example.com")] {
        queries.trace(
            "insert into users (name, email) values (?, ?)",
            vec![json!(name), json!(email)],
            || {
                conn.execute(
                    "insert into users (name, email) values (?, ?)",
                    [name, email],
                )
            },
            |rows| *rows as u64,
        )?;
    }
    let names: Vec<String> = queries.trace(
        "select name from users where name like ?",
        vec![json!("%o%")],
        || {
            let mut stmt = conn.prepare("select name from users where name like ?")?;
            let rows = stmt.query_map(["%o%"], |row| row.get(0))?;
            rows.collect()
        },
        |rows: &Vec<String>| rows.len() as u64,
    )?;
    if let Some(counter) = debugbar.get::<ObjectCountCollector>("counter") {
        counter.count_class("User", names.len() as i64, "Retrieved");
        counter.count_class("User", 2, "Saved");
        counter.count_class("Session", 1, "Deleted");
    }

    // A failing statement, reported with a named binding
    let sql = "select * from missing_table where id = :id";
    let statement = TracedStatement::new(sql).with_named_params(vec![(":id", json!(1))]);
    queries.add_statement(match conn.prepare(sql) {
        Ok(_) => statement.end(0),
        Err(e) => statement.fail(1, e),
    });
    Ok(())
}

fn layout(content: &str) -> String {
    format!(
        r#"<!DOCTYPE html>
<html>
<head>
    <meta charset="utf-8">
    <title>Rust DebugBar Demo</title>
    <style>body {{ font-family: sans-serif; margin: 2rem; }}</style>
</head>
<body>
    <h1>Rust DebugBar Demo</h1>
    {content}
    <script>
        document.querySelectorAll('.ajax').forEach(el => el.addEventListener('click', event => {{
            event.preventDefault();
            fetch(el.href).then(r => r.text()).then(text => {{
                document.getElementById('ajax-result').textContent = text;
            }});
        }}));
    </script>
</body>
</html>"#
    )
}

async fn index(debugbar: Debugbar, Query(query): Query<HashMap<String, String>>) -> Html<String> {
    let messages = debugbar.messages().expect("standard collector");
    let time = debugbar.time().expect("standard collector");

    messages.log(
        "info",
        "Hello {name}!",
        object(json!({"name": "World", "location": "Earth"})),
    );
    messages.add_link(
        "Checkout the documentation on phpdebugbar.com",
        "https://phpdebugbar.com",
        "info",
    );

    time.start_measure("op1", Some("sleep 3ms"));
    tokio::time::sleep(Duration::from_millis(3)).await;
    time.start_measure("op2", Some("sleep 4ms"));
    tokio::time::sleep(Duration::from_millis(2)).await;
    let _ = time.stop_measure_with("op1", object(json!({"foo": "bar"})));
    tokio::time::sleep(Duration::from_millis(2)).await;
    let _ = time.stop_measure("op2");

    messages.warning("This is a demo");
    messages.add_message_with_context(
        json!({"toto": ["titi"]}),
        "debug",
        object(json!({"foo": "bar"})),
    );
    messages.add_message(json!({"query": query, "nested": {"list": [1, 2.5, true, null], "password": "not masked in messages"}}), "debug");
    messages.add_message("welcome!", "success");
    messages.critical("panic!");
    messages.info("<!--<script>");
    messages.add_message_with_context(
        "Context with HTML",
        "info",
        object(json!({"html": "<img class=\"xss-probe\" src=\"x\">"})),
    );

    if let Err(e) = run_queries(&debugbar) {
        debugbar
            .exceptions()
            .expect("standard collector")
            .add_error(&e);
    }

    if let Some(templates) = debugbar.get::<TemplateCollector>("templates") {
        let data = object(json!({"foo": "bar", "items": {"a": 1, "b": 2}}));
        templates.add_template("index.html", &data, Some("html"), Some(file!()));
        templates.add_template(
            "partials/link.html",
            &object(json!({"demo": true})),
            Some("html"),
            Some(file!()),
        );
        templates.add_template(
            "partials/link.html",
            &object(json!({"demo": true})),
            Some("html"),
            Some(file!()),
        );
    }

    if let Some(http) = debugbar.get::<HttpCollector>("http") {
        http.add_request(
            "GET",
            "https://crates.io/api/v1/crates/debugbar",
            Some(200),
            Some(0.00684),
            object(json!({
                "response": {"crate": {"name": "debugbar", "downloads": 42}},
                "headers": {"Content-Type": "application/json", "Authorization": "Bearer secret-token-value"},
            })),
        );
    }

    let content = time.measure("render", || {
        layout(
            r#"<h2>AJAX</h2>
    <ul>
        <li><a href="/ajax" class="ajax">load content with fetch()</a></li>
        <li><a href="/ajax-exception" class="ajax">load ajax content with exception</a></li>
    </ul>
    <pre id="ajax-result"></pre>
    <h2>Stack</h2>
    <ul>
        <li><a href="/redirect">perform a redirect</a></li>
    </ul>"#,
        )
    });
    Html(content)
}

async fn ajax(debugbar: Debugbar) -> &'static str {
    debugbar
        .messages()
        .expect("standard collector")
        .info("hello from ajax");
    "hello from AJAX"
}

async fn ajax_exception(debugbar: Debugbar) -> Response {
    let error = std::io::Error::other("Something failed!");
    let exceptions = debugbar.exceptions().expect("standard collector");
    exceptions.capture_backtrace(true);
    exceptions.add_error(&error);
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        [(header::CONTENT_TYPE, "text/plain")],
        "error from AJAX",
    )
        .into_response()
}

async fn redirect(debugbar: Debugbar) -> Redirect {
    debugbar
        .messages()
        .expect("standard collector")
        .info("message from the page that redirected");
    Redirect::to("/")
}

#[tokio::main]
async fn main() {
    let profiles = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/profiles");
    let debugbar = AxumDebugBar::new()
        .storage(Some(Arc::new(FileStorage::new(profiles))))
        .factory(create_debugbar)
        .configure_renderer(|renderer| {
            renderer
                .set_ajax_handler_enable_tab(true)
                .set_hide_empty_tabs(Some(true));
        });

    let app = Router::new()
        .route("/", get(index))
        .route("/ajax", get(ajax))
        .route("/ajax-exception", get(ajax_exception))
        .route("/redirect", get(redirect))
        .layer(axum::middleware::from_fn_with_state(debugbar, middleware));

    let port = std::env::var("PORT").unwrap_or_else(|_| "8000".into());
    let listener = tokio::net::TcpListener::bind(format!("127.0.0.1:{port}"))
        .await
        .expect("port is free");
    println!("Demo running on http://localhost:{port}");
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .await
    .expect("server runs");
}
