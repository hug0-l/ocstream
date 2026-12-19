//! Std-only HTTP/1.1 JSON server and routing table for OpenCapture Stream.
//!
//! Supported routes:
//!
//! | Method | Path | Purpose |
//! |--------|------|---------|
//! | GET    | `/health` | liveness + own product/service identity |
//! | GET    | `/api/version` | own product name/version (LV-ID-01) |
//! | GET    | `/api/channels` | list channels |
//! | POST   | `/api/channels` | create a channel from `{"name","source"}` |
//! | POST   | `/api/channels/{id}/start` | `Waiting -> Queued -> Recording`, spawn all workers |
//! | POST   | `/api/channels/{id}/stop` | `Recording -> Pending`, exit program/preview, encode drains |
//! | POST   | `/api/channels/{id}/complete` | `Pending -> Complete`, exit encode |
//! | GET    | `/api/workers` | per-channel worker snapshot |
//! | GET    | `/api/outputs/config` | current S3 push/deploy output configuration |
//! | GET    | `/api/snmp` | current SNMP agent + OID map configuration and validation |
//! | GET    | `/` | embedded Web GUI (`text/html`) |
//! | GET    | `/ui/app.js` | embedded Web GUI script (`text/javascript`) |
//! | GET    | `/ui/style.css` | embedded Web GUI stylesheet (`text/css`) |
//!
//! The server is intentionally dependency-free beyond `serde_json`: one request
//! per connection, `Content-Length` bodies only, bounded header/body sizes and
//! `Connection: close` responses. It performs no outbound network I/O.

use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::time::Duration;

use serde_json::{json, Value};

use crate::channel::{ChannelError, ChannelManager};
use crate::identity;
use crate::outputs::S3OutputConfig;
use crate::snmp::{OidMap, SnmpAgentConfig};
use crate::ui::{self, UiAsset};

/// Read timeout applied to accepted connections.
pub const READ_TIMEOUT: Duration = Duration::from_secs(10);
/// Write timeout applied to accepted connections.
pub const WRITE_TIMEOUT: Duration = Duration::from_secs(10);
/// Maximum request header block size (excluding the terminating blank line).
pub const MAX_HEADER_BYTES: usize = 64 * 1024;
/// Maximum request body size accepted through `Content-Length`.
pub const MAX_BODY_BYTES: usize = 1024 * 1024;

/// Shared state behind the HTTP API. Cloneable for embedding/tests.
#[derive(Debug, Clone)]
pub struct AppState {
    pub channels: ChannelManager,
    pub outputs: S3OutputConfig,
    pub snmp: SnmpAgentConfig,
    pub oids: OidMap,
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            channels: ChannelManager::new(),
            outputs: S3OutputConfig::default(),
            snmp: SnmpAgentConfig::default(),
            oids: OidMap::default(),
        }
    }
}

impl AppState {
    /// New empty state using the built-in output and SNMP defaults.
    pub fn new() -> Self {
        Self::default()
    }
}

/// Route one JSON API request and return `(HTTP status, JSON body)`.
///
/// `path` may include a query string; it is ignored for matching. Request method
/// matching is ASCII case-insensitive for direct callers, while the HTTP parser
/// accepts standard uppercase tokens. Static Web GUI routes (`/`, `/ui/app.js`,
/// `/ui/style.css`) are served by [`route_http`]; this function only produces
/// JSON and reports them as `404`.
pub fn route(state: &mut AppState, method: &str, path: &str, body: &str) -> (u16, Value) {
    let path_only = path.split('?').next().unwrap_or(path);
    let parts: Vec<&str> = path_only.trim_matches('/').split('/').collect();
    let method_upper = method.to_ascii_uppercase();

    match (method_upper.as_str(), parts.as_slice()) {
        ("GET", ["health"]) => (
            200,
            json!({
                "status": "ok",
                "product": identity::PRODUCT_NAME,
                "service": identity::SERVICE_NAME,
            }),
        ),
        ("GET", ["api", "version"]) => (200, identity::version_json()),
        ("GET", ["api", "channels"]) => {
            let channels: Vec<Value> = state
                .channels
                .list()
                .iter()
                .map(|channel| channel.to_json())
                .collect();
            (200, json!({ "channels": channels }))
        }
        ("POST", ["api", "channels"]) => create_channel(state, body),
        ("POST", ["api", "channels", id, action]) => channel_action(state, id, action),
        ("GET", ["api", "workers"]) => (200, state.channels.workers_json()),
        ("GET", ["api", "outputs", "config"]) => {
            (200, json!({ "outputs": state.outputs.to_json() }))
        }
        ("GET", ["api", "snmp"]) => (200, snmp_json(state)),
        ("POST", ["api", "command"]) => {
            if body.trim().is_empty() {
                return (400, json!({ "error": "request body is empty" }));
            }
            match crate::protocol::handle_command(state, body).into_iter().next() {
                Some(reply) => (200, reply),
                None => (200, json!({ "replies": [] })),
            }
        }
        _ => {
            if known_path(parts.as_slice()) {
                (405, json!({ "error": "method not allowed" }))
            } else {
                (404, json!({ "error": "not found" }))
            }
        }
    }
}

