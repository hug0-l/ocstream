//! Std-only HTTP/1.1 JSON server and routing table for OpenCapture Stream.
//!
//! Supported routes:
//!
//! | Method | Path | Purpose |
//! |--------|------|---------|
//! | GET    | `/health` | liveness + own product/service identity |
//! | GET    | `/api/version` | own product name/version (LV-ID-01) |
//! | GET    | `/api/channels` | list channels |
//! | POST   | `/api/channels` | create a channel (`name`, `source`, optional metadata) |
//! | PUT    | `/api/channels/{id}` | update a channel's configuration |
//! | POST   | `/api/channels/{id}/start` | `Waiting -> Queued -> Recording`, spawn all workers |
//! | POST   | `/api/channels/{id}/stop` | `Recording -> Pending`, exit program/preview, encode drains |
//! | POST   | `/api/channels/{id}/complete` | `Pending -> Complete`, exit encode |
//! | GET    | `/api/workers` | per-channel worker snapshot |
//! | GET    | `/api/sources`, POST `/api/sources`, PUT/DELETE `/api/sources/{id}` | capture source store |
//! | GET    | `/api/programs`, POST `/api/programs`, PUT/DELETE `/api/programs/{id}` | program store |
//! | GET    | `/api/assets`, POST `/api/assets`, DELETE `/api/assets/{name}` | uploaded asset library (`data/assets/`) |
//! | GET    | `/api/schedules`, POST `/api/schedules`, DELETE `/api/schedules/{id}` | scheduled channel activations |
//! | GET    | `/api/settings`, POST `/api/settings` | seven-section runtime settings |
//! | GET    | `/api/outputs/config` | current S3 push/deploy output configuration |
//! | PUT/POST | `/api/outputs/config` | validate and replace the output configuration |
//! | POST   | `/api/config/import` | validate and apply configuration sections atomically |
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

use serde_json::{json, Map, Value};

use crate::channel::{ChannelDetails, ChannelError, ChannelManager, ChannelUpdate};
use crate::identity;
use crate::outputs::S3OutputConfig;
use crate::snmp::{OidMap, SnmpAgentConfig};
use crate::store::{
    self, ProgramPatch, ProgramStore, ScheduledChannel, SourcePatch, SourceStore, StoreError,
};
use crate::ui::{self, UiAsset};

/// Read timeout applied to accepted connections.
pub const READ_TIMEOUT: Duration = Duration::from_secs(10);
/// Write timeout applied to accepted connections.
pub const WRITE_TIMEOUT: Duration = Duration::from_secs(10);
/// Maximum request header block size (excluding the terminating blank line).
pub const MAX_HEADER_BYTES: usize = 64 * 1024;
/// Maximum request body size accepted through `Content-Length`.
///
/// Sized to hold the JSON/base64 envelope of a maximum-size asset upload
/// (5 MiB decoded is roughly 7 MiB of base64 plus JSON overhead).
pub const MAX_BODY_BYTES: usize = 8 * 1024 * 1024;

/// Shared state behind the HTTP API. Cloneable for embedding/tests.
#[derive(Debug, Clone)]
pub struct AppState {
    pub channels: ChannelManager,
    pub outputs: S3OutputConfig,
    pub snmp: SnmpAgentConfig,
    pub oids: OidMap,
    pub sources: SourceStore,
    pub programs: ProgramStore,
    pub schedules: Vec<ScheduledChannel>,
    pub next_schedule_id: u32,
    pub settings: Value,
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            channels: ChannelManager::new(),
            outputs: S3OutputConfig::default(),
            snmp: SnmpAgentConfig::default(),
            oids: OidMap::default(),
            sources: SourceStore::new(),
            programs: ProgramStore::new(),
            schedules: Vec::new(),
            next_schedule_id: 1,
            settings: store::default_settings(),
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
        ("PUT", ["api", "channels", id]) => update_channel(state, id, body),
        ("POST", ["api", "channels", id, action]) => channel_action(state, id, action),
        ("GET", ["api", "workers"]) => (200, state.channels.workers_json()),
        ("GET", ["api", "sources"]) => (200, sources_json(state)),
        ("POST", ["api", "sources"]) => create_source(state, body),
        ("PUT", ["api", "sources", id]) => update_source(state, id, body),
        ("DELETE", ["api", "sources", id]) => remove_source(state, id),
        ("GET", ["api", "programs"]) => (200, programs_json(state)),
        ("POST", ["api", "programs"]) => create_program(state, body),
        ("PUT", ["api", "programs", id]) => update_program(state, id, body),
        ("DELETE", ["api", "programs", id]) => remove_program(state, id),
        ("GET", ["api", "assets"]) => list_assets_route(),
        ("POST", ["api", "assets"]) => upload_asset(body),
        ("DELETE", ["api", "assets", name]) => delete_asset_route(name),
        ("GET", ["api", "schedules"]) => (200, schedules_json(state)),
        ("POST", ["api", "schedules"]) => create_schedule(state, body),
        ("DELETE", ["api", "schedules", id]) => remove_schedule(state, id),
        ("GET", ["api", "settings"]) => (200, json!({ "settings": state.settings })),
        ("POST", ["api", "settings"]) => update_settings(state, body),
        ("GET", ["api", "outputs", "config"]) => {
            (200, json!({ "outputs": state.outputs.to_json() }))
        }
        ("PUT", ["api", "outputs", "config"]) | ("POST", ["api", "outputs", "config"]) => {
            update_outputs(state, body)
        }
        ("POST", ["api", "config", "import"]) => import_config(state, body),
        ("GET", ["api", "snmp"]) => (200, snmp_json(state)),
        ("POST", ["api", "command"]) => {
            if body.trim().is_empty() {
                return (400, json!({ "error": "request body is empty" }));
            }
            match crate::protocol::handle_command(state, body)
                .into_iter()
                .next()
            {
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
            | ["api", "sources"]
            | ["api", "programs"]
            | ["api", "assets"]
            | ["api", "schedules"]
            | ["api", "settings"]
            | ["api", "outputs", "config"]
            | ["api", "config", "import"]
            | ["api", "snmp"]
            | ["api", "command"]
    ) || matches!(
        parts,
        ["api", "channels", id, action]
            if id.parse::<u32>().is_ok()
                && matches!(*action, "start" | "stop" | "complete")
    ) || matches!(
        parts,
        ["api", "channels", id] if id.parse::<u32>().is_ok()
    ) || matches!(
        parts,
        ["api", "sources", id] | ["api", "programs", id] | ["api", "schedules", id]
            if id.parse::<u32>().is_ok()
    ) || matches!(
        parts,
        ["api", "assets", name] if !name.is_empty()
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

fn parse_body_object(body: &str) -> Result<Map<String, Value>, (u16, Value)> {
    if body.trim().is_empty() {
        return Err((400, json!({ "error": "request body is empty" })));
    }
    let value: Value = match serde_json::from_str(body) {
        Ok(value) => value,
        Err(err) => return Err((400, json!({ "error": format!("invalid JSON: {err}") }))),
    };
    match value {
        Value::Object(obj) => Ok(obj),
        _ => Err((
            400,
            json!({ "error": "request body must be a JSON object" }),
        )),
    }
}

fn optional_string_field(obj: &Map<String, Value>, key: &str) -> Result<Option<String>, String> {
    match obj.get(key) {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(String::new())),
        Some(Value::String(value)) => Ok(Some(value.trim().to_string())),
        Some(_) => Err(format!("field '{key}' must be a string")),
    }
}

fn channel_detail_string(obj: &Map<String, Value>, key: &str) -> Result<String, String> {
    Ok(optional_string_field(obj, key)?.unwrap_or_default())
}

fn parse_channel_details(obj: &Map<String, Value>) -> Result<ChannelDetails, String> {
    let captioning = match obj.get("captioning") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(value)) => *value,
        Some(_) => return Err("field 'captioning' must be a boolean".into()),
    };
    Ok(ChannelDetails {
        description: channel_detail_string(obj, "description")?,
        program: channel_detail_string(obj, "program")?,
        video_stream: channel_detail_string(obj, "video_stream")?,
        audio_stream: channel_detail_string(obj, "audio_stream")?,
        captioning,
        package: channel_detail_string(obj, "package")?,
        outputs: channel_detail_string(obj, "outputs")?,
    })
}

