use debugbar::collectors::{Assets, DataCollector, QueryCollector, Widgets};
use debugbar::renderer::RelativeTo;
use debugbar::storage::MemoryStorage;
use debugbar::{AssetHandler, DebugBar, JavascriptRenderer, MemoryHttpDriver};
use serde_json::{json, Value};
use std::sync::Arc;

struct MockCollector;

impl DataCollector for MockCollector {
    fn name(&self) -> String {
        "mock".into()
    }
    fn collect(&self) -> Value {
        json!({"foo": "</script><b>&'"})
    }
    fn widgets(&self) -> Widgets {
        vec![
            (
                "mock".into(),
                json!({"icon": "box", "widget": "MockWidget", "map": "mock", "default": "{}"}),
            ),
            (
                "mock:badge".into(),
                json!({"map": "mock.count", "default": 0}),
            ),
            (
                "mock_indicator".into(),
                json!({"icon": "flag", "tooltip": "It's mocked", "map": "mock.foo", "default": "''", "position": "left"}),
            ),
        ]
    }
    fn assets(&self) -> Option<Assets> {
        Some(Assets {
            css: vec!["mock.css".into()],
            js: vec!["mock.js".into()],
            base_path: Some("/mock/path".into()),
            base_url: Some("/mock/url".into()),
            inline_css: vec![".mock{}".into()],
            inline_js: vec!["var mock;".into()],
            inline_head: vec!["<script>head()</script>".into()],
        })
    }
}

fn debugbar() -> DebugBar {
    let debugbar = DebugBar::new();
    debugbar.add_collector(MockCollector).unwrap();
    debugbar
}

#[test]
fn dist_assets_by_default() {
    let renderer = JavascriptRenderer::new();
    let assets = renderer.assets(&DebugBar::new(), RelativeTo::Path);
    assert_eq!(assets.css, ["dist/debugbar.min.css"]);
    assert_eq!(assets.js, ["dist/debugbar.min.js"]);
}

#[test]
fn source_assets_and_vendors() {
    let mut renderer = JavascriptRenderer::new();
    renderer
        .set_use_dist_files(false)
        .set_base_url(Some("/assets/".into()));
    let bar = DebugBar::new();
    bar.add_collector(QueryCollector::default()).unwrap();

    let assets = renderer.assets(&bar, RelativeTo::Url);
    assert_eq!(
        assets.css,
        [
            "/assets/debugbar.css",
            "/assets/icons.css",
            "/assets/widgets.css",
            "/assets/openhandler.css",
            "/assets/highlight.css",
            "/assets/widgets/sqlqueries/widget.css",
            "/assets/vardumper.css",
        ]
    );
    assert_eq!(assets.js[0], "/assets/vendor/highlightjs/highlight.pack.js");
    assert!(assets
        .js
        .contains(&"/assets/widgets/sqlqueries/widget.js".to_owned()));

    renderer.disable_vendor("highlightjs");
    assert_eq!(
        renderer.assets(&bar, RelativeTo::Url).js[0],
        "/assets/vendor/sql-formatter/sql-formatter.min.js"
    );
    renderer.set_include_vendors(true, false);
    assert_eq!(
        renderer.assets(&bar, RelativeTo::Url).js[0],
        "/assets/debugbar.js"
    );

    // Bundled files can be dumped without touching the disk
    let css = renderer.dump_css_assets(&bar).unwrap();
    assert!(css.contains("phpdebugbar"));
}

#[test]
fn collector_assets() {
    let mut renderer = JavascriptRenderer::new();
    let bar = debugbar();
    let paths = renderer.assets(&bar, RelativeTo::Path);
    assert_eq!(paths.css, ["dist/debugbar.min.css", "/mock/path/mock.css"]);
    assert_eq!(paths.js, ["dist/debugbar.min.js", "/mock/path/mock.js"]);
    assert_eq!(paths.inline_css, [".mock{}"]);

    renderer.set_base_url(Some("/base".into()));
    let urls = renderer.assets(&bar, RelativeTo::Url);
    assert_eq!(
        urls.css,
        ["/base/dist/debugbar.min.css", "/mock/url/mock.css"]
    );

    renderer.ignore_collector("mock");
    assert_eq!(
        renderer.assets(&bar, RelativeTo::Path).js,
        ["dist/debugbar.min.js"]
    );
    assert!(!renderer.render(&bar, true, true).contains("MockWidget"));
}

