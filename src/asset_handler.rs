use crate::debugbar::DebugBar;
use crate::error::{DebugBarError, Result};
use crate::open_handler::HandlerResponse;
use crate::renderer::JavascriptRenderer;
use crate::util::hash_hex;

/// Handler to serve the CSS and JavaScript of the debug bar.
pub struct AssetHandler<'a> {
    renderer: &'a JavascriptRenderer,
    debugbar: &'a DebugBar,
}

impl<'a> AssetHandler<'a> {
    pub fn new(renderer: &'a JavascriptRenderer, debugbar: &'a DebugBar) -> Self {
        Self { renderer, debugbar }
    }

    /// Handles a request given its (decoded) parameters; `type` is `css` or `js`.
    pub fn handle<K: AsRef<str>, V: AsRef<str>>(
        &self,
        request: &[(K, V)],
    ) -> Result<HandlerResponse> {
        let asset_type = request
            .iter()
            .find(|(k, _)| k.as_ref() == "type")
            .map(|(_, v)| v.as_ref())
            .ok_or_else(|| DebugBarError::new("Missing type parameter in request"))?;
        let assets = self
            .renderer
            .assets(self.debugbar, crate::renderer::RelativeTo::Path);
        let (body, content_type) = match asset_type {
            "css" => (self.renderer.dump_assets(&assets.css, &[])?, "text/css"),
            "js" => (
                self.renderer.dump_assets(&assets.js, &[])?,
                "text/javascript",
            ),
            other => return Err(DebugBarError::new(format!("Invalid type '{other}'"))),
        };
        Ok(HandlerResponse {
            content_type,
            headers: vec![
                ("Cache-Control".into(), "public,max-age=86400".into()),
                ("ETag".into(), format!("\"{}\"", hash_hex(body.as_bytes()))),
            ],
            body,
        })
    }
}