fn known_path(parts: &[&str]) -> bool {
    matches!(
        parts,
        ["health"]
            | ["api", "version"]
            | ["api", "channels"]
            | ["api", "workers"]
            | ["api", "outputs", "config"]
            | ["api", "snmp"]
            | ["api", "command"]
    ) || matches!(
        parts,
        ["api", "channels", id, action]
            if id.parse::<u32>().is_ok()
                && matches!(*action, "start" | "stop" | "complete")
    )
}

/// Current SNMP agent + OID map configuration with a combined validation verdict.
fn snmp_json(state: &AppState) -> Value {
    let error = state
        .snmp
        .validate()
        .err()
        .map(|err| err.to_string())
        .or_else(|| state.oids.validate().err().map(|err| err.to_string()));
    json!({
        "snmp": state.snmp.to_json(),
        "snmp_oids": state.oids.to_json(),
        "valid": error.is_none(),
        "error": error,
    })
}

/// Body of one response produced by [`route_http`]: either JSON or an embedded
/// Web GUI asset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResponseBody {
    Json(Value),
    Asset(UiAsset),
}

/// Complete logical response for one request, before wire formatting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    pub body: ResponseBody,
}

impl HttpResponse {
    fn json(status: u16, value: Value) -> Self {
        Self {
            status,
            body: ResponseBody::Json(value),
        }
    }
}

/// Full HTTP router: serves the embedded Web GUI on `GET /`, `GET /ui/app.js`
/// and `GET /ui/style.css`, and delegates every other path to [`route`].
///
/// Non-GET requests to an asset path return `405` with a JSON error body, like
/// any other known route called with the wrong method.
pub fn route_http(state: &mut AppState, method: &str, path: &str, body: &str) -> HttpResponse {
    let path_only = path.split('?').next().unwrap_or(path);
    let trimmed = path_only.trim_matches('/');
    let parts: Vec<&str> = if trimmed.is_empty() {
        Vec::new()
    } else {
        trimmed.split('/').collect()
    };
    if let Some(asset) = ui::asset_for(parts.as_slice()) {
        if method.eq_ignore_ascii_case("GET") {
            return HttpResponse {
                status: 200,
                body: ResponseBody::Asset(asset),
            };
        }
        return HttpResponse::json(405, json!({ "error": "method not allowed" }));
    }
    let (status, value) = route(state, method, path, body);
    HttpResponse::json(status, value)
}

fn create_channel(state: &mut AppState, body: &str) -> (u16, Value) {
    if body.trim().is_empty() {
        return (400, json!({ "error": "request body is empty" }));
    }
    let value: Value = match serde_json::from_str(body) {
        Ok(value) => value,
        Err(err) => return (400, json!({ "error": format!("invalid JSON: {err}") })),
    };
    let Some(obj) = value.as_object() else {
        return (
            400,
            json!({ "error": "request body must be a JSON object" }),
        );
    };
    let name = match obj.get("name") {
        Some(Value::String(name)) => name.as_str(),
        Some(_) => return (400, json!({ "error": "field 'name' must be a string" })),
        None => return (400, json!({ "error": "field 'name' is required" })),
    };
    let source = match obj.get("source") {
        Some(Value::String(source)) => source.as_str(),
        Some(_) => return (400, json!({ "error": "field 'source' must be a string" })),
        None => return (400, json!({ "error": "field 'source' is required" })),
    };

    match state.channels.create(name, source) {
        Ok(id) => {
            let channel = state
                .channels
                .get(id)
                .map(|channel| channel.to_json())
                .unwrap_or(Value::Null);
            (201, json!({ "ok": true, "id": id, "channel": channel }))
        }
        Err(ChannelError::InvalidInput(message)) => (400, json!({ "error": message })),
        Err(err) => (400, json!({ "error": err.to_string() })),
    }
}

fn channel_action(state: &mut AppState, id_text: &str, action: &str) -> (u16, Value) {
    let id: u32 = match id_text.parse() {
        Ok(id) => id,
        Err(_) => return (400, json!({ "error": "invalid channel id" })),
    };

    let result = match action {
        "start" => state.channels.start(id),
        "stop" => state.channels.stop(id),
        "complete" => state.channels.complete(id),
        _ => return (404, json!({ "error": "not found" })),
    };

    match result {
        Ok(()) => match state.channels.get(id) {
            Some(channel) => (
                200,
                json!({
                    "ok": true,
                    "state": channel.state.as_str(),
                    "channel": channel.to_json(),
                }),
            ),
            None => (
                500,
                json!({ "error": "channel state unavailable after transition" }),
            ),
        },
        Err(ChannelError::NotFound(missing)) => (
            404,
            json!({ "error": format!("channel {missing} not found") }),
        ),
        Err(ChannelError::InvalidInput(message)) => (400, json!({ "error": message })),
        Err(err @ ChannelError::IllegalTransition { .. }) => {
            (409, json!({ "error": err.to_string() }))
        }
    }
}

#[derive(Debug)]
struct Request {
    method: String,
    target: String,
    body: String,
}

#[derive(Debug)]
enum RequestError {
    BadRequest(String),
    TooLarge(String),
    /// Connection-level read failure (timeout, reset, or premature close).
    Io,
}