fn parse_required_string<'a>(
    obj: &'a Map<String, Value>,
    key: &str,
) -> Result<&'a str, (u16, Value)> {
    match obj.get(key) {
        Some(Value::String(value)) => Ok(value.as_str()),
        Some(_) => Err((
            400,
            json!({ "error": format!("field '{key}' must be a string") }),
        )),
        None => Err((
            400,
            json!({ "error": format!("field '{key}' is required") }),
        )),
    }
}

fn create_channel(state: &mut AppState, body: &str) -> (u16, Value) {
    let obj = match parse_body_object(body) {
        Ok(obj) => obj,
        Err(err) => return err,
    };
    let name = match parse_required_string(&obj, "name") {
        Ok(name) => name,
        Err(err) => return err,
    };
    let source = match parse_required_string(&obj, "source") {
        Ok(source) => source,
        Err(err) => return err,
    };
    let details = match parse_channel_details(&obj) {
        Ok(details) => details,
        Err(message) => return (400, json!({ "error": message })),
    };

    match state.channels.create_with_details(name, source, details) {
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

fn update_channel(state: &mut AppState, id_text: &str, body: &str) -> (u16, Value) {
    let id: u32 = match id_text.parse() {
        Ok(id) => id,
        Err(_) => return (400, json!({ "error": "invalid channel id" })),
    };
    let obj = match parse_body_object(body) {
        Ok(obj) => obj,
        Err(err) => return err,
    };
    let mut update = ChannelUpdate::default();
    update.name = match optional_string_field(&obj, "name") {
        Ok(value) => value,
        Err(message) => return (400, json!({ "error": message })),
    };
    update.source = match optional_string_field(&obj, "source") {
        Ok(value) => value,
        Err(message) => return (400, json!({ "error": message })),
    };
    match optional_string_field(&obj, "description") {
        Ok(value) => update.description = value,
        Err(message) => return (400, json!({ "error": message })),
    }
    match optional_string_field(&obj, "program") {
        Ok(value) => update.program = value,
        Err(message) => return (400, json!({ "error": message })),
    }
    match optional_string_field(&obj, "video_stream") {
        Ok(value) => update.video_stream = value,
        Err(message) => return (400, json!({ "error": message })),
    }
    match optional_string_field(&obj, "audio_stream") {
        Ok(value) => update.audio_stream = value,
        Err(message) => return (400, json!({ "error": message })),
    }
    match optional_string_field(&obj, "package") {
        Ok(value) => update.package = value,
        Err(message) => return (400, json!({ "error": message })),
    }
    match optional_string_field(&obj, "outputs") {
        Ok(value) => update.outputs = value,
        Err(message) => return (400, json!({ "error": message })),
    }
    match obj.get("captioning") {
        None => {}
        Some(Value::Bool(value)) => update.captioning = Some(*value),
        Some(_) => {
            return (
                400,
                json!({ "error": "field 'captioning' must be a boolean" }),
            )
        }
    }

    match state.channels.update(id, update) {
        Ok(()) => match state.channels.get(id) {
            Some(channel) => (200, json!({ "ok": true, "channel": channel.to_json() })),
            None => (
                500,
                json!({ "error": "channel state unavailable after update" }),
            ),
        },
        Err(ChannelError::NotFound(missing)) => (
            404,
            json!({ "error": format!("channel {missing} not found") }),
        ),
        Err(ChannelError::InvalidInput(message)) => (400, json!({ "error": message })),
        Err(err) => (409, json!({ "error": err.to_string() })),
    }
}

/* ------------------------------------------------------------------------- */
/* Sources                                                                   */
/* ------------------------------------------------------------------------- */

fn sources_json(state: &AppState) -> Value {
    let sources: Vec<Value> = state
        .sources
        .list()
        .iter()
        .map(|source| source.to_json())
        .collect();
    json!({ "sources": sources })
}

fn create_source(state: &mut AppState, body: &str) -> (u16, Value) {
    let obj = match parse_body_object(body) {
        Ok(obj) => obj,
        Err(err) => return err,
    };
    let name = match parse_required_string(&obj, "name") {
        Ok(name) => name,
        Err(err) => return err,
    };
    let kind = match parse_required_string(&obj, "kind") {
        Ok(kind) => kind,
        Err(err) => return err,
    };
    let url = match optional_string_field(&obj, "url") {
        Ok(url) => url.unwrap_or_default(),
        Err(message) => return (400, json!({ "error": message })),
    };
    let config = obj.get("config").cloned();
    match state.sources.create(name, kind, &url, config) {
        Ok(id) => {
            let source = state
                .sources
                .get(id)
                .map(|source| source.to_json())
                .unwrap_or(Value::Null);
            (201, json!({ "ok": true, "id": id, "source": source }))
        }
        Err(StoreError::Invalid(message)) => (400, json!({ "error": message })),
        Err(err) => (400, json!({ "error": err.to_string() })),
    }
}

fn update_source(state: &mut AppState, id_text: &str, body: &str) -> (u16, Value) {
    let id: u32 = match id_text.parse() {
        Ok(id) => id,
        Err(_) => return (400, json!({ "error": "invalid source id" })),
    };
    let obj = match parse_body_object(body) {
        Ok(obj) => obj,
        Err(err) => return err,
    };
    let patch = SourcePatch {
        name: match optional_string_field(&obj, "name") {
            Ok(value) => value,
            Err(message) => return (400, json!({ "error": message })),
        },
        kind: match optional_string_field(&obj, "kind") {
            Ok(value) => value,
            Err(message) => return (400, json!({ "error": message })),
        },
        url: match optional_string_field(&obj, "url") {
            Ok(value) => value,
            Err(message) => return (400, json!({ "error": message })),
        },
        config: obj.get("config").cloned(),
    };
    match state.sources.update(id, patch) {
        Ok(source) => (200, json!({ "ok": true, "source": source.to_json() })),
        Err(StoreError::NotFound(message)) => (404, json!({ "error": message })),
        Err(StoreError::Invalid(message)) => (400, json!({ "error": message })),
    }
}

fn remove_source(state: &mut AppState, id_text: &str) -> (u16, Value) {
    let id: u32 = match id_text.parse() {
        Ok(id) => id,
        Err(_) => return (400, json!({ "error": "invalid source id" })),
    };
    match state.sources.remove(id) {
        Ok(source) => (
            200,
            json!({ "ok": true, "id": id, "removed": source.to_json() }),
        ),
        Err(StoreError::NotFound(message)) => (404, json!({ "error": message })),
        Err(StoreError::Invalid(message)) => (400, json!({ "error": message })),
    }
}

/* ------------------------------------------------------------------------- */
/* Programs                                                                  */
/* ------------------------------------------------------------------------- */

fn programs_json(state: &AppState) -> Value {
    let programs: Vec<Value> = state
        .programs
        .list()
        .iter()
        .map(|program| program.to_json())
        .collect();
    json!({ "programs": programs })
}

fn parse_renditions(obj: &Map<String, Value>) -> Result<Vec<Value>, String> {
    match obj.get("renditions") {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(items)) => Ok(items.clone()),
        Some(_) => Err("field 'renditions' must be an array".into()),
    }
}

fn create_program(state: &mut AppState, body: &str) -> (u16, Value) {
    let obj = match parse_body_object(body) {
        Ok(obj) => obj,
        Err(err) => return err,
    };
    let name = match parse_required_string(&obj, "name") {
        Ok(name) => name,
        Err(err) => return err,
    };
    let description = match optional_string_field(&obj, "description") {
        Ok(description) => description.unwrap_or_default(),
        Err(message) => return (400, json!({ "error": message })),
    };
    let renditions = match parse_renditions(&obj) {
        Ok(renditions) => renditions,
        Err(message) => return (400, json!({ "error": message })),
    };
    match state.programs.create(name, &description, renditions) {
        Ok(id) => {
            let program = state
                .programs
                .get(id)
                .map(|program| program.to_json())
                .unwrap_or(Value::Null);
            (201, json!({ "ok": true, "id": id, "program": program }))
        }
        Err(StoreError::Invalid(message)) => (400, json!({ "error": message })),
        Err(err) => (400, json!({ "error": err.to_string() })),
    }
}

fn update_program(state: &mut AppState, id_text: &str, body: &str) -> (u16, Value) {
    let id: u32 = match id_text.parse() {
        Ok(id) => id,
        Err(_) => return (400, json!({ "error": "invalid program id" })),
    };
    let obj = match parse_body_object(body) {
        Ok(obj) => obj,
        Err(err) => return err,
    };
    let patch = ProgramPatch {
        name: match optional_string_field(&obj, "name") {
            Ok(value) => value,
            Err(message) => return (400, json!({ "error": message })),
        },
        description: match optional_string_field(&obj, "description") {
            Ok(value) => value,
            Err(message) => return (400, json!({ "error": message })),
        },
        renditions: match parse_renditions(&obj) {
            Ok(renditions) => {
                if obj.contains_key("renditions") {
                    Some(renditions)
                } else {
                    None
                }
            }
            Err(message) => return (400, json!({ "error": message })),
        },
    };
    match state.programs.update(id, patch) {
        Ok(program) => (200, json!({ "ok": true, "program": program.to_json() })),
        Err(StoreError::NotFound(message)) => (404, json!({ "error": message })),
        Err(StoreError::Invalid(message)) => (400, json!({ "error": message })),
    }
}

fn remove_program(state: &mut AppState, id_text: &str) -> (u16, Value) {
    let id: u32 = match id_text.parse() {
        Ok(id) => id,
        Err(_) => return (400, json!({ "error": "invalid program id" })),
    };
    match state.programs.remove(id) {
        Ok(program) => (
            200,
            json!({ "ok": true, "id": id, "removed": program.to_json() }),
        ),
        Err(StoreError::NotFound(message)) => (404, json!({ "error": message })),
        Err(StoreError::Invalid(message)) => (400, json!({ "error": message })),
    }
}

/* ------------------------------------------------------------------------- */
/* Assets                                                                    */
/* ------------------------------------------------------------------------- */

fn list_assets_route() -> (u16, Value) {
    match store::list_assets() {
        Ok(assets) => {
            let items: Vec<Value> = assets.iter().map(|asset| asset.to_json()).collect();
            (200, json!({ "assets": items }))
        }
        Err(message) => (500, json!({ "error": message })),
    }
}

fn upload_asset(body: &str) -> (u16, Value) {
    let obj = match parse_body_object(body) {
        Ok(obj) => obj,
        Err(err) => return err,
    };
    let name = match parse_required_string(&obj, "name") {
        Ok(name) => name,
        Err(err) => return err,
    };
    let content = match parse_required_string(&obj, "content_base64") {
        Ok(content) => content,
        Err(err) => return err,
    };
    let name = match store::validate_asset_name(name) {
        Ok(name) => name,
        Err(message) => return (400, json!({ "error": message })),
    };
    let bytes = match store::decode_base64(content) {
        Ok(bytes) => bytes,
        Err(message) => {
            return (
                400,
                json!({ "error": format!("invalid base64: {message}") }),
            )
        }
    };
    if bytes.len() > store::ASSET_MAX_BYTES {
        return (
            413,
            json!({
                "error": format!(
                    "asset exceeds the maximum decoded size of {} bytes",
                    store::ASSET_MAX_BYTES
                )
            }),
        );
    }
    match store::write_asset(&name, &bytes) {
        Ok(asset) => (201, json!({ "ok": true, "asset": asset.to_json() })),
        Err(message) => (500, json!({ "error": message })),
    }
}

fn delete_asset_route(name: &str) -> (u16, Value) {
    let name = match store::validate_asset_name(name) {
        Ok(name) => name,
        Err(message) => return (400, json!({ "error": message })),
    };
    match store::delete_asset(&name) {
        Ok(true) => (200, json!({ "ok": true, "name": name })),
        Ok(false) => (404, json!({ "error": format!("asset '{name}' not found") })),
        Err(message) => (500, json!({ "error": message })),
    }
}

/* ------------------------------------------------------------------------- */
/* Schedules                                                                 */
/* ------------------------------------------------------------------------- */

fn schedules_json(state: &AppState) -> Value {
    let schedules: Vec<Value> = state
        .schedules
        .iter()
        .map(|schedule| schedule.to_json())
        .collect();
    json!({ "schedules": schedules })
}

fn create_schedule(state: &mut AppState, body: &str) -> (u16, Value) {
    let obj = match parse_body_object(body) {
        Ok(obj) => obj,
        Err(err) => return err,
    };
    let channel_id = match obj.get("channel_id") {
        Some(value) => match store::parse_channel_id(value) {
            Ok(id) => id,
            Err(message) => return (400, json!({ "error": message })),
        },
        None => return (400, json!({ "error": "field 'channel_id' is required" })),
    };
    let start_ms = match obj.get("start_ms") {
        Some(value) => match store::parse_start_ms(value) {
            Ok(value) => value,
            Err(message) => return (400, json!({ "error": message })),
        },
        None => return (400, json!({ "error": "field 'start_ms' is required" })),
    };
    let note = match store::parse_note(&obj) {
        Ok(note) => note,
        Err(message) => return (400, json!({ "error": message })),
    };
    if state.channels.get(channel_id).is_none() {
        return (
            404,
            json!({ "error": format!("channel {channel_id} not found") }),
        );
    }
    let id = state.next_schedule_id;
    let next = match id.checked_add(1) {
        Some(next) => next,
        None => return (400, json!({ "error": "schedule id space is exhausted" })),
    };
    state.next_schedule_id = next;
    let schedule = ScheduledChannel {
        id,
        channel_id,
        start_ms,
        note,
    };
    let value = schedule.to_json();
    state.schedules.push(schedule);
    (201, json!({ "ok": true, "id": id, "schedule": value }))
}

fn remove_schedule(state: &mut AppState, id_text: &str) -> (u16, Value) {
    let id: u32 = match id_text.parse() {
        Ok(id) => id,
        Err(_) => return (400, json!({ "error": "invalid schedule id" })),
    };
    match state.schedules.iter().position(|item| item.id == id) {
        Some(pos) => {
            let removed = state.schedules.remove(pos);
            (
                200,
                json!({ "ok": true, "id": id, "removed": removed.to_json() }),
            )
        }
        None => (404, json!({ "error": format!("schedule {id} not found") })),
    }
}

/* ------------------------------------------------------------------------- */
/* Settings / outputs / config import                                        */
/* ------------------------------------------------------------------------- */

fn update_settings(state: &mut AppState, body: &str) -> (u16, Value) {
    let obj = match parse_body_object(body) {
        Ok(obj) => obj,
        Err(err) => return err,
    };
    let patch = if let Some(settings) = obj.get("settings") {
        if !settings.is_object() {
            return (
                400,
                json!({ "error": "field 'settings' must be a JSON object" }),
            );
        }
        settings.clone()
    } else {
        Value::Object(obj)
    };
    match store::merge_settings(&state.settings, &patch) {
        Ok(merged) => {
            state.settings = merged.clone();
            (200, json!({ "ok": true, "settings": merged }))
        }
        Err(message) => (400, json!({ "error": message })),
    }
}

fn update_outputs(state: &mut AppState, body: &str) -> (u16, Value) {
    let obj = match parse_body_object(body) {
        Ok(obj) => obj,
        Err(err) => return err,
    };
    let target = match obj.get("outputs") {
        Some(Value::Object(_)) => obj.get("outputs").cloned().unwrap_or(Value::Null),
        Some(_) => {
            return (
                400,
                json!({ "error": "field 'outputs' must be a JSON object" }),
            )
        }
        None => Value::Object(obj),
    };
    let config = match S3OutputConfig::from_json(&target) {
        Ok(config) => config,
        Err(err) => return (400, json!({ "error": err.to_string() })),
    };
    if let Err(err) = config.validate() {
        return (400, json!({ "error": err.to_string() }));
    }
    state.outputs = config;
    (
        200,
        json!({ "ok": true, "outputs": state.outputs.to_json() }),
    )
}

fn import_config(state: &mut AppState, body: &str) -> (u16, Value) {
    let obj = match parse_body_object(body) {
        Ok(obj) => obj,
        Err(err) => return err,
    };
    let mut next = state.clone();
    let mut applied: Vec<&'static str> = Vec::new();

    if let Some(value) = obj.get("outputs") {
        let target = match value.get("outputs") {
            Some(inner @ Value::Object(_)) => inner.clone(),
            _ => value.clone(),
        };
        let config = match S3OutputConfig::from_json(&target) {
            Ok(config) => config,
            Err(err) => return (400, json!({ "error": format!("outputs: {err}") })),
        };
        if let Err(err) = config.validate() {
            return (400, json!({ "error": format!("outputs: {err}") }));
        }
        next.outputs = config;
        applied.push("outputs");
    }

    if let Some(value) = obj.get("settings") {
        match store::merge_settings(&next.settings, value) {
            Ok(merged) => next.settings = merged,
            Err(message) => return (400, json!({ "error": message })),
        }
        applied.push("settings");
    }

    if let Some(value) = obj.get("sources") {
        let items = match value.as_array() {
            Some(items) => items,
            None => return (400, json!({ "error": "field 'sources' must be an array" })),
        };
        if let Err(err) = next.sources.replace_from_values(items) {
            return (400, json!({ "error": err.to_string() }));
        }
        applied.push("sources");
    }

    if let Some(value) = obj.get("programs") {
        let items = match value.as_array() {
            Some(items) => items,
            None => return (400, json!({ "error": "field 'programs' must be an array" })),
        };
        if let Err(err) = next.programs.replace_from_values(items) {
            return (400, json!({ "error": err.to_string() }));
        }
        applied.push("programs");
    }

    if let Some(value) = obj.get("schedules") {
        let items = match value.as_array() {
            Some(items) => items,
            None => {
                return (
                    400,
                    json!({ "error": "field 'schedules' must be an array" }),
                )
            }
        };
        let mut schedules: Vec<ScheduledChannel> = Vec::with_capacity(items.len());
        for (index, item) in items.iter().enumerate() {
            let entry = match item.as_object() {
                Some(entry) => entry,
                None => {
                    return (
                        400,
                        json!({ "error": format!("schedules[{index}] must be a JSON object") }),
                    )
                }
            };
            let channel_id = match entry.get("channel_id").map(store::parse_channel_id) {
                Some(Ok(id)) => id,
                Some(Err(message)) => {
                    return (
                        400,
                        json!({ "error": format!("schedules[{index}]: {message}") }),
                    )
                }
                None => {
                    return (
                        400,
                        json!({ "error": format!("schedules[{index}].channel_id is required") }),
                    )
                }
            };
            if next.channels.get(channel_id).is_none() {
                return (
                    400,
                    json!({
                        "error": format!("schedules[{index}]: channel {channel_id} not found")
                    }),
                );
            }
            let start_ms = match entry.get("start_ms").map(store::parse_start_ms) {
                Some(Ok(value)) => value,
                Some(Err(message)) => {
                    return (
                        400,
                        json!({ "error": format!("schedules[{index}]: {message}") }),
                    )
                }
                None => {
                    return (
                        400,
                        json!({ "error": format!("schedules[{index}].start_ms is required") }),
                    )
                }
            };
            let note = match store::parse_note(entry) {
                Ok(note) => note,
                Err(message) => {
                    return (
                        400,
                        json!({ "error": format!("schedules[{index}]: {message}") }),
                    )
                }
            };
            schedules.push(ScheduledChannel {
                id: (index as u32).saturating_add(1),
                channel_id,
                start_ms,
                note,
            });
        }
        next.next_schedule_id = (schedules.len() as u32).saturating_add(1);
        next.schedules = schedules;
        applied.push("schedules");
    }

    if applied.is_empty() {
        return (
            400,
            json!({
                "error": "expected at least one of outputs, settings, sources, programs, schedules"
            }),
        );
    }

    *state = next;
    (
        200,
        json!({
            "ok": true,
            "applied": applied,
            "counts": {
                "sources": state.sources.len(),
                "programs": state.programs.len(),
                "schedules": state.schedules.len(),
            }
        }),
    )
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

    fn default_outputs_value() -> Value {
        S3OutputConfig::default().to_json()
    }

    #[test]
    fn sources_and_programs_routes_cover_crud_and_validation() {
        let mut state = AppState::new();

        let (status, value) = route(&mut state, "GET", "/api/sources", "");
        assert_eq!(status, 200);
        assert_eq!(value["sources"].as_array().unwrap().len(), 0);

        for bad in [
            "not json",
            "[]",
            "{}",
            r#"{"name":"Cam"}"#,
            r#"{"name":"","kind":"SDI"}"#,
            r#"{"name":"Cam","kind":"HDMI"}"#,
            r#"{"name":"Cam","kind":"SDI","url":7}"#,
            r#"{"name":7,"kind":"SDI"}"#,
        ] {
            let (status, value) = route(&mut state, "POST", "/api/sources", bad);
            assert_eq!(status, 400, "bad source body {bad:?}");
            assert!(value["error"].is_string());
        }
        assert!(state.sources.is_empty());

        let (status, value) = route(
            &mut state,
            "POST",
            "/api/sources",
            r#"{"name":" Studio Cam ","kind":"sdi","url":" sdi://1 ","config":{"channel":1}}"#,
        );
        assert_eq!(status, 201);
        assert_eq!(value["ok"], true);
        assert_eq!(value["id"], 1);
        assert_eq!(value["source"]["name"], "Studio Cam");
        assert_eq!(value["source"]["kind"], "SDI");
        assert_eq!(value["source"]["url"], "sdi://1");
        assert_eq!(value["source"]["config"]["channel"], 1);

        let (status, value) = route(
            &mut state,
            "POST",
            "/api/sources",
            r#"{"name":"Feed","kind":"SRT"}"#,
        );
        assert_eq!(status, 201);
        assert_eq!(value["id"], 2);
        assert_eq!(value["source"]["url"], "");
        assert_eq!(value["source"]["config"], json!({}));

        let (status, value) = route(&mut state, "GET", "/api/sources", "");
        assert_eq!(status, 200);
        assert_eq!(value["sources"].as_array().unwrap().len(), 2);
        assert_eq!(value["sources"][1]["kind"], "SRT");

        let (status, value) = route(
            &mut state,
            "PUT",
            "/api/sources/1",
            r#"{"kind":"ndi","url":"ndi://studio","config":{"audio":true}}"#,
        );
        assert_eq!(status, 200);
        assert_eq!(value["source"]["name"], "Studio Cam");
        assert_eq!(value["source"]["kind"], "NDI");
        assert_eq!(value["source"]["url"], "ndi://studio");
        assert_eq!(value["source"]["config"]["audio"], true);

        let (status, _) = route(&mut state, "PUT", "/api/sources/1", r#"{"kind":"VHS"}"#);
        assert_eq!(status, 400);
        assert_eq!(state.sources.get(1).unwrap().kind, "NDI");
        let (status, _) = route(&mut state, "PUT", "/api/sources/999", r#"{"name":"X"}"#);
        assert_eq!(status, 404);

        let (status, value) = route(&mut state, "DELETE", "/api/sources/2", "");
        assert_eq!(status, 200);
        assert_eq!(value["removed"]["name"], "Feed");
        let (status, _) = route(&mut state, "DELETE", "/api/sources/2", "");
        assert_eq!(status, 404);
        let (status, _) = route(&mut state, "DELETE", "/api/sources/abc", "");
        assert_eq!(status, 400);
        let (status, _) = route(&mut state, "GET", "/api/sources", "");
        assert_eq!(status, 200);
        assert_eq!(state.sources.len(), 1);

        // Programs
        let (status, value) = route(&mut state, "GET", "/api/programs", "");
        assert_eq!(status, 200);
        assert_eq!(value["programs"].as_array().unwrap().len(), 0);

        for bad in [
            "{}",
            r#"{"name":" "}"#,
            r#"{"name":"P","description":5}"#,
            r#"{"name":"P","renditions":"1080p"}"#,
        ] {
            let (status, value) = route(&mut state, "POST", "/api/programs", bad);
            assert_eq!(status, 400, "bad program body {bad:?}");
            assert!(value["error"].is_string());
        }
        assert!(state.programs.is_empty());

        let (status, value) = route(
            &mut state,
            "POST",
            "/api/programs",
            r#"{"name":" News ","description":"Evening","renditions":["1080p","720p"]}"#,
        );
        assert_eq!(status, 201);
        assert_eq!(value["id"], 1);
        assert_eq!(value["program"]["name"], "News");
        assert_eq!(value["program"]["description"], "Evening");
        assert_eq!(value["program"]["renditions"], json!(["1080p", "720p"]));

        let (status, value) = route(&mut state, "POST", "/api/programs", r#"{"name":"Sparse"}"#);
        assert_eq!(status, 201);
        assert_eq!(value["program"]["description"], "");
        assert_eq!(value["program"]["renditions"], json!([]));

        let (status, value) = route(
            &mut state,
            "PUT",
            "/api/programs/1",
            r#"{"description":"Late bulletin","renditions":["1080p"]}"#,
        );
        assert_eq!(status, 200);
        assert_eq!(value["program"]["name"], "News");
        assert_eq!(value["program"]["description"], "Late bulletin");
        assert_eq!(value["program"]["renditions"], json!(["1080p"]));
        let (status, _) = route(&mut state, "PUT", "/api/programs/1", r#"{"name":""}"#);
        assert_eq!(status, 400);
        assert_eq!(state.programs.get(1).unwrap().name, "News");
        let (status, _) = route(&mut state, "PUT", "/api/programs/99", r#"{"name":"X"}"#);
        assert_eq!(status, 404);

        let (status, value) = route(&mut state, "DELETE", "/api/programs/2", "");
        assert_eq!(status, 200);
        assert_eq!(value["removed"]["name"], "Sparse");
        let (status, _) = route(&mut state, "DELETE", "/api/programs/2", "");
        assert_eq!(status, 404);
        let (status, _) = route(&mut state, "POST", "/api/sources", "");
        assert_eq!(status, 400);
        assert_eq!(route(&mut state, "DELETE", "/api/sources", "").0, 405);
        assert_eq!(route(&mut state, "GET", "/api/sources/1", "").0, 405);
    }

    #[test]
    fn assets_route_uploads_lists_and_deletes_files() {
        let mut state = AppState::new();
        let name = format!("ocstream-test-{}.txt", std::process::id());
        let path = store::assets_dir().join(&name);
        let _ = std::fs::remove_file(&path);

        let (status, value) = route(&mut state, "GET", "/api/assets", "");
        assert_eq!(status, 200);
        assert!(value["assets"].is_array());

        for bad in [
            "",
            "{}",
            r#"{"name":"a.txt"}"#,
            r#"{"name":"../escape.txt","content_base64":"aGk="}"#,
            r#"{"name":"bad name.txt","content_base64":"aGk="}"#,
            r#"{"name":"x.txt","content_base64":"****"}"#,
            r#"{"name":"x.txt","content_base64":"A"}"#,
        ] {
            let (status, value) = route(&mut state, "POST", "/api/assets", bad);
            assert_eq!(status, 400, "bad asset body {bad:?}");
            assert!(value["error"].is_string());
        }
        assert!(!path.exists());

        let (status, value) = route(
            &mut state,
            "POST",
            "/api/assets",
            &format!(r#"{{"name":"{name}","content_base64":"aGVsbG8gd29ybGQ="}}"#),
        );
        assert_eq!(status, 201);
        assert_eq!(value["ok"], true);
        assert_eq!(value["asset"]["name"], name);
        assert_eq!(value["asset"]["size"], 11);
        assert_eq!(std::fs::read(&path).unwrap(), b"hello world");

        let (status, value) = route(&mut state, "GET", "/api/assets", "");
        assert_eq!(status, 200);
        let listed = value["assets"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["name"] == name.as_str())
            .expect("uploaded asset is listed");
        assert_eq!(listed["size"], 11);

        // Decoded payload over the 5 MiB limit is rejected with 413.
        let oversized_len = store::ASSET_MAX_BYTES + 1;
        let b64 = "A".repeat(oversized_len / 3 * 4);
        let oversized = format!(r#"{{"name":"too-big.bin","content_base64":"{b64}"}}"#);
        assert!(oversized.len() < MAX_BODY_BYTES);
        let (status, value) = route(&mut state, "POST", "/api/assets", &oversized);
        assert_eq!(status, 413);
        assert!(value["error"].as_str().unwrap().contains("maximum"));

        let (status, _) = route(&mut state, "DELETE", &format!("/api/assets/{name}"), "");
        assert_eq!(status, 200);
        assert!(!path.exists());
        let (status, _) = route(&mut state, "DELETE", &format!("/api/assets/{name}"), "");
        assert_eq!(status, 404);
        let (status, _) = route(&mut state, "DELETE", "/api/assets/bad%20name", "");
        assert_eq!(status, 400);
        assert_eq!(route(&mut state, "PUT", "/api/assets", "").0, 405);
    }

    #[test]
    fn channel_metadata_create_update_and_validation() {
        let mut state = AppState::new();

        let (status, value) = route(
            &mut state,
            "POST",
            "/api/channels",
            r#"{"name":"Studio A","source":"sdi://1","description":"Main studio","program":"News","video_stream":"v1","audio_stream":"a1","captioning":true,"package":"default","outputs":"primary"}"#,
        );
        assert_eq!(status, 201);
        assert_eq!(value["channel"]["description"], "Main studio");
        assert_eq!(value["channel"]["program"], "News");
        assert_eq!(value["channel"]["video_stream"], "v1");
        assert_eq!(value["channel"]["audio_stream"], "a1");
        assert_eq!(value["channel"]["captioning"], true);
        assert_eq!(value["channel"]["package"], "default");
        assert_eq!(value["channel"]["outputs"], "primary");

        let (status, value) = route(
            &mut state,
            "POST",
            "/api/channels",
            r#"{"name":"Studio B","source":"sdi://2"}"#,
        );
        assert_eq!(status, 201);
        assert_eq!(value["channel"]["description"], "");
        assert_eq!(value["channel"]["program"], "");
        assert_eq!(value["channel"]["video_stream"], "");
        assert_eq!(value["channel"]["audio_stream"], "");
        assert_eq!(value["channel"]["captioning"], false);

        for bad in [
            r#"{"name":"X","source":"sdi://3","description":5}"#,
            r#"{"name":"X","source":"sdi://3","program":true}"#,
            r#"{"name":"X","source":"sdi://3","video_stream":[]}"#,
            r#"{"name":"X","source":"sdi://3","audio_stream":{}}"#,
            r#"{"name":"X","source":"sdi://3","captioning":"yes"}"#,
        ] {
            let (status, value) = route(&mut state, "POST", "/api/channels", bad);
            assert_eq!(status, 400, "bad channel body {bad:?}");
            assert!(value["error"].is_string());
        }
        assert_eq!(state.channels.list().len(), 2);

        let (status, value) = route(
            &mut state,
            "PUT",
            "/api/channels/1",
            r#"{"description":"Updated","program":"Evening","video_stream":"v2","audio_stream":"a2","captioning":false}"#,
        );
        assert_eq!(status, 200);
        assert_eq!(value["channel"]["name"], "Studio A");
        assert_eq!(value["channel"]["source"], "sdi://1");
        assert_eq!(value["channel"]["description"], "Updated");
        assert_eq!(value["channel"]["program"], "Evening");
        assert_eq!(value["channel"]["video_stream"], "v2");
        assert_eq!(value["channel"]["audio_stream"], "a2");
        assert_eq!(value["channel"]["captioning"], false);

        let (status, _) = route(&mut state, "PUT", "/api/channels/1", r#"{"name":"  "}"#);
        assert_eq!(status, 400);
        assert_eq!(state.channels.get(1).unwrap().name, "Studio A");
        let (status, _) = route(&mut state, "PUT", "/api/channels/1", r#"{"captioning":1}"#);
        assert_eq!(status, 400);
        let (status, _) = route(&mut state, "PUT", "/api/channels/99", r#"{"name":"X"}"#);
        assert_eq!(status, 404);
        let (status, _) = route(&mut state, "PUT", "/api/channels/abc", r#"{"name":"X"}"#);
        assert_eq!(status, 400);
        assert_eq!(
            route(&mut state, "DELETE", "/api/channels/1/start", "").0,
            405
        );
    }

    #[test]
    fn schedules_routes_validate_channel_and_crud() {
        let mut state = AppState::new();
        let (status, _) = route(
            &mut state,
            "POST",
            "/api/channels",
            r#"{"name":"Studio A","source":"sdi://1"}"#,
        );
        assert_eq!(status, 201);

        let (status, value) = route(&mut state, "GET", "/api/schedules", "");
        assert_eq!(status, 200);
        assert_eq!(value["schedules"].as_array().unwrap().len(), 0);

        for bad in [
            "{}",
            r#"{"channel_id":1}"#,
            r#"{"start_ms":1700000000000}"#,
            r#"{"channel_id":0,"start_ms":1}"#,
            r#"{"channel_id":"x","start_ms":1}"#,
            r#"{"channel_id":1,"start_ms":-5}"#,
            r#"{"channel_id":1,"start_ms":"soon"}"#,
            r#"{"channel_id":1,"start_ms":1,"note":5}"#,
        ] {
            let (status, value) = route(&mut state, "POST", "/api/schedules", bad);
            assert_eq!(status, 400, "bad schedule body {bad:?}");
            assert!(value["error"].is_string());
        }
        let (status, value) = route(
            &mut state,
            "POST",
            "/api/schedules",
            r#"{"channel_id":99,"start_ms":1700000000000}"#,
        );
        assert_eq!(status, 404);
        assert!(value["error"].as_str().unwrap().contains("channel 99"));

        let (status, value) = route(
            &mut state,
            "POST",
            "/api/schedules",
            r#"{"channel_id":1,"start_ms":1700000000000,"note":" Morning show "}"#,
        );
        assert_eq!(status, 201);
        assert_eq!(value["id"], 1);
        assert_eq!(value["schedule"]["id"], 1);
        assert_eq!(value["schedule"]["channel_id"], 1);
        assert_eq!(value["schedule"]["start_ms"], 1_700_000_000_000i64);
        assert_eq!(value["schedule"]["note"], "Morning show");

        let (status, value) = route(
            &mut state,
            "POST",
            "/api/schedules",
            r#"{"channel_id":1,"start_ms":1700003600000}"#,
        );
        assert_eq!(status, 201);
        assert_eq!(value["id"], 2);
        assert!(value["schedule"]["note"].is_null());

        let (status, value) = route(&mut state, "GET", "/api/schedules", "");
        assert_eq!(status, 200);
        assert_eq!(value["schedules"].as_array().unwrap().len(), 2);
        assert_eq!(value["schedules"][0]["note"], "Morning show");

        let (status, value) = route(&mut state, "DELETE", "/api/schedules/1", "");
        assert_eq!(status, 200);
        assert_eq!(value["removed"]["id"], 1);
        let (status, _) = route(&mut state, "DELETE", "/api/schedules/1", "");
        assert_eq!(status, 404);
        let (status, _) = route(&mut state, "DELETE", "/api/schedules/abc", "");
        assert_eq!(status, 400);
        assert_eq!(state.schedules.len(), 1);
        assert_eq!(route(&mut state, "PUT", "/api/schedules/1", "").0, 405);
    }

    #[test]
    fn settings_and_outputs_updates_validate_and_persist() {
        let mut state = AppState::new();

        let (status, value) = route(&mut state, "GET", "/api/settings", "");
        assert_eq!(status, 200);
        let settings = &value["settings"];
        for section in store::SETTINGS_SECTIONS {
            assert!(settings[section].is_object(), "missing section {section}");
        }
        assert_eq!(settings["network"]["ws_port"], 8083);
        assert_eq!(settings["network"]["rest_port"], 18000);
        assert_eq!(settings["network"]["interface"], "loopback");
        assert_eq!(settings["thumbnails"]["width"], 320);
        assert_eq!(settings["notifications"]["email_enabled"], false);
        assert_eq!(settings["advanced"]["log_level"], "info");

        // Partial merge at field depth; untouched fields and sections survive.
        let (status, value) = route(
            &mut state,
            "POST",
            "/api/settings",
            r#"{"network":{"ws_port":9001},"thumbnails":{"width":640}}"#,
        );
        assert_eq!(status, 200);
        assert_eq!(value["settings"]["network"]["ws_port"], 9001);
        assert_eq!(value["settings"]["network"]["rest_port"], 18000);
        assert_eq!(value["settings"]["thumbnails"]["width"], 640);
        assert_eq!(value["settings"]["thumbnails"]["height"], 180);
        assert_eq!(state.settings["network"]["ws_port"], 9001);

        // Wrapped patch shape works too.
        let (status, value) = route(
            &mut state,
            "POST",
            "/api/settings",
            r#"{"settings":{"notifications":{"email_enabled":true,"email":"ops@example.test"}}}"#,
        );
        assert_eq!(status, 200);
        assert_eq!(value["settings"]["notifications"]["email_enabled"], true);
        assert_eq!(
            value["settings"]["notifications"]["email"],
            "ops@example.test"
        );
        assert_eq!(value["settings"]["network"]["ws_port"], 9001);

        for bad in [
            "",
            "[]",
            r#"{"bogus":{}}"#,
            r#"{"network":{"ws_port":0}}"#,
            r#"{"network":{"ws_port":70000}}"#,
            r#"{"network":{"interface":"public"}}"#,
            r#"{"network":{"unknown":1}}"#,
            r#"{"notifications":{"email":"not-an-email"}}"#,
            r#"{"notifications":{"email_enabled":true,"email":""}}"#,
            r#"{"thumbnails":{"width":2}}"#,
            r#"{"thumbnails":{"interval":0}}"#,
            r#"{"social_accounts":{"accounts":[{"provider":"x"}]}}"#,
            r#"{"audio_descriptions":{"descriptions":[{"name":"","descriptor":"d"}]}}"#,
            r#"{"advanced":{"log_level":"trace"}}"#,
        ] {
            let (status, value) = route(&mut state, "POST", "/api/settings", bad);
            assert_eq!(status, 400, "bad settings body {bad:?}");
            assert!(value["error"].is_string());
        }
        assert_eq!(state.settings["network"]["ws_port"], 9001);
        assert_eq!(state.settings["notifications"]["email_enabled"], true);

        // Complete valid settings document with list entries.
        let (status, _) = route(
            &mut state,
            "POST",
            "/api/settings",
            r#"{"external_resources":{"resources":[{"name":"Lower thirds","location":"asset://lower-thirds"}]},"social_accounts":{"accounts":[{"provider":"studio","account":"ocstream"}]},"audio_descriptions":{"descriptions":[{"name":"English AD","descriptor":"main"}]},"advanced":{"log_level":"debug","debug":true}}"#,
        );
        assert_eq!(status, 200);
        assert_eq!(
            state.settings["external_resources"]["resources"][0]["name"],
            "Lower thirds"
        );
        assert_eq!(
            state.settings["social_accounts"]["accounts"][0]["provider"],
            "studio"
        );
        assert_eq!(
            state.settings["audio_descriptions"]["descriptions"][0]["descriptor"],
            "main"
        );
        assert_eq!(state.settings["advanced"]["log_level"], "debug");
        assert_eq!(route(&mut state, "DELETE", "/api/settings", "").0, 405);

        // Outputs config: PUT and POST both replace state after validation.
        let mut updated = default_outputs_value();
        updated["endpoint"] = json!("https://s3.example.test:9443");
        updated["bucket"] = json!("broadcast-output");
        updated["access_key"] = json!("access");
        updated["secret_key"] = json!("secret");
        updated["mode"] = json!("deploy");
        let (status, value) = route(
            &mut state,
            "PUT",
            "/api/outputs/config",
            &serde_json::to_string(&updated).unwrap(),
        );
        assert_eq!(status, 200);
        assert_eq!(value["ok"], true);
        assert_eq!(value["outputs"]["bucket"], "broadcast-output");
        assert_eq!(value["outputs"]["mode"], "deploy");
        assert_eq!(state.outputs.bucket, "broadcast-output");
        let (_, value) = route(&mut state, "GET", "/api/outputs/config", "");
        assert_eq!(value["outputs"]["endpoint"], "https://s3.example.test:9443");

        // Wrapped body and POST alias are accepted.
        let mut wrapped = default_outputs_value();
        wrapped["bucket"] = json!("wrapped-bucket");
        let (status, value) = route(
            &mut state,
            "POST",
            "/api/outputs/config",
            &format!(
                r#"{{"outputs":{}}}"#,
                serde_json::to_string(&wrapped).unwrap()
            ),
        );
        assert_eq!(status, 200);
        assert_eq!(value["outputs"]["bucket"], "wrapped-bucket");

        // Invalid updates are rejected and leave the stored configuration intact.
        let mut bad = default_outputs_value();
        bad["endpoint"] = json!("ftp://example.test");
        let (status, value) = route(
            &mut state,
            "PUT",
            "/api/outputs/config",
            &serde_json::to_string(&bad).unwrap(),
        );
        assert_eq!(status, 400);
        assert!(value["error"].as_str().unwrap().contains("endpoint"));
        assert_eq!(state.outputs.bucket, "wrapped-bucket");
        let (status, _) = route(&mut state, "PUT", "/api/outputs/config", "{}");
        assert_eq!(status, 400);
        assert_eq!(
            route(&mut state, "DELETE", "/api/outputs/config", "").0,
            405
        );
    }

    #[test]
    fn config_import_applies_atomically_and_validates() {
        let mut state = AppState::new();
        route(
            &mut state,
            "POST",
            "/api/channels",
            r#"{"name":"Studio A","source":"sdi://1"}"#,
        );
        assert_eq!(state.channels.list().len(), 1);

        let mut outputs = default_outputs_value();
        outputs["bucket"] = json!("imported-bucket");
        outputs["mode"] = json!("deploy");
        let import = json!({
            "format": "opencapture-stream/configuration@1",
            "channels": [],
            "outputs": outputs,
            "settings": {
                "network": {"rest_port": 18001},
                "thumbnails": {"height": 240}
            },
            "sources": [
                {"name": "Camera 1", "kind": "SDI", "url": "sdi://1", "config": {"input": 1}},
                {"id": 42, "name": "Stream 1", "kind": "rtmp"}
            ],
            "programs": [
                {"name": "News", "description": "Evening", "renditions": ["1080p", {"name": "low"}]}
            ],
            "schedules": [
                {"channel_id": 1, "start_ms": 1_700_000_000_000i64, "note": "Opening"},
                {"channel_id": "1", "start_ms": 1_700_000_600_000i64}
            ]
        });
        let (status, value) = route(
            &mut state,
            "POST",
            "/api/config/import",
            &serde_json::to_string(&import).unwrap(),
        );
        assert_eq!(status, 200, "import response: {value}");
        assert_eq!(value["ok"], true);
        let applied = value["applied"].as_array().unwrap();
        for section in ["outputs", "settings", "sources", "programs", "schedules"] {
            assert!(
                applied.iter().any(|item| item == section),
                "missing {section}"
            );
        }
        assert_eq!(value["counts"]["sources"], 2);
        assert_eq!(value["counts"]["programs"], 1);
        assert_eq!(value["counts"]["schedules"], 2);

        assert_eq!(state.outputs.bucket, "imported-bucket");
        assert_eq!(state.outputs.mode, as_deploy_mode());
        assert_eq!(state.settings["network"]["rest_port"], 18001);
        assert_eq!(state.settings["network"]["ws_port"], 8083);
        assert_eq!(state.settings["thumbnails"]["height"], 240);
        assert_eq!(state.settings["thumbnails"]["width"], 320);

        let (_, value) = route(&mut state, "GET", "/api/sources", "");
        let sources = value["sources"].as_array().unwrap();
        assert_eq!(sources.len(), 2);
        assert_eq!(sources[0]["id"], 1);
        assert_eq!(sources[0]["name"], "Camera 1");
        assert_eq!(sources[0]["config"]["input"], 1);
        assert_eq!(sources[1]["id"], 2);
        assert_eq!(sources[1]["kind"], "RTMP");
        assert_eq!(sources[1]["url"], "");

        let (_, value) = route(&mut state, "GET", "/api/programs", "");
        assert_eq!(value["programs"].as_array().unwrap().len(), 1);
        assert_eq!(value["programs"][0]["name"], "News");
        assert_eq!(value["programs"][0]["renditions"][1]["name"], "low");

        let (_, value) = route(&mut state, "GET", "/api/schedules", "");
        let schedules = value["schedules"].as_array().unwrap();
        assert_eq!(schedules.len(), 2);
        assert_eq!(schedules[0]["id"], 1);
        assert_eq!(schedules[0]["channel_id"], 1);
        assert_eq!(schedules[0]["note"], "Opening");
        assert_eq!(schedules[1]["id"], 2);
        assert!(schedules[1]["note"].is_null());

        // A new schedule after import gets the next monotonic id.
        let (status, value) = route(
            &mut state,
            "POST",
            "/api/schedules",
            r#"{"channel_id":1,"start_ms":1700001200000}"#,
        );
        assert_eq!(status, 201);
        assert_eq!(value["id"], 3);

        // Invalid outputs reject the whole import and leave all sections untouched.
        let mut bad_outputs = default_outputs_value();
        bad_outputs["endpoint"] = json!("ftp://bad");
        let bad_import = json!({
            "outputs": bad_outputs,
            "settings": {"network": {"ws_port": 9999}},
            "sources": [{"name": "Should Not Apply", "kind": "SDI"}],
            "programs": [],
            "schedules": []
        });
        let (status, value) = route(
            &mut state,
            "POST",
            "/api/config/import",
            &serde_json::to_string(&bad_import).unwrap(),
        );
        assert_eq!(status, 400);
        assert!(value["error"].as_str().unwrap().contains("outputs"));
        assert_eq!(state.sources.len(), 2);
        assert_eq!(state.programs.len(), 1);
        assert_eq!(state.schedules.len(), 3);
        assert_eq!(state.settings["network"]["ws_port"], 8083);
        assert_eq!(state.outputs.bucket, "imported-bucket");

        // Invalid sources or schedules also leave state unchanged.
        let bad_sources = json!({
            "sources": [{"name": "Good", "kind": "SDI"}, {"name": "Bad", "kind": "VHS"}],
            "settings": {"network": {"ws_port": 9999}}
        });
        let (status, value) = route(
            &mut state,
            "POST",
            "/api/config/import",
            &serde_json::to_string(&bad_sources).unwrap(),
        );
        assert_eq!(status, 400);
        assert!(value["error"].as_str().unwrap().contains("sources[1]"));
        assert_eq!(state.sources.len(), 2);
        assert_eq!(state.settings["network"]["ws_port"], 8083);

        let bad_schedule = json!({"schedules": [{"channel_id": 99, "start_ms": 5}]});
        let (status, _) = route(
            &mut state,
            "POST",
            "/api/config/import",
            &serde_json::to_string(&bad_schedule).unwrap(),
        );
        assert_eq!(status, 400);
        assert_eq!(state.schedules.len(), 3);

        for bad in ["", "[]", "{}", r#"{"sources": {}}"#, r#"{"settings": []}"#] {
            let (status, _) = route(&mut state, "POST", "/api/config/import", bad);
            assert_eq!(status, 400, "bad import body {bad:?}");
        }
        assert_eq!(route(&mut state, "GET", "/api/config/import", "").0, 405);
    }

    fn as_deploy_mode() -> crate::outputs::OutputMode {
        crate::outputs::OutputMode::Deploy
    }
}
