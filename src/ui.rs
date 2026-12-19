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
/// `GET /preview/hls.html` — standalone HLS manifest preview page.
pub const PREVIEW_HLS_HTML: &str = include_str!("../ui/preview-hls.html");
/// `GET /preview/dash.html` — standalone MPEG-DASH manifest preview page.
pub const PREVIEW_DASH_HTML: &str = include_str!("../ui/preview-dash.html");
/// `GET /ui/preview.js` — shared standalone-preview behaviour.
pub const PREVIEW_JS: &str = include_str!("../ui/preview.js");
/// `GET /ui/preview-parse.js` — shared HLS/DASH manifest parsers for previews/tests.
pub const PREVIEW_PARSE_JS: &str = include_str!("../ui/preview-parse.js");
/// `GET /ui/preview.css` — standalone-preview styling.
pub const PREVIEW_CSS: &str = include_str!("../ui/preview.css");
/// `GET /ui/vendor/hls.min.js` — locally vendored hls.js 1.7.5
/// (Apache-2.0, see `licenses/hls.js/` and `THIRD_PARTY_NOTICES.md`).
pub const VENDOR_HLS_JS: &str = include_str!("../ui/vendor/hls.min.js");
/// `GET /ui/vendor/dash.all.min.js` — locally vendored dash.js 5.3.0
/// (BSD-3-Clause, see `licenses/dash.js/` and `THIRD_PARTY_NOTICES.md`).
pub const VENDOR_DASH_JS: &str = include_str!("../ui/vendor/dash.all.min.js");

/// Embedded standalone HLS preview page.
pub const PREVIEW_HLS: UiAsset = UiAsset {
    path: "/preview/hls.html",
    content_type: "text/html; charset=utf-8",
    body: PREVIEW_HLS_HTML,
};

/// Embedded standalone MPEG-DASH preview page.
pub const PREVIEW_DASH: UiAsset = UiAsset {
    path: "/preview/dash.html",
    content_type: "text/html; charset=utf-8",
    body: PREVIEW_DASH_HTML,
};

/// Embedded standalone-preview script.
pub const PREVIEW_SCRIPT: UiAsset = UiAsset {
    path: "/ui/preview.js",
    content_type: "text/javascript; charset=utf-8",
    body: PREVIEW_JS,
};

/// Embedded shared preview manifest parser script.
pub const PREVIEW_PARSE_SCRIPT: UiAsset = UiAsset {
    path: "/ui/preview-parse.js",
    content_type: "text/javascript; charset=utf-8",
    body: PREVIEW_PARSE_JS,
};

/// Embedded standalone-preview stylesheet.
pub const PREVIEW_STYLE: UiAsset = UiAsset {
    path: "/ui/preview.css",
    content_type: "text/css; charset=utf-8",
    body: PREVIEW_CSS,
};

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

/// Embedded vendored hls.js player (optional live HLS playback fallback).
pub const VENDOR_HLS: UiAsset = UiAsset {
    path: "/ui/vendor/hls.min.js",
    content_type: "text/javascript; charset=utf-8",
    body: VENDOR_HLS_JS,
};