/// Serve requests sequentially on `listener`, preserving `state` across
/// connections. One request is handled per connection.
pub fn serve(state: &mut AppState, listener: TcpListener) -> io::Result<()> {
    for incoming in listener.incoming() {
        match incoming {
            Ok(stream) => handle_connection(stream, state),
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        }
    }
    Ok(())
}

/// Handle exactly one HTTP/1.1 request on `stream`, write one JSON response and
/// close the connection. Read/write failures are contained to this connection.
pub fn handle_connection(mut stream: TcpStream, state: &mut AppState) {
    let _ = stream.set_read_timeout(Some(READ_TIMEOUT));
    let _ = stream.set_write_timeout(Some(WRITE_TIMEOUT));

    match read_request(&mut stream) {
        Ok(request) => {
            let response = route_http(state, &request.method, &request.target, &request.body);
            let _ = write_http_response(&mut stream, &response);
        }
        Err(RequestError::TooLarge(message)) => {
            let _ = write_json_response(&mut stream, 413, &json!({ "error": message }));
        }
        Err(RequestError::BadRequest(message)) => {
            let _ = write_json_response(&mut stream, 400, &json!({ "error": message }));
        }
        Err(RequestError::Io) => {
            // Timed out, reset, or closed mid-request: no useful response to send.
        }
    }
    let _ = stream.shutdown(Shutdown::Both);
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|window| window == b"\r\n\r\n")
}

fn read_request(stream: &mut TcpStream) -> Result<Request, RequestError> {
    let mut buf = Vec::with_capacity(2048);
    let mut chunk = [0u8; 2048];

    // 1. Read until the CRLFCRLF header terminator, bounded by MAX_HEADER_BYTES.
    let header_end = loop {
        let read = stream.read(&mut chunk).map_err(|_| RequestError::Io)?;
        if read == 0 {
            return Err(RequestError::BadRequest(
                "connection closed before headers were complete".into(),
            ));
        }
        buf.extend_from_slice(&chunk[..read]);
        if let Some(position) = find_header_end(&buf) {
            break position;
        }
        if buf.len() > MAX_HEADER_BYTES {
            return Err(RequestError::TooLarge(format!(
                "request headers exceed {MAX_HEADER_BYTES} bytes"
            )));
        }
    };
    if header_end > MAX_HEADER_BYTES {
        return Err(RequestError::TooLarge(format!(
            "request headers exceed {MAX_HEADER_BYTES} bytes"
        )));
    }

    // 2. Parse the request line and headers.
    let header_text = std::str::from_utf8(&buf[..header_end])
        .map_err(|_| RequestError::BadRequest("request headers are not valid UTF-8".into()))?;
    let mut lines = header_text.split("\r\n");
    let request_line = lines.next().unwrap_or("");
    let mut parts = request_line.split_whitespace();
    let method = parts
        .next()
        .ok_or_else(|| RequestError::BadRequest("missing HTTP method".into()))?;
    let target = parts
        .next()
        .ok_or_else(|| RequestError::BadRequest("missing request target".into()))?;
    let version = parts
        .next()
        .ok_or_else(|| RequestError::BadRequest("missing HTTP version".into()))?;
    if parts.next().is_some() {
        return Err(RequestError::BadRequest(
            "malformed request line: too many fields".into(),
        ));
    }
    if method.is_empty() || !method.bytes().all(|byte| byte.is_ascii_uppercase()) {
        return Err(RequestError::BadRequest("invalid HTTP method".into()));
    }
    if !target.starts_with('/') {
        return Err(RequestError::BadRequest(
            "request target must be an absolute path".into(),
        ));
    }
    if version != "HTTP/1.1" && version != "HTTP/1.0" {
        return Err(RequestError::BadRequest(
            "unsupported HTTP version; expected HTTP/1.1".into(),
        ));
    }

    let mut content_length: Option<usize> = None;
    for line in lines {
        if line.is_empty() {
            continue;
        }
        let Some((name, value)) = line.split_once(':') else {
            return Err(RequestError::BadRequest(
                "malformed header line: missing ':'".into(),
            ));
        };
        let name = name.trim();
        if name.is_empty() {
            return Err(RequestError::BadRequest("empty header name".into()));
        }
        if name.eq_ignore_ascii_case("content-length") {
            let value = value.trim();
            if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
                return Err(RequestError::BadRequest(
                    "invalid Content-Length header".into(),
                ));
            }
            let length: usize = value
                .parse()
                .map_err(|_| RequestError::BadRequest("Content-Length is too large".into()))?;
            if let Some(previous) = content_length {
                if previous != length {
                    return Err(RequestError::BadRequest(
                        "conflicting Content-Length headers".into(),
                    ));
                }
            }
            content_length = Some(length);
        } else if name.eq_ignore_ascii_case("transfer-encoding") {
            return Err(RequestError::BadRequest(
                "Transfer-Encoding is not supported; send Content-Length".into(),
            ));
        }
    }

    // 3. Read exactly Content-Length bytes of body (zero bytes when absent).
    let content_length = content_length.unwrap_or(0);
    if content_length > MAX_BODY_BYTES {
        return Err(RequestError::TooLarge(format!(
            "request body exceeds {MAX_BODY_BYTES} bytes"
        )));
    }
    let body_start = header_end + 4;
    let mut body = buf.get(body_start..).unwrap_or(&[]).to_vec();
    if body.len() > content_length {
        // One request per connection: ignore anything beyond Content-Length.
        body.truncate(content_length);
    }
    if body.len() < content_length {
        let existing = body.len();
        body.resize(content_length, 0);
        stream.read_exact(&mut body[existing..]).map_err(|err| {
            if err.kind() == io::ErrorKind::UnexpectedEof {
                RequestError::BadRequest(
                    "connection closed before request body was complete".into(),
                )
            } else {
                RequestError::Io
            }
        })?;
    }
    let body = String::from_utf8(body)
        .map_err(|_| RequestError::BadRequest("request body is not valid UTF-8".into()))?;

    Ok(Request {
        method: method.to_string(),
        target: target.to_string(),
        body,
    })
}

