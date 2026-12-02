#![cfg(feature = "axum")]

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use axum::response::{Html, Redirect};
use axum::routing::get;
use axum::Router;
use debugbar::axum::{middleware, AxumDebugBar, Debugbar};
use debugbar::storage::{MemoryStorage, Storage};
use serde_json::Value;
use std::sync::Arc;
use tower::ServiceExt;

async fn page(debugbar: Debugbar) -> Html<&'static str> {
    debugbar.messages().unwrap().info("from the page");
    Html("<html><body><h1>Hi</h1></body></html>")
}

async fn fragment(debugbar: Debugbar) -> Html<&'static str> {
    debugbar.messages().unwrap().info("from the fragment");
    Html("<p>fragment</p>")
}

async fn api(debugbar: Debugbar) -> &'static str {
    debugbar.messages().unwrap().info("from the api");
    "ok"
}

async fn redirect(debugbar: Debugbar) -> Redirect {
    debugbar.messages().unwrap().info("before the redirect");
    Redirect::to("/")
}

fn app(config: AxumDebugBar) -> Router {
    Router::new()
        .route("/", get(page))
        .route("/fragment", get(fragment))
        .route("/api", get(api))
        .route("/redirect", get(redirect))
        .layer(axum::middleware::from_fn_with_state(config, middleware))
}

fn setup() -> (Router, Arc<MemoryStorage>) {
    let storage = Arc::new(MemoryStorage::default());
    (
        app(AxumDebugBar::new().storage(Some(storage.clone()))),
        storage,
    )
}

async fn send(app: &Router, request: Request<Body>) -> (StatusCode, axum::http::HeaderMap, String) {
    let response = app.clone().oneshot(request).await.unwrap();
    let (parts, body) = response.into_parts();
    let bytes = axum::body::to_bytes(body, usize::MAX).await.unwrap();
    (
        parts.status,
        parts.headers,
        String::from_utf8_lossy(&bytes).into_owned(),
    )
}

fn get_request(uri: &str) -> Request<Body> {
    Request::get(uri).body(Body::empty()).unwrap()
}

#[tokio::test]
async fn injects_into_html_documents() {
    let (app, storage) = setup();
    let request = Request::get("/?a=1&token=secretsecret")
        .header("cookie", "session=abcdefghijkl")
        .body(Body::empty())
        .unwrap();
    let (status, headers, body) = send(&app, request).await;
    assert_eq!(status, StatusCode::OK);
    assert!(headers.get("phpdebugbar-id").is_none());
    assert!(body.contains("<h1>Hi</h1><!-- Debugbar Widget -->"));
    assert!(body.contains("href=\"/_debugbar/assets?type=css&v="));
    assert!(
        body.contains("setOpenHandler(new PhpDebugBar.OpenHandler({\"url\":\"/_debugbar/open\"}))")
    );
    assert!(body.contains("from the page"));
    assert!(body.ends_with("</script></body></html>"));

    let meta = &storage.find(&vec![], 1, 0).unwrap()[0];
    assert_eq!(meta["uri"], "/?a=1&token=secretsecret");
    assert_eq!(meta["method"], "GET");
    let data = storage.get(meta["id"].as_str().unwrap()).unwrap();
    let request_data = &data["request"]["data"];
    assert_eq!(request_data["query"]["a"], "1");
    assert_eq!(request_data["query"]["token"], "se***et");
    assert_eq!(request_data["cookies"]["session"], "abcdefghijkl");
    assert_eq!(request_data["headers"]["cookie"], "se***kl");
}

#[tokio::test]
async fn other_responses_get_the_request_id_header() {
    let (app, storage) = setup();
    for uri in ["/api", "/fragment"] {
        let (_, headers, body) = send(&app, get_request(uri)).await;
        let id = headers.get("phpdebugbar-id").unwrap().to_str().unwrap();
        assert!(!body.contains("Debugbar Widget"));
        assert_eq!(storage.get(id).unwrap()["__meta"]["uri"], uri);
    }

    // An AJAX request for a full document is not injected either
    let request = Request::get("/")
        .header("x-requested-with", "XMLHttpRequest")
        .body(Body::empty())
        .unwrap();
    let (_, headers, body) = send(&app, request).await;
    assert!(headers.contains_key("phpdebugbar-id"));
    assert!(!body.contains("Debugbar Widget"));

    // The correlation id of the frontend is stored for streamed responses
    let request = Request::get("/api")
        .header("phpdebugbar-request-id", "rid-1")
        .body(Body::empty())
        .unwrap();
    send(&app, request).await;
    assert_eq!(
        storage
            .find(&vec![("rid".into(), "rid-1".into())], 5, 0)
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn data_survives_redirects() {
    let (app, _storage) = setup();
    let (status, headers, _) = send(&app, get_request("/redirect")).await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    let cookie = headers
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    assert!(cookie.starts_with("debugbar_stack="));
    let cookie_pair = cookie.split(';').next().unwrap().to_owned();
    let stacked_id = cookie_pair.split('=').nth(1).unwrap().to_owned();

    let request = Request::get("/")
        .header("cookie", &cookie_pair)
        .body(Body::empty())
        .unwrap();
    let (_, headers, body) = send(&app, request).await;
    assert!(body.contains("before the redirect"));
    assert!(body.contains(&format!("\"{stacked_id}\", \"(stacked)\", false);")));
    // The cookie is cleared once the stacked data is shown
    assert!(headers
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .starts_with("debugbar_stack=; Path=/; Max-Age=0"));
}

#[tokio::test]
async fn serves_assets_and_stored_data() {
    let (app, _storage) = setup();
    let (status, headers, body) = send(&app, get_request("/_debugbar/assets?type=js")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        headers.get(header::CONTENT_TYPE).unwrap(),
        "text/javascript"
    );
    assert!(headers.contains_key(header::ETAG));
    assert!(body.contains("PhpDebugBar"));

    let (status, _, _) = send(&app, get_request("/_debugbar/assets?type=nope")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    send(&app, get_request("/api")).await;
    let (_, headers, body) = send(&app, get_request("/_debugbar/open?op=find&uri=%2Fapi")).await;
    assert_eq!(
        headers.get(header::CONTENT_TYPE).unwrap(),
        "application/json"
    );
    let found: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(found.as_array().unwrap().len(), 1);

    let id = found[0]["id"].as_str().unwrap();
    let (_, _, body) = send(
        &app,
        get_request(&format!("/_debugbar/open?op=get&id={id}")),
    )
    .await;
    let data: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(data["messages"]["messages"][0]["message"], "from the api");
}

#[tokio::test]
async fn disabled_middleware_does_nothing() {
    let app = app(AxumDebugBar::new().enabled(false));
    let (_, headers, body) = send(&app, get_request("/")).await;
    assert_eq!(body, "<html><body><h1>Hi</h1></body></html>");
    assert!(headers.get("phpdebugbar-id").is_none());
    let (status, _, _) = send(&app, get_request("/_debugbar/open?op=find")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn without_storage_data_travels_in_headers() {
    let app = app(AxumDebugBar::new().storage(None));
    let (_, headers, _) = send(&app, get_request("/api")).await;
    assert!(headers.contains_key("phpdebugbar"));
    let (_, _, body) = send(&app, get_request("/")).await;
    assert!(!body.contains("setOpenHandler"));
    let (status, _, _) = send(&app, get_request("/_debugbar/open?op=find")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}