/// Embedded vendored dash.js player (optional MPEG-DASH playback).
pub const VENDOR_DASH: UiAsset = UiAsset {
    path: "/ui/vendor/dash.all.min.js",
    content_type: "text/javascript; charset=utf-8",
    body: VENDOR_DASH_JS,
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
        ["ui", "preview.js"] => Some(PREVIEW_SCRIPT),
        ["ui", "preview-parse.js"] => Some(PREVIEW_PARSE_SCRIPT),
        ["ui", "preview.css"] => Some(PREVIEW_STYLE),
        ["ui", "vendor", "hls.min.js"] => Some(VENDOR_HLS),
        ["ui", "vendor", "dash.all.min.js"] => Some(VENDOR_DASH),
        ["preview", "hls.html"] => Some(PREVIEW_HLS),
        ["preview", "dash.html"] => Some(PREVIEW_DASH),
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

        // Placeholder-only UI copy is gone; every screen is backed by a live API.
        for (name, body) in [("index.html", INDEX_HTML), ("app.js", APP_JS)] {
            assert!(
                !body.contains("Planned"),
                "{name} must not contain planned placeholder copy"
            );
            assert!(
                !body.contains("not available in this build"),
                "{name} must not contain not-available placeholder copy"
            );
            assert!(
                !body.contains("Save (demo)"),
                "{name} must not contain Save (demo)"
            );
        }
    }

    #[test]
    fn preview_pages_depth_dialogs_and_i18n_are_self_contained() {
        // Static preview pages + shared assets are embedded and addressable.
        assert_eq!(asset_for(&["preview", "hls.html"]), Some(PREVIEW_HLS));
        assert_eq!(asset_for(&["preview", "dash.html"]), Some(PREVIEW_DASH));
        assert_eq!(asset_for(&["ui", "preview.js"]), Some(PREVIEW_SCRIPT));
        assert_eq!(asset_for(&["ui", "preview.css"]), Some(PREVIEW_STYLE));
        assert_eq!(asset_for(&["preview", "missing.html"]), None);
        assert_eq!(asset_for(&["preview"]), None);
        assert!(PREVIEW_HLS.content_type.starts_with("text/html"));
        assert!(PREVIEW_DASH.content_type.starts_with("text/html"));
        assert!(PREVIEW_SCRIPT.content_type.starts_with("text/javascript"));
        assert!(PREVIEW_STYLE.content_type.starts_with("text/css"));
        assert_eq!(asset_for(&["ui", "vendor", "hls.min.js"]), Some(VENDOR_HLS));
        assert_eq!(asset_for(&["ui", "vendor", "dash.all.min.js"]), Some(VENDOR_DASH));
        assert_eq!(asset_for(&["ui", "vendor", "missing.js"]), None);
        assert_eq!(VENDOR_HLS.content_type, "text/javascript; charset=utf-8");
        assert_eq!(VENDOR_DASH.content_type, "text/javascript; charset=utf-8");
        assert!(VENDOR_HLS_JS.len() > 500_000, "vendored hls.js should be the full minified player");
        assert!(VENDOR_DASH_JS.len() > 700_000, "vendored dash.js should be the full minified player");
        assert!(VENDOR_HLS_JS.contains("Hls"));
        assert!(VENDOR_DASH_JS.contains("MediaPlayer"));

        // The standalone pages accept ?stream=, use their own video elements
        // and shared same-origin preview assets only.
        assert!(PREVIEW_HLS_HTML.contains("HLS Live Stream Preview"));
        assert!(PREVIEW_HLS_HTML.contains("<video id=\"hls-player\""));
        assert!(PREVIEW_HLS_HTML.contains("?stream="));
        assert!(PREVIEW_HLS_HTML.contains("/ui/preview.js"));
        assert!(PREVIEW_HLS_HTML.contains("/ui/vendor/hls.min.js"));
        assert!(PREVIEW_HLS_HTML.contains("id=\"preview-renditions\""));
        assert!(PREVIEW_DASH_HTML.contains("MPEG-DASH Live Stream Preview"));
        assert!(PREVIEW_DASH_HTML.contains("<video id=\"dash-player\""));
        assert!(PREVIEW_DASH_HTML.contains("?stream="));
        assert!(PREVIEW_DASH_HTML.contains("/ui/preview.js"));
        assert!(PREVIEW_DASH_HTML.contains("/ui/vendor/dash.all.min.js"));
        assert!(PREVIEW_DASH_HTML.contains("id=\"preview-renditions\""));
        assert!(INDEX_HTML.contains("/ui/vendor/hls.min.js"));
        assert!(PREVIEW_JS.contains("setupHlsJsMaster"));
        assert!(PREVIEW_JS.contains("setupDashJsMaster"));
        assert!(PREVIEW_JS.contains("setRepresentationForTypeById"));
        assert!(PREVIEW_JS.contains("hls.subtitleTrack"));
        assert!(PREVIEW_PARSE_JS.contains("eventStreams") && PREVIEW_PARSE_JS.contains("xlinks"));
        for (name, body) in [
            ("preview-hls.html", PREVIEW_HLS_HTML),
            ("preview-dash.html", PREVIEW_DASH_HTML),
            ("preview.js", PREVIEW_JS),
            ("preview-parse.js", PREVIEW_PARSE_JS),
            ("preview.css", PREVIEW_CSS),
        ] {
            let lower = body.to_ascii_lowercase();
            for needle in [
                "http://",
                "https://",
                "//cdn",
                "@import",
                "googleapis",
                "src=\"http",
                "href=\"http",
                "fetch(\"http",
                "new websocket",
                "xmlhttprequest",
                "sendbeacon",
            ] {
                assert!(!lower.contains(needle), "{name} must not reference external resources ({needle})");
            }
        }
        assert!(PREVIEW_JS.contains("URLSearchParams"));
        assert!(PREVIEW_JS.contains("get('stream')"));
        assert!(PREVIEW_JS.contains("same-origin"));

        // i18n selector + localStorage-backed English / zh-Hant dictionary.
        assert!(INDEX_HTML.contains("id=\"language-select\""));
        assert!(INDEX_HTML.contains("value=\"zh-Hant\""));
        assert!(INDEX_HTML.contains("繁體中文"));
        assert!(APP_JS.contains("const LANG_KEY = 'ocstream.lang'"));
        assert!(APP_JS.contains("localStorage.setItem(LANG_KEY"));
        assert!(APP_JS.contains("localStorage.getItem(LANG_KEY)"));
        assert!(APP_JS.contains("'zh-Hant'"));
        assert!(APP_JS.contains("function applyLanguage("));
        assert!(APP_JS.contains("function translateTree("));
        for translated in ["訊號來源", "節目", "編碼器", "封裝", "頻道", "觸發條件", "資源瀏覽器", "預覽封裝", "字幕預覽", "排程"] {
            assert!(APP_JS.contains(translated), "zh-Hant dictionary is missing {translated}");
        }

        // New depth dialogs / controls are present in the shell.
        for id in [
            "dialog-rendition",
            "rendition-audio-tracks",
            "rendition-audio-add",
            "dialog-segment",
            "dialog-material",
            "material-browse",
            "dialog-trigger-conditions",
            "trigger-start-type",
            "trigger-end-type",
            "trigger-save",
            "dialog-resource-browser",
            "resource-browser-list",
            "resource-browser-preview",
            "segment-preview-stage",
            "segment-preview-layers",
            "segment-conditions-button",
            "preview-guides-toggle",
            "preview-labels-toggle",
            "dialog-encoder",
            "dialog-stream",
            "stream-video-codec",
            "stream-video-profile",
            "stream-audio-codec",
            "encoder-stream-menu",
            "encoder-copy-button",
            "encoder-remove-button",
            "dialog-variant",
            "dialog-package",
            "package-config-json",
            "package-materialize-button",
            "dialog-package-preview",
            "package-preview-url",
            "package-preview-code",
            "package-preview-variant",
            "dialog-caption-preview",
            "caption-preview-url",
            "caption-preview-copy",
            "caption-preview-open",
            "screen-captions",
            "captions-start",
            "captions-mute",
            "captions-progress-bar",
            "channel-captioning-button",
            "channel-packages-list",
            "caption-file",
            "caption-format",
            "caption-text",
            "caption-save",
            "caption-clear",
            "caption-track-pill",
            "caption-preview-timeline",
            "caption-preview-video-note",
            "captions-video-note",
            "package-preview-ecc",
            "program-copy-button",
            "rendition-add-button",
            "segment-material-add",
        ] {
            assert!(INDEX_HTML.contains(&format!("id=\"{id}\"")), "index.html is missing id={id}");
        }
        // Dynamic i18n rules/helpers + toast/status localization; real QR via API.
        assert!(APP_JS.contains("const DYNAMIC_RULES = {"));
        assert!(APP_JS.contains("function translateDynamic("));
        assert!(APP_JS.contains("function setLocalizedText("));
        assert!(APP_JS.contains("function localizeElementAttrs("));
        assert!(APP_JS.contains("translateDynamic(message)"));
        assert!(APP_JS.contains("已儲存。"));
        assert!(APP_JS.contains("即時 · $1 個節目"));
        assert!(APP_JS.contains("錯誤更正"));
        assert!(APP_JS.contains("找不到頻道 $1"));
        assert!(APP_JS.contains("PERSIST_SESSION_KEY"));
        assert!(APP_JS.contains("localStorage.setItem(PERSIST_SESSION_KEY"));
        assert!(APP_JS.contains("localStorage.getItem(PERSIST_SESSION_KEY)"));
        assert!(APP_JS.contains("function applyCueOverlay("));
        assert!(APP_JS.contains("function applyCaptionVideoPreview("));
        assert!(APP_JS.contains("package-preview-ecc"));
        assert!(APP_JS.contains("tz_offset_minutes"));
        assert!(APP_JS.contains("renderPackageQr"));
        assert!(APP_JS.contains("fetchJson('/api/qr'"));
        assert!(APP_JS.contains("/captions`"));
        assert!(!APP_JS.contains("drawOfflineScanCode"));
        // Standalone preview pages parse manifests and render details/segments.
        for html in [PREVIEW_HLS_HTML, PREVIEW_DASH_HTML] {
            assert!(html.contains("id=\"preview-details\""));
            assert!(html.contains("id=\"preview-segments\""));
        }
        for needle in [
            "OCPreviewParse",
            "parseHls(",
            "parseDash(",
            "renderDetails",
            "renderSegments",
            "preview-segments",
            "ContentProtection",
            "playback is not available",
        ] {
            assert!(PREVIEW_JS.contains(needle), "preview.js is missing {needle:?}");
        }
        for needle in [
            "function parseHls(",
            "function parseDash(",
            "#EXT-X-STREAM-INF",
            "#EXT-X-MEDIA",
            "#EXT-X-ENDLIST",
            "#EXT-X-KEY",
            "SegmentTemplate",
            "SegmentTimeline",
            "SegmentList",
            "SegmentBase",
            "BaseURL",
            "ContentProtection",
        ] {
            assert!(PREVIEW_PARSE_JS.contains(needle), "preview-parse.js is missing {needle:?}");
        }
        for html in [PREVIEW_HLS_HTML, PREVIEW_DASH_HTML] {
            assert!(html.contains("/ui/preview-parse.js"));
            assert!(html.contains("/ui/preview.js"));
        }
        for label in [
            "Trigger Conditions",
            "Resource Browser",
            "Audio Tracks",
            "Configure Encoder",
            "Configure Stream",
            "Configure Variant",
            "Preview Package",
            "Package configuration",
            "Materialization status",
            "Channel Captioning Preview",
            "QR code",
            "Caption Track",
            "Import WebVTT / SRT / SCC file",
            "SCC (CEA-608)",
            "Error correction",
            "Save Captions",
            "Clear Captions",
            "StartPreview",
            "Make this segment active.",
            "Edit Segment",
            "Configure Material",
            "Add a new encoder.",
            "Add a new variant.",
            "Add a new package.",
        ] {
            assert!(INDEX_HTML.contains(label), "index.html is missing label {label:?}");
        }

        // No original vendor/product names in the shipped UI assets.
        for (name, body) in [
            ("index.html", INDEX_HTML),
            ("app.js", APP_JS),
            ("style.css", STYLE_CSS),
            ("preview-hls.html", PREVIEW_HLS_HTML),
            ("preview-dash.html", PREVIEW_DASH_HTML),
            ("preview.js", PREVIEW_JS),
            ("preview.css", PREVIEW_CSS),
        ] {
            let lower = body.to_ascii_lowercase();
            for banned in ["telestream", "lightspeed", "openstage"] {
                assert!(!lower.contains(banned), "{name} must not contain vendor name {banned}");
            }
        }
    }

    #[test]
    fn navigation_follows_spa_route_order_and_keeps_diagnostics() {
        // The five workspace destinations appear in the documented workflow order.
        let primary = [
            ("sources", "#/live/sources"),
            ("programs", "#/live/programs"),
            ("encoders", "#/live/encoders"),
            ("packages", "#/live/packages"),
            ("channels", "#/live/channels"),
        ];
        let mut last = 0usize;
        for (route, href) in primary {
            let marker = format!("data-route=\"{route}\"");
            let pos = INDEX_HTML
                .find(&marker)
                .unwrap_or_else(|| panic!("missing nav link for {route}"));
            assert!(pos >= last, "{route} must keep the documented order");
            last = pos;
            let link_start = INDEX_HTML[..pos].rfind("<a ").expect("anchor start");
            let link_end = INDEX_HTML[pos..].find('>').expect("anchor end") + pos;
            let anchor = &INDEX_HTML[link_start..link_end];
            assert!(
                anchor.contains(&format!("href=\"{href}\"")),
                "anchor for {route} must target {href}"
            );
        }

        // Diagnostics routes stay reachable after the primary destinations.
        for (route, href) in [("workers", "#/live/workers"), ("snmp", "#/live/snmp")] {
            let pos = INDEX_HTML
                .find(&format!("data-route=\"{route}\""))
                .unwrap_or_else(|| panic!("missing diagnostics link for {route}"));
            assert!(
                pos > last,
                "{route} must come after the five primary destinations"
            );
            let link_start = INDEX_HTML[..pos]
                .rfind("<a ")
                .expect("diagnostics anchor start");
            let link_end = INDEX_HTML[pos..].find('>').expect("diagnostics anchor end") + pos;
            let anchor = &INDEX_HTML[link_start..link_end];
            assert!(
                anchor.contains(&format!("href=\"{href}\"")),
                "diagnostics anchor for {route} must target {href}"
            );
        }
        assert_eq!(INDEX_HTML.matches("data-route=\"").count(), 7);
        assert!(
            INDEX_HTML.contains("id=\"nav-console\""),
            "protocol console entry point"
        );
        assert_eq!(
            INDEX_HTML.matches("data-screen=\"").count(),
            7,
            "seven screen sections"
        );
        for screen in [
            "sources", "programs", "encoders", "packages", "channels", "workers", "snmp",
        ] {
            assert!(
                INDEX_HTML.contains(&format!("data-screen=\"{screen}\"")),
                "missing screen section {screen}"
            );
        }
    }

    #[test]
    fn shell_menu_screens_and_dialogs_carry_documented_labels() {
        let required = [
            // Auth gate + account + system menus
            "Sign In",
            "Username",
            "Password",
            "Remember Me",
            "sessionStorage",
            "local demo fallback",
            "PBKDF2",
            "Change Password",
            "Log Out",
            "Export Configuration",
            "Import Configuration",
            // Upload Assets is enabled and backed by the assets dialog/API
            "Upload Assets",
            "Upload Assets",
            "Uploaded assets",
            "Settings",
            "Download System Logs",
            "About",
            // Workspace + diagnostics screens
            "Sources",
            "Programs",
            "Encoders",
            "Packages",
            "Channels",
            "Workers",
            "SNMP",
            "Command Protocol Console",
            // Live source / program panels
            "Source Statistics",
            "Audio Tracks",
            "Text Tracks",
            "Configure Source",
            "Add a new source.",
            "Add a new program.",
            "Configure Program",
            "Materials",
            "Streams",
            "Add a new stream.",
            "Custom Stream",
            "Configured output package",
            // Configure Channel dialog
            "Configure Channel",
            "Channel Start",
            "Captioning",
            "Name",
            "Source",
            "Description",
            "Program",
            "Video Stream",
            "Audio Stream",
            "Packages / Outputs",
            "Package",
            "Outputs",
            "Cancel",
            "Save",
            "Close",
            // Schedule dialogs
            "Schedule Channel Activation",
            "Month calendar grid",
            "Scheduled Streams",
            "Configure Channel Event",
            "Event Time",
            "Range",
            "Start By",
            "End By",
            "Weekdays",
            "Title",
            "Schedule",
            "Once",
            "Daily",
            "Weekly",
            "Monthly",
            "Invalid range.",
            // Packages / outputs
            "S3 Push state hints",
            "s3Path + fileName",
            "Retries",
            "max_attempts",
            "Manifest completion",
            "#EXT-X-ENDLIST",
            "&lt;/MPD&gt;",
            "Package configuration",
            // Settings tabs and info
            "Network Configuration",
            "External Resources",
            "Notifications",
            "Thumbnails",
            "Social Media Accounts",
            "Audio Descriptions",
            "Advanced",
            // Reference port map
            "8083",
            "18000",
            "8089",
            "15000",
            "1935",
            "2379",
            "163",
        ];
        for label in required {
            assert!(
                INDEX_HTML.contains(label),
                "index.html is missing documented label {label:?}"
            );
        }

        // Settings dialog has exactly the eight documented tabs in order
        // (the Webhooks tab was added in M2 P1).
        let tab_marker = "data-settings-tab=\"";
        assert_eq!(INDEX_HTML.matches(tab_marker).count(), 8);
        let tabs = [
            ("network", "Network Configuration"),
            ("external", "External Resources"),
            ("notifications", "Notifications"),
            ("webhooks", "Webhooks"),
            ("thumbnails", "Thumbnails"),
            ("social", "Social Media Accounts"),
            ("audio", "Audio Descriptions"),
            ("advanced", "Advanced"),
        ];
        let mut last = 0usize;
        for (key, label) in tabs {
            let marker = format!("id=\"settings-tab-{key}\"");
            let pos = INDEX_HTML
                .find(&marker)
                .unwrap_or_else(|| panic!("missing settings tab {key}"));
            assert!(pos > last || last == 0, "settings tab {key} out of order");
            last = pos;
            let end = INDEX_HTML[pos..].find("</button>").expect("tab button end") + pos;
            assert!(
                INDEX_HTML[pos..end].contains(label),
                "settings tab {key} must be labelled {label}"
            );
            assert!(INDEX_HTML.contains(&format!("id=\"settings-panel-{key}\"")));
        }
        // Webhooks panel carries the subscribe form, list and delivery table;
        // app.js holds the English -> zh-Hant strings for the new controls.
        for marker in [
            "id=\"webhook-form\"",
            "id=\"webhook-name\"",
            "id=\"webhook-url\"",
            "id=\"webhook-secret\"",
            "id=\"webhook-events\"",
            "id=\"webhook-list\"",
            "id=\"webhook-deliveries-body\"",
            "id=\"webhook-refresh\"",
        ] {
            assert!(INDEX_HTML.contains(marker), "missing webhook UI marker {marker}");
        }
        assert!(APP_JS.contains("Event Webhooks"));
        assert!(APP_JS.contains("事件 Webhook"));
        assert!(APP_JS.contains("/api/webhooks"));

        // Upload Assets is enabled and wired to the assets dialog/API.
        let upload_pos = INDEX_HTML.find("id=\"menu-upload-assets\"").unwrap();
        let upload_end = INDEX_HTML[upload_pos..].find('>').unwrap() + upload_pos;
        assert!(!INDEX_HTML[upload_pos..upload_end].contains("disabled"));

        // Every interactive control is enabled (no static disabled placeholders).
        assert!(
            !INDEX_HTML.contains("disabled"),
            "index.html must not ship statically disabled placeholder controls"
        );

        // Functional CRUD forms and save controls exist for the new routes.
        for id in [
            "source-form",
            "source-list",
            "source-save",
            "source-remove-button",
            "program-form",
            "program-list",
            "program-save",
            "program-remove-button",
            "asset-form",
            "asset-file",
            "asset-upload",
            "asset-list",
            "dialog-assets",
            "schedule-form",
            "schedule-save",
            "scheduled-list",
            "event-save",
            "channel-dialog-description",
            "channel-dialog-program",
            "channel-dialog-video",
            "channel-dialog-audio",
            "channel-dialog-captioning",
            "channel-dialog-package",
            "channel-dialog-outputs",
            "outputs-save",
            "outputs-preview-button",
            "settings-save",
            "settings-ws-port",
            "settings-resource-add",
            "settings-notify-email",
            "settings-thumb-width",
            "settings-social-add",
            "settings-audio-add",
            "settings-log-level",
            "encoder-streams-body",
        ] {
            assert!(
                INDEX_HTML.contains(&format!("id=\"{id}\"")),
                "index.html is missing functional control id={id}"
            );
        }
    }

    #[test]
    fn app_js_implements_auth_gate_navigation_and_aligned_dialogs() {
        for needle in [
            "sessionStorage",
            "sessionStorage.setItem(SESSION_KEY",
            "sessionStorage.removeItem(SESSION_KEY",
            "DEMO_USERNAME = 'admin'",
            "#/signin",
            "#/live/sources",
            "'/live/programs'",
            "'/live/encoders'",
            "'/live/packages'",
            "'/live/channels'",
            "'/live/workers'",
            "'/live/snmp'",
            "showModal",
            "SCREEN_TITLES",
            "renderChannels",
            "handleSignIn",
            "signOut",
            "openPasswordDialog",
            "exportConfiguration",
            "handleImportFile",
            "downloadSystemLogs",
            "openChannelDialog",
            "handleChannelDialogSubmit",
            "openScheduleDialog",
            "renderCalendar",
            "selectSettingsTab",
            "validateOutputsForm",
            "saveOutputs",
            "previewOutputTarget",
            "openConsole",
            "/api/channels",
            "/api/workers",
            "/api/outputs/config",
            "/api/snmp",
            "/api/sources",
            "/api/programs",
            "/api/assets",
            "/api/schedules",
            "/api/settings",
            "/api/command",
            "/api/config/import",
            "handleSourceSubmit",
            "deleteSelectedSource",
            "addSourceTrack",
            "handleProgramSubmit",
            "deleteSelectedProgram",
            "handleAssetUpload",
            "openAssetsDialog",
            "fileToBase64",
            "readAsDataURL",
            "renderEncoders",
            "handleScheduleSubmit",
            "deleteSchedule",
            "handleEventSave",
            "openEventDialog",
            "handleSettingsSave",
            "openSettings",
            "addSettingsListItem",
            "REFRESH_MS = 1500",
            "downloadJson",
        ] {
            assert!(APP_JS.contains(needle), "app.js is missing {needle:?}");
        }

        // No external origins are contacted: every fetch target is a same-origin path.
        let mut call_count = 0usize;
        for (index, _) in APP_JS.match_indices("fetchJson(") {
            if APP_JS[..index].ends_with("function ") {
                continue;
            }
            let rest = APP_JS[index + "fetchJson(".len()..].trim_start();
            call_count += 1;
            assert!(
                rest.starts_with("'/") || rest.starts_with("`/"),
                "fetchJson call must use a same-origin path, found {:?}",
                rest.chars().take(24).collect::<String>()
            );
        }
        assert!(
            call_count >= 8,
            "expected the documented data routes to be fetched"
        );
        assert!(!APP_JS.contains("new WebSocket"));
        assert!(!APP_JS.contains("innerHTML"));
    }
}