#[test]
fn render_head_modes() {
    let bar = DebugBar::new();
    let mut renderer = JavascriptRenderer::new();

    // Inlined when no URL is configured
    let head = renderer.render_head(&bar);
    assert!(head.starts_with("<style>"));
    assert!(head.contains("<script type=\"text/javascript\">"));
    assert!(!head.contains("<link"));
    assert_eq!(head.matches("</script>").count(), 1);

    renderer
        .set_base_url(Some("/static/debugbar".into()))
        .set_csp_nonce(Some("abc".into()));
    assert_eq!(
        renderer.render_head(&bar),
        "<link rel=\"stylesheet\" type=\"text/css\" nonce=\"abc\" href=\"/static/debugbar/dist/debugbar.min.css\">\n\
         <script type=\"text/javascript\" nonce=\"abc\" src=\"/static/debugbar/dist/debugbar.min.js\"></script>\n"
    );

    renderer.set_asset_handler_url(Some("/assets?x=1".into()));
    let head = renderer.render_head(&debugbar());
    assert!(head.contains("href=\"/assets?x=1&type=css&v="));
    assert!(head.contains("<style nonce=\"abc\">.mock{}</style>"));
    assert!(head.contains("<script type=\"text/javascript\" nonce=\"abc\">var mock;</script>"));
    assert!(head.contains("<script nonce=\"abc\">head()</script>"));
}

#[test]
fn render_full_initialization() {
    let bar = debugbar();
    let mut renderer = JavascriptRenderer::new();
    renderer
        .set_theme(Some("dark".into()))
        .set_hide_empty_tabs(Some(true))
        .set_open_handler_url(Some("/open".into()))
        .set_ajax_handler_enable_tab(true)
        .set_ajax_handler_capture_streamed(true)
        .set_ajax_handler_streamed_content_types(Some(vec!["text/event-stream".into()]));
    renderer
        .add_control(
            "custom",
            json!({"icon": "star", "tooltip": "Custom", "order": -1}),
        )
        .unwrap();
    assert!(renderer
        .add_control("invalid", json!({"tooltip": "x"}))
        .is_err());

    let html = renderer.render(&bar, true, true);
    let id = bar.current_request_id();
    for expected in [
        "const phpdebugbar = new PhpDebugBar.DebugBar({\"theme\":\"dark\",\"hideEmptyTabs\":true,\"spaNavigationEvents\":[\"livewire:navigated\",\"turbo:load\",\"htmx:afterSettle\"]});\n",
        "phpdebugbar.addIndicator(\"custom\", new PhpDebugBar.DebugBar.Indicator({\"icon\":\"star\",\"tooltip\":\"Custom\",\"order\":-1}), \"right\");\n\
         phpdebugbar.addTab(\"mock\", new PhpDebugBar.DebugBar.Tab({\"icon\":\"box\",\"title\":\"Mock\", \"widget\": new MockWidget()}));\n\
         phpdebugbar.addIndicator(\"mock_indicator\", new PhpDebugBar.DebugBar.Indicator({\"icon\":\"flag\",\"tooltip\":\"It\\u0027s mocked\"}), \"left\");\n",
        "phpdebugbar.setDataMap({\n\"mock\": [\"mock\", {}],\n\"mock:badge\": [\"mock.count\", 0],\n\"mock_indicator\": [\"mock.foo\", '']\n});\n",
        "phpdebugbar.restoreState();\nphpdebugbar.enableAjaxHandlerTab();\n",
        "phpdebugbar.ajaxHandler = new PhpDebugBar.AjaxHandler(phpdebugbar, undefined, true);\n\
         phpdebugbar.ajaxHandler.captureStreamed = true;\n\
         phpdebugbar.ajaxHandler.streamedContentTypes = [\"text/event-stream\"];\n\
         phpdebugbar.ajaxHandler.bindToFetch();\nphpdebugbar.ajaxHandler.bindToXHR();\n",
        "phpdebugbar.setOpenHandler(new PhpDebugBar.OpenHandler({\"url\":\"/open\"}));\n",
        "window.PhpDebugBar.instance = phpdebugbar;\nwindow.phpdebugbar = phpdebugbar;\n",
        &format!(", \"{id}\", \"\", true);\n"),
        "\"mock\":{\"foo\":\"\\u003C/script\\u003E\\u003Cb\\u003E\\u0026\\u0027\"}",
    ] {
        assert!(html.contains(expected), "missing:\n{expected}\nin:\n{html}");
    }
    assert!(html.starts_with("<script type=\"text/javascript\">\n(function () {"));
    assert!(html.ends_with("})();\n</script>"));
    assert_eq!(html.matches("</script>").count(), 1);
}

