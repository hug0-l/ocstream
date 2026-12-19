//! Embedded Web GUI assets for OpenCapture Stream.
//!
//! The control-room dashboard under `ui/` is handwritten HTML, CSS and JavaScript
//! compiled into the binary with `include_str!`. It makes no external network
//! requests: every asset is served by this crate's own HTTP server and every data
//! request targets the same origin's `/api/*` routes.

/// A static asset served by the HTTP server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UiAsset {
    /// Canonical request path of the asset.
    pub path: &'static str,
    /// Value for the `Content-Type` response header.
    pub content_type: &'static str,
    /// Complete response body.
    pub body: &'static str,
}

/// `GET /` — dashboard shell.
pub const INDEX_HTML: &str = include_str!("../ui/index.html");
/// `GET /ui/app.js` — dashboard behaviour (vanilla JS, same-origin `fetch`).
pub const APP_JS: &str = include_str!("../ui/app.js");
/// `GET /ui/style.css` — dashboard styling (handwritten CSS, system fonts).
pub const STYLE_CSS: &str = include_str!("../ui/style.css");

/// Embedded dashboard document.
pub const INDEX: UiAsset = UiAsset {
    path: "/",
    content_type: "text/html; charset=utf-8",
    body: INDEX_HTML,
};

/// Embedded dashboard script.
pub const APP: UiAsset = UiAsset {
    path: "/ui/app.js",
    content_type: "text/javascript; charset=utf-8",
    body: APP_JS,
};

/// Embedded dashboard stylesheet.
pub const STYLE: UiAsset = UiAsset {
    path: "/ui/style.css",
    content_type: "text/css; charset=utf-8",
    body: STYLE_CSS,
};

/// Resolve normalized, non-empty path segments to an embedded GUI asset.
///
/// `[]` (the root path `/`) and `["index.html"]` both resolve to the dashboard
/// document. Anything else must be an exact asset path.
pub fn asset_for(parts: &[&str]) -> Option<UiAsset> {
    match parts {
        [] | ["index.html"] => Some(INDEX),
        ["ui", "app.js"] => Some(APP),
        ["ui", "style.css"] => Some(STYLE),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asset_table_maps_documented_paths_only() {
        assert_eq!(asset_for(&[]), Some(INDEX));
        assert_eq!(asset_for(&["index.html"]), Some(INDEX));
        assert_eq!(asset_for(&["ui", "app.js"]), Some(APP));
        assert_eq!(asset_for(&["ui", "style.css"]), Some(STYLE));
        assert_eq!(asset_for(&["ui"]), None);
        assert_eq!(asset_for(&["ui", "missing.js"]), None);
        assert_eq!(asset_for(&["app.js"]), None);
        assert_eq!(asset_for(&["ui", "app.js", "extra"]), None);

        assert!(INDEX.content_type.starts_with("text/html"));
        assert!(APP.content_type.starts_with("text/javascript"));
        assert!(STYLE.content_type.starts_with("text/css"));
        for asset in [INDEX, APP, STYLE] {
            assert!(!asset.body.is_empty(), "{} must not be empty", asset.path);
        }
    }

    #[test]
    fn assets_are_self_contained_and_own_branded() {
        assert!(INDEX_HTML.contains("OpenCapture Stream"));
        assert!(INDEX_HTML.contains("/ui/app.js"));
        assert!(INDEX_HTML.contains("/ui/style.css"));
        assert!(INDEX_HTML.contains("<svg"));

        // No third-party assets, fonts, CDNs or absolute network references.
        // (`app.js` only mentions "http://" as literals inside the local
        // outputs-endpoint validation, never as a request target.)
        assert!(!INDEX_HTML.to_ascii_lowercase().contains("http://"));
        assert!(!INDEX_HTML.to_ascii_lowercase().contains("https://"));
        assert!(!STYLE_CSS.to_ascii_lowercase().contains("http://"));
        assert!(!STYLE_CSS.to_ascii_lowercase().contains("https://"));
        for (name, body) in [
            ("index.html", INDEX_HTML),
            ("app.js", APP_JS),
            ("style.css", STYLE_CSS),
        ] {
            let lower = body.to_ascii_lowercase();
            for needle in [
                "//cdn",
                "@import",
                "googleapis",
                "url(http",
                "src=\"http",
                "src='http",
                "href=\"http",
                "href='http",
                "fetch(\"http",
                "fetch('http",
                "fetch(`http",
                "new eventsource",
                "sendbeacon",
                "xmlhttprequest",
            ] {
                assert!(
                    !lower.contains(needle),
                    "{name} must not reference external resources ({needle})"
                );
            }
        }

        // Vanilla JS same-origin fetch only; no frameworks or WebSocket dialing.
        assert!(APP_JS.contains("fetch("));
        assert!(APP_JS.contains("1500"));
        assert!(!APP_JS.contains("new WebSocket"));
    }
}