fn reason_phrase(status: u16) -> &'static str {
    match status {
        200 => "OK",
        201 => "Created",
        400 => "Bad Request",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        409 => "Conflict",
        413 => "Payload Too Large",
        500 => "Internal Server Error",
        _ => "Unknown",
    }
}

fn write_http_response(stream: &mut TcpStream, response: &HttpResponse) -> io::Result<()> {
    match &response.body {
        ResponseBody::Json(value) => write_json_response(stream, response.status, value),
        ResponseBody::Asset(asset) => write_asset_response(stream, response.status, asset),
    }
}

/// Content-Security-Policy for the embedded GUI: same-origin assets and API
/// calls only, no inline script/style and no framing.
const UI_CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' data:; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";

fn write_asset_response(stream: &mut TcpStream, status: u16, asset: &UiAsset) -> io::Result<()> {
    let head = format!(
        "HTTP/1.1 {status} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nCache-Control: no-cache\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nContent-Security-Policy: {UI_CSP}\r\nConnection: close\r\n\r\n",
        reason_phrase(status),
        asset.content_type,
        asset.body.len()
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(asset.body.as_bytes())?;
    stream.flush()
}

fn write_json_response(stream: &mut TcpStream, status: u16, value: &Value) -> io::Result<()> {
    let body = serde_json::to_vec(value).map_err(io::Error::other)?;
    let head = format!(
        "HTTP/1.1 {status} {}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        reason_phrase(status),
        body.len()
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(&body)?;
    stream.flush()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::channel::ChannelState;
    use std::net::SocketAddr;

    #[test]
    fn route_covers_health_version_channels_workers_outputs_and_errors() {
        let mut state = AppState::new();

        // Health, including a query string that must be ignored for routing.
        let (status, value) = route(&mut state, "GET", "/health", "");
        assert_eq!(status, 200);
        assert_eq!(value["status"], "ok");
        assert_eq!(value["product"], "OpenCapture Stream");
        assert_eq!(value["service"], "OpenCapture Stream Service");
        let (status, value) = route(&mut state, "GET", "/health?probe=1", "");
        assert_eq!(status, 200);
        assert_eq!(value["status"], "ok");

        // Version reports own product and own crate version only.
        let (status, value) = route(&mut state, "GET", "/api/version", "");
        assert_eq!(status, 200);
        assert_eq!(value["id"], "stream");
        assert_eq!(value["name"], "OpenCapture Stream");
        assert_eq!(value["version"], env!("CARGO_PKG_VERSION"));

        // Empty collections initially.
        let (status, value) = route(&mut state, "GET", "/api/channels", "");
        assert_eq!(status, 200);
        assert_eq!(value["channels"].as_array().unwrap().len(), 0);
        let (status, value) = route(&mut state, "GET", "/api/workers", "");
        assert_eq!(status, 200);
        assert_eq!(value["workers"].as_array().unwrap().len(), 0);
        assert_eq!(value["active"], 0);
        assert_eq!(value["total"], 0);

        // Outputs config is served from state and still validates.
        let (status, value) = route(&mut state, "GET", "/api/outputs/config", "");
        assert_eq!(status, 200);
        let outputs = &value["outputs"];
        assert_eq!(outputs["endpoint"], "http://127.0.0.1:9000");
        assert_eq!(outputs["bucket"], "opencapture-stream");
        assert_eq!(outputs["access_key"], "opencapture");
        assert_eq!(outputs["mode"], "push");
        assert!(S3OutputConfig::from_json(outputs)
            .unwrap()
            .validate()
            .is_ok());

        // POST /api/channels input validation: every bad body returns 400 and creates nothing.
        for bad_body in [
            "",
            "   ",
            "not json",
            "[]",
            "{}",
            r#"{"name": 7, "source": "sdi://1"}"#,
            r#"{"name": "Studio A"}"#,
            r#"{"name": "Studio A", "source": 9}"#,
            r#"{"name": "  ", "source": "sdi://1"}"#,
            r#"{"name": "Studio A", "source": " "}"#,
        ] {
            let (status, value) = route(&mut state, "POST", "/api/channels", bad_body);
            assert_eq!(status, 400, "body {bad_body:?} should be rejected");
            assert!(value["error"].is_string());
        }
        assert!(state.channels.list().is_empty());

        // Create two channels; whitespace is trimmed and workers start idle.
        let (status, value) = route(
            &mut state,
            "POST",
            "/api/channels",
            r#"{"name": " Studio A ", "source": " sdi://1 "}"#,
        );
        assert_eq!(status, 201);
        assert_eq!(value["ok"], true);
        assert_eq!(value["id"], 1);
        assert_eq!(value["channel"]["name"], "Studio A");
        assert_eq!(value["channel"]["source"], "sdi://1");
        assert_eq!(value["channel"]["state"], "Waiting");
        assert_eq!(value["channel"]["workers"]["program"], false);
        assert_eq!(value["channel"]["workers"]["encode"], false);
        assert_eq!(value["channel"]["workers"]["preview"], false);

        let (status, value) = route(
            &mut state,
            "POST",
            "/api/channels",
            r#"{"name": "Studio B", "source": "rtmp://example.test/live"}"#,
        );
        assert_eq!(status, 201);
        assert_eq!(value["id"], 2);

        let (status, value) = route(&mut state, "GET", "/api/channels", "");
        assert_eq!(status, 200);
        let channels = value["channels"].as_array().unwrap();
        assert_eq!(channels.len(), 2);
        assert_eq!(channels[0]["id"], 1);
        assert_eq!(channels[0]["name"], "Studio A");
        assert_eq!(channels[0]["state"], "Waiting");
        assert_eq!(channels[1]["id"], 2);
        assert_eq!(channels[1]["state"], "Waiting");

        // start: Waiting -> Queued -> Recording, all three workers spawned.
        let (status, value) = route(&mut state, "POST", "/api/channels/1/start", "");
        assert_eq!(status, 200);
        assert_eq!(value["ok"], true);
        assert_eq!(value["state"], "Recording");
        assert_eq!(value["channel"]["state"], "Recording");
        assert_eq!(value["channel"]["workers"]["program"], true);
        assert_eq!(value["channel"]["workers"]["encode"], true);
        assert_eq!(value["channel"]["workers"]["preview"], true);

        // Worker snapshot: 3 rows per channel; only channel 1's workers run.
        let (status, value) = route(&mut state, "GET", "/api/workers", "");
        assert_eq!(status, 200);
        let workers = value["workers"].as_array().unwrap();
        assert_eq!(workers.len(), 6);
        assert_eq!(value["active"], 3);
        assert_eq!(value["total"], 6);
        assert_eq!(workers[0]["channel_id"], 1);
        assert_eq!(workers[0]["channel_name"], "Studio A");
        assert_eq!(workers[0]["kind"], "program");
        assert_eq!(workers[0]["running"], true);
        assert_eq!(workers[1]["kind"], "encode");
        assert_eq!(workers[1]["running"], true);
        assert_eq!(workers[2]["kind"], "preview");
        assert_eq!(workers[2]["running"], true);
        assert_eq!(workers[3]["channel_id"], 2);
        assert_eq!(workers[3]["channel_name"], "Studio B");
        assert_eq!(workers[3]["kind"], "program");
        assert_eq!(workers[3]["running"], false);
        assert_eq!(workers[5]["kind"], "preview");
        assert_eq!(workers[5]["running"], false);

        // Illegal action ordering is 409 and leaves state unchanged.
        let (status, value) = route(&mut state, "POST", "/api/channels/1/start", "");
        assert_eq!(status, 409);
        assert!(value["error"]
            .as_str()
            .unwrap()
            .contains("Recording -> Queued"));
        let (status, _) = route(&mut state, "POST", "/api/channels/1/complete", "");
        assert_eq!(status, 409);
        let (status, _) = route(&mut state, "POST", "/api/channels/2/stop", "");
        assert_eq!(status, 409);
        let (status, _) = route(&mut state, "POST", "/api/channels/2/complete", "");
        assert_eq!(status, 409);
        assert_eq!(
            state.channels.get(1).unwrap().state,
            ChannelState::Recording
        );
        assert_eq!(state.channels.get(2).unwrap().state, ChannelState::Waiting);

        // stop: Recording -> Pending; program and preview exit, encode stays.
        let (status, value) = route(&mut state, "POST", "/api/channels/1/stop", "");
        assert_eq!(status, 200);
        assert_eq!(value["state"], "Pending");
        assert_eq!(value["channel"]["state"], "Pending");
        assert_eq!(value["channel"]["workers"]["program"], false);
        assert_eq!(value["channel"]["workers"]["encode"], true);
        assert_eq!(value["channel"]["workers"]["preview"], false);
        let (_, value) = route(&mut state, "GET", "/api/workers", "");
        assert_eq!(value["active"], 1);
        assert_eq!(value["total"], 6);
        let (status, _) = route(&mut state, "POST", "/api/channels/1/stop", "");
        assert_eq!(status, 409);

        // complete: Pending -> Complete; encode exits, no workers remain.
        let (status, value) = route(&mut state, "POST", "/api/channels/1/complete", "");
        assert_eq!(status, 200);
        assert_eq!(value["state"], "Complete");
        assert_eq!(value["channel"]["state"], "Complete");
        assert_eq!(value["channel"]["workers"]["program"], false);
        assert_eq!(value["channel"]["workers"]["encode"], false);
        assert_eq!(value["channel"]["workers"]["preview"], false);
        let (_, value) = route(&mut state, "GET", "/api/workers", "");
        assert_eq!(value["active"], 0);
        assert_eq!(value["total"], 6);
        let (status, _) = route(&mut state, "POST", "/api/channels/1/start", "");
        assert_eq!(status, 409);

        // Listing reflects final channel states.
        let (status, value) = route(&mut state, "GET", "/api/channels", "");
        assert_eq!(status, 200);
        let channels = value["channels"].as_array().unwrap();
        assert_eq!(channels[0]["state"], "Complete");
        assert_eq!(channels[1]["state"], "Waiting");

        // Unknown channel ids: malformed is 400, valid-but-missing is 404.
        let (status, value) = route(&mut state, "POST", "/api/channels/abc/start", "");
        assert_eq!(status, 400);
        assert_eq!(value["error"], "invalid channel id");
        for action in ["start", "stop", "complete"] {
            let (status, value) = route(
                &mut state,
                "POST",
                &format!("/api/channels/999/{action}"),
                "",
            );
            assert_eq!(status, 404, "missing channel {action}");
            assert!(value["error"].as_str().unwrap().contains("not found"));
        }

        // Unknown routes are 404; known routes with the wrong method are 405.
        let (status, value) = route(&mut state, "GET", "/api/nope", "");
        assert_eq!(status, 404);
        assert_eq!(value["error"], "not found");
        let (status, _) = route(&mut state, "POST", "/api/channels/1/reset", "");
        assert_eq!(status, 404);
        let (status, _) = route(&mut state, "POST", "/health", "");
        assert_eq!(status, 405);
        let (status, _) = route(&mut state, "GET", "/api/channels/1/start", "");
        assert_eq!(status, 405);
        let (status, _) = route(&mut state, "DELETE", "/api/channels", "");
        assert_eq!(status, 405);
        let (status, _) = route(&mut state, "GET", "/", "");
        assert_eq!(status, 404);
    }

    fn send_raw(addr: SocketAddr, chunks: &[&[u8]]) -> Vec<u8> {
        let mut stream = TcpStream::connect(addr).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        stream
            .set_write_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        for (index, chunk) in chunks.iter().enumerate() {
            stream.write_all(chunk).unwrap();
            if index + 1 < chunks.len() {
                // Deliberately separate chunks so header/body reads span TCP reads.
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        let mut response = Vec::new();
        stream.read_to_end(&mut response).unwrap();
        response
    }

    fn parse_response(raw: &[u8]) -> (u16, Value) {
        let text = std::str::from_utf8(raw).expect("HTTP response is UTF-8");
        let (head, body) = text
            .split_once("\r\n\r\n")
            .expect("response has header terminator");
        let mut lines = head.split("\r\n");
        let status_line = lines.next().expect("response has a status line");
        assert!(
            status_line.starts_with("HTTP/1.1 "),
            "unexpected status line: {status_line}"
        );
        let status: u16 = status_line
            .split_whitespace()
            .nth(1)
            .expect("status line has a code")
            .parse()
            .expect("status code is numeric");

        let mut content_length = None;
        let mut content_type = None;
        let mut connection = None;
        for line in lines {
            let (name, value) = line.split_once(':').expect("header line has ':'");
            let value = value.trim();
            if name.eq_ignore_ascii_case("content-length") {
                content_length = Some(value.parse::<usize>().expect("numeric Content-Length"));
            } else if name.eq_ignore_ascii_case("content-type") {
                content_type = Some(value.to_string());
            } else if name.eq_ignore_ascii_case("connection") {
                connection = Some(value.to_ascii_lowercase());
            }
        }
        assert_eq!(
            content_length,
            Some(body.len()),
            "response Content-Length must equal JSON body byte length"
        );
        assert!(
            content_type
                .as_deref()
                .unwrap_or("")
                .to_ascii_lowercase()
                .contains("application/json"),
            "response must declare a JSON content type"
        );
        assert_eq!(connection.as_deref(), Some("close"));
        let value: Value = serde_json::from_str(body).expect("response body is JSON");
        (status, value)
    }

    #[test]
    fn tcp_listener_round_trip_parses_content_length_and_routes_json() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        // The server thread handles six sequential connections, then returns its state.
        let server = std::thread::spawn(move || {
            let mut state = AppState::new();
            for _ in 0..6 {
                let (stream, _) = listener.accept().expect("accept connection");
                handle_connection(stream, &mut state);
            }
            state
        });

        // 1. GET over a raw HTTP/1.1 connection.
        let raw = send_raw(
            addr,
            &[b"GET /api/channels HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n"],
        );
        let (status, value) = parse_response(&raw);
        assert_eq!(status, 200);
        assert_eq!(value["channels"].as_array().unwrap().len(), 0);

        // 2. POST with a Content-Length body split across three TCP writes
        //    (headers, first half of the JSON, second half of the JSON).
        let body = br#"{"name":"TCP Studio","source":"srt://127.0.0.1:9000"}"#;
        let head = format!(
            "POST /api/channels HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        let split = body.len() / 2;
        let raw = send_raw(addr, &[head.as_bytes(), &body[..split], &body[split..]]);
        let (status, value) = parse_response(&raw);
        assert_eq!(status, 201);
        assert_eq!(value["ok"], true);
        assert_eq!(value["id"], 1);
        assert_eq!(value["channel"]["name"], "TCP Studio");
        assert_eq!(value["channel"]["source"], "srt://127.0.0.1:9000");
        assert_eq!(value["channel"]["state"], "Waiting");

        // 3. Zero-length body (Content-Length: 0) on a POST action.
        let raw = send_raw(
            addr,
            &[b"POST /api/channels/1/start HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"],
        );
        let (status, value) = parse_response(&raw);
        assert_eq!(status, 200);
        assert_eq!(value["state"], "Recording");
        assert_eq!(value["channel"]["workers"]["program"], true);
        assert_eq!(value["channel"]["workers"]["encode"], true);
        assert_eq!(value["channel"]["workers"]["preview"], true);

        // 4. State persists across connections: GET sees the started channel.
        let raw = send_raw(
            addr,
            &[b"GET /api/channels HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n"],
        );
        let (status, value) = parse_response(&raw);
        assert_eq!(status, 200);
        assert_eq!(value["channels"][0]["id"], 1);
        assert_eq!(value["channels"][0]["state"], "Recording");
        assert_eq!(value["channels"][0]["workers"]["program"], true);

        // 5. Malformed Content-Length is rejected with 400 without waiting for a body.
        let raw = send_raw(
            addr,
            &[b"POST /api/channels HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: nope\r\n\r\n"],
        );
        let (status, value) = parse_response(&raw);
        assert_eq!(status, 400);
        assert!(value["error"].as_str().unwrap().contains("Content-Length"));

        // 6. Oversized declared body is rejected with 413 before any body is read.
        let huge = format!(
            "POST /api/channels HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: {}\r\n\r\n",
            MAX_BODY_BYTES + 1
        );
        let raw = send_raw(addr, &[huge.as_bytes()]);
        let (status, value) = parse_response(&raw);
        assert_eq!(status, 413);
        assert!(value["error"].as_str().unwrap().contains("exceeds"));

        let final_state = server.join().expect("server thread joins");
        let channel = final_state
            .channels
            .get(1)
            .expect("created channel persists");
        assert_eq!(channel.name, "TCP Studio");
        assert_eq!(channel.state, ChannelState::Recording);
        assert!(channel.workers.all());
    }

    #[test]
    fn web_gui_routes_and_snmp_route_are_served() {
        let mut state = AppState::new();

        // GET / -> embedded HTML dashboard.
        let response = route_http(&mut state, "GET", "/", "");
        assert_eq!(response.status, 200);
        match &response.body {
            ResponseBody::Asset(asset) => {
                assert_eq!(asset.path, "/");
                assert!(asset.content_type.starts_with("text/html"));
                assert!(asset.body.contains("OpenCapture Stream"));
                assert!(asset.body.contains("/ui/app.js"));
                assert!(asset.body.contains("/ui/style.css"));
            }
            other => panic!("expected HTML asset, got {other:?}"),
        }

        // Query strings are ignored for asset routing too.
        let response = route_http(&mut state, "GET", "/?tab=channels", "");
        assert_eq!(response.status, 200);
        assert!(matches!(response.body, ResponseBody::Asset(asset) if asset.path == "/"));

        // GET /ui/app.js -> embedded script.
        let response = route_http(&mut state, "GET", "/ui/app.js", "");
        assert_eq!(response.status, 200);
        match &response.body {
            ResponseBody::Asset(asset) => {
                assert_eq!(asset.path, "/ui/app.js");
                assert!(asset.content_type.starts_with("text/javascript"));
                assert!(asset.body.contains("fetch("));
                assert!(asset.body.contains("/api/channels"));
                assert!(asset.body.contains("/api/workers"));
                assert!(asset.body.contains("/api/outputs/config"));
                assert!(asset.body.contains("/api/snmp"));
            }
            other => panic!("expected JS asset, got {other:?}"),
        }

        // GET /ui/style.css -> embedded stylesheet.
        let response = route_http(&mut state, "GET", "/ui/style.css?v=1", "");
        assert_eq!(response.status, 200);
        match &response.body {
            ResponseBody::Asset(asset) => {
                assert_eq!(asset.path, "/ui/style.css");
                assert!(asset.content_type.starts_with("text/css"));
                assert!(asset.body.contains(".panel"));
            }
            other => panic!("expected CSS asset, got {other:?}"),
        }

        // Non-GET on an asset path is 405 JSON, like any other known route.
        for method in ["POST", "PUT", "DELETE"] {
            for path in ["/", "/ui/app.js", "/ui/style.css"] {
                let response = route_http(&mut state, method, path, "");
                assert_eq!(response.status, 405, "{method} {path}");
                assert!(matches!(
                    &response.body,
                    ResponseBody::Json(value) if value["error"] == "method not allowed"
                ));
            }
        }

        // Unknown asset paths stay 404 JSON.
        for path in ["/ui/missing.js", "/ui/", "/favicon.ico", "/index.htm"] {
            let response = route_http(&mut state, "GET", path, "");
            assert_eq!(response.status, 404, "GET {path}");
            assert!(matches!(
                &response.body,
                ResponseBody::Json(value) if value["error"] == "not found"
            ));
        }

        // JSON API routes flow through route_http unchanged.
        let response = route_http(&mut state, "GET", "/api/version", "");
        assert_eq!(response.status, 200);
        assert!(matches!(
            &response.body,
            ResponseBody::Json(value) if value["id"] == "stream"
        ));
        let response = route_http(
            &mut state,
            "POST",
            "/api/channels",
            r#"{"name":"GUI Studio","source":"sdi://7"}"#,
        );
        assert_eq!(response.status, 201);
        let response = route_http(&mut state, "GET", "/api/channels", "");
        assert!(matches!(
            &response.body,
            ResponseBody::Json(value) if value["channels"][0]["name"] == "GUI Studio"
        ));

        // GET /api/snmp reflects AppState defaults and validates.
        let (status, value) = route(&mut state, "GET", "/api/snmp", "");
        assert_eq!(status, 200);
        assert_eq!(value["snmp"]["enabled"], false);
        assert_eq!(value["snmp"]["community"], "opencapture");
        assert_eq!(value["snmp"]["trap_destination"], "");
        assert_eq!(
            value["snmp_oids"]["enterprise_base"],
            crate::snmp::PLACEHOLDER_ENTERPRISE_BASE
        );
        assert_eq!(value["snmp_oids"]["objects"].as_object().unwrap().len(), 6);
        assert_eq!(value["valid"], true);
        assert!(value["error"].is_null());

        // Invalid SNMP state is surfaced with valid=false and an error string.
        state.snmp.enabled = true;
        state.snmp.community = "bad community".into();
        let (status, value) = route(&mut state, "GET", "/api/snmp?probe=1", "");
        assert_eq!(status, 200);
        assert_eq!(value["valid"], false);
        assert!(value["error"].as_str().unwrap().contains("community"));

        // Known route, wrong method -> 405 JSON.
        let (status, value) = route(&mut state, "POST", "/api/snmp", "");
        assert_eq!(status, 405);
        assert_eq!(value["error"], "method not allowed");
    }

    fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
        headers
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    fn get_asset(addr: SocketAddr, target: &str) -> (u16, Vec<(String, String)>, Vec<u8>) {
        let request =
            format!("GET {target} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n");
        let raw = send_raw(addr, &[request.as_bytes()]);
        let split = raw
            .windows(4)
            .position(|window| window == b"\r\n\r\n")
            .expect("response has header terminator");
        let head = std::str::from_utf8(&raw[..split]).expect("response headers are UTF-8");
        let mut lines = head.split("\r\n");
        let status: u16 = lines
            .next()
            .expect("status line")
            .split_whitespace()
            .nth(1)
            .expect("status code")
            .parse()
            .expect("numeric status code");
        let headers: Vec<(String, String)> = lines
            .filter_map(|line| {
                line.split_once(':').map(|(name, value)| {
                    (name.trim().to_ascii_lowercase(), value.trim().to_string())
                })
            })
            .collect();
        (status, headers, raw[split + 4..].to_vec())
    }

    #[test]
    fn tcp_listener_serves_web_gui_assets_with_correct_headers() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let server = std::thread::spawn(move || {
            let mut state = AppState::new();
            for _ in 0..4 {
                let (stream, _) = listener.accept().expect("accept connection");
                handle_connection(stream, &mut state);
            }
        });

        // 1. Dashboard document.
        let (status, headers, body) = get_asset(addr, "/");
        assert_eq!(status, 200);
        assert!(header(&headers, "content-type")
            .unwrap()
            .starts_with("text/html"));
        assert_eq!(header(&headers, "connection"), Some("close"));
        assert_eq!(header(&headers, "x-content-type-options"), Some("nosniff"));
        assert!(header(&headers, "content-security-policy")
            .unwrap()
            .contains("default-src 'none'"));
        assert_eq!(
            header(&headers, "content-length")
                .unwrap()
                .parse::<usize>()
                .unwrap(),
            body.len()
        );
        assert_eq!(body, crate::ui::INDEX_HTML.as_bytes());
        let text = std::str::from_utf8(&body).unwrap();
        assert!(text.contains("OpenCapture Stream"));

        // 2. Script.
        let (status, headers, body) = get_asset(addr, "/ui/app.js");
        assert_eq!(status, 200);
        assert!(header(&headers, "content-type")
            .unwrap()
            .starts_with("text/javascript"));
        assert_eq!(
            header(&headers, "content-length")
                .unwrap()
                .parse::<usize>()
                .unwrap(),
            body.len()
        );
        assert_eq!(body, crate::ui::APP_JS.as_bytes());

        // 3. Stylesheet.
        let (status, headers, body) = get_asset(addr, "/ui/style.css");
        assert_eq!(status, 200);
        assert!(header(&headers, "content-type")
            .unwrap()
            .starts_with("text/css"));
        assert_eq!(body, crate::ui::STYLE_CSS.as_bytes());

        // 4. Wrong method on an asset path is a JSON 405 over real TCP too.
        let raw = send_raw(
            addr,
            &[b"POST / HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"],
        );
        let (status, value) = parse_response(&raw);
        assert_eq!(status, 405);
        assert_eq!(value["error"], "method not allowed");

        server.join().expect("server thread joins");
    }
}