#[test]
fn render_options() {
    let bar = debugbar();
    let mut renderer = JavascriptRenderer::new();
    renderer
        .set_variable_name("foovar")
        .set_javascript_class("Foobar")
        .set_ajax_handler_class(None)
        .set_csp_nonce(Some("n".into()))
        .set_initialization(true, false);
    renderer.disable_control("mock");

    let html = renderer.render(&bar, true, true);
    assert!(html.starts_with("<script type=\"text/javascript\" nonce=\"n\">"));
    assert!(html.contains("const foovar = new Foobar("));
    assert!(html.contains("window.foovar.addDataSet("));
    assert!(!html.contains("addTab"));
    assert!(!html.contains("ajaxHandler"));

    renderer.set_initialization(true, true);
    let html = renderer.render(&bar, true, true);
    assert!(!html.contains("addTab(\"mock\""));
    assert!(html.contains("addIndicator(\"mock_indicator\""));

    // AJAX rendering only adds the dataset
    let html = renderer.render(&bar, false, true);
    assert!(!html.contains("new Foobar"));
    assert!(html.contains("\"(ajax)\", true);"));
}

#[test]
fn deferred_and_stacked_datasets() {
    let first = debugbar();
    let storage = Arc::new(MemoryStorage::default());
    let driver = Arc::new(MemoryHttpDriver::with_session([]));
    first.set_storage(Some(storage.clone()));
    first.set_http_driver(driver.clone());
    first.stack_data().unwrap();

    let second = debugbar();
    second.set_storage(Some(storage));
    second.set_http_driver(driver);

    let mut renderer = JavascriptRenderer::new();
    renderer.set_defer_datasets(true);
    let html = renderer.render(&second, true, true);
    assert!(html.contains(&format!(
        "window.phpdebugbar.loadDataSet(\"{}\", \"(stacked)\", null, false);",
        first.current_request_id()
    )));
    assert!(html.contains(&format!(
        "window.phpdebugbar.loadDataSet(\"{}\", \"\", null, true);",
        second.current_request_id()
    )));
    // Rendering consumed the stack
    assert!(!second.has_stacked_data());

    first.stack_data().unwrap();
    renderer.set_defer_datasets(false);
    let html = renderer.render(&second, true, true);
    assert!(html.contains(&format!(
        "\"{}\", \"(stacked)\", false);",
        first.current_request_id()
    )));
}

#[test]
fn inject_in_html_response() {
    let bar = debugbar();
    let renderer = JavascriptRenderer::new();
    let html = renderer.inject_in_html_response(&bar, "<html><body><p>Hi</p></BODY></html>", false);
    assert!(html.starts_with("<html><body><p>Hi</p><!-- Debugbar Widget -->\n<script"));
    assert!(html.ends_with("</script></BODY></html>"));

    let html = renderer.inject_in_html_response(&bar, "<p>fragment</p>", false);
    assert!(html.starts_with("<p>fragment</p><!-- Debugbar Widget -->"));
}

#[test]
fn asset_handler() {
    let bar = debugbar();
    let mut renderer = JavascriptRenderer::new();
    renderer.ignore_collector("mock");
    let handler = AssetHandler::new(&renderer, &bar);

    let css = handler.handle(&[("type", "css")]).unwrap();
    assert_eq!(css.content_type, "text/css");
    assert!(css.body.len() > 10_000);
    assert_eq!(
        css.headers[0],
        (
            "Cache-Control".to_owned(),
            "public,max-age=86400".to_owned()
        )
    );
    assert_eq!(css.headers[1].0, "ETag");

    let js = handler.handle(&[("type", "js")]).unwrap();
    assert_eq!(js.content_type, "text/javascript");
    assert!(js.body.contains("PhpDebugBar"));

    assert_eq!(
        handler.handle(&[("type", "png")]).unwrap_err().to_string(),
        "Invalid type 'png'"
    );
    assert_eq!(
        handler.handle::<&str, &str>(&[]).unwrap_err().to_string(),
        "Missing type parameter in request"
    );
}
