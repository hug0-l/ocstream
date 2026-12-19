//! Outbound event webhook subscriptions and signed, retried delivery (M2 P1).
//!
//! A [`WebhookStore`] holds the persisted subscriptions (name, `http://` or
//! `https://` URL, per-webhook signing secret, event filter, enabled flag,
//! created/updated timestamps and delivery statistics) plus a bounded
//! in-memory delivery log. It is cheap to clone: every clone shares the same
//! `Arc<Mutex<..>>` state, so the live publisher watchdog and the HTTP layer
//! observe the same subscriptions and statistics.
//!
//! ## Delivery semantics
//!
//! - Events are emitted as a JSON envelope
//!   `{"id","type","timestamp","timestamp_ms","data"}` (`id` is unique per
//!   event, `timestamp` is RFC 3339 UTC).
//! - Every request carries `X-OCStream-Signature: sha256=<hex>` where the
//!   digest is `HMAC-SHA256(secret, raw_request_body)` (pure-std
//!   [`crate::sigv4::hmac_sha256`]), `X-OCStream-Event`,
//!   `X-OCStream-Timestamp` (envelope `timestamp_ms`) and
//!   `X-OCStream-Delivery` (delivery attempt id).
//! - `http://` uses the built-in `TcpStream` HTTP/1.1 client; `https://` uses
//!   `rustls` with the same trust logic as S3 push
//!   ([`crate::s3push::build_tls_client_config`]: platform roots plus the
//!   optional `OCSTREAM_TLS_CA_FILE` PEM bundle, hostname verification always
//!   on, no plaintext fallback).
//! - Each delivery is queued to a bounded per-store queue (capacity
//!   [`MAX_QUEUE`]; overflow is recorded as `dropped` instead of blocking the
//!   caller) and sent by one background worker thread. No mutex is held while
//!   performing network I/O, so emitting an event never blocks the HTTP
//!   request or live publisher beyond a short in-memory enqueue.
//! - Timeouts: [`DELIVERY_TIMEOUT`] (5 s) applies to connect, read and write
//!   of each attempt. Request bodies are bounded by [`MAX_ENVELOPE_BYTES`],
//!   responses are read up to [`MAX_RESPONSE_BYTES`].
//! - Retries: at most [`MAX_ATTEMPTS`] (3) attempts with bounded backoff
//!   ([`RETRY_BACKOFF_MS`] = 200 ms then 500 ms) for transport errors
//!   (connect/DNS/TLS/timeout/protocol) and HTTP `5xx` or `429`. Other `4xx`
//!   and `3xx` responses are final failures after one attempt. Redirects are
//!   never followed.
//! - The delivery log keeps the newest [`MAX_LOG_ENTRIES`] (200) entries in
//!   memory (not persisted; restart clears it). Subscription delivery
//!   statistics are part of the persisted state document and are written on
//!   the next successful state save.

use std::collections::VecDeque;
use std::fmt;
use std::io::{self, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use chrono::{DateTime, SecondsFormat, Utc};
use rustls::pki_types::ServerName;
use rustls::{ClientConfig, ClientConnection, StreamOwned};
use serde_json::{json, Value};

use crate::live_publish::PublishEvent;
use crate::s3push;

/// Signature header carrying `sha256=<lowercase hex HMAC-SHA256>`.
pub const SIGNATURE_HEADER: &str = "X-OCStream-Signature";
/// Header carrying the event type.
pub const EVENT_HEADER: &str = "X-OCStream-Event";
/// Header carrying the unique delivery id.
pub const DELIVERY_HEADER: &str = "X-OCStream-Delivery";
/// Header carrying the envelope `timestamp_ms` value.
pub const TIMESTAMP_HEADER: &str = "X-OCStream-Timestamp";

/// Envelope type used by `POST /api/webhooks/{id}/test`.
pub const TEST_EVENT: &str = "webhook.test";

pub const EVENT_PACKAGE_MATERIALIZATION_COMPLETED: &str = "package.materialization.completed";
pub const EVENT_PACKAGE_MATERIALIZATION_FAILED: &str = "package.materialization.failed";
pub const EVENT_LIVE_PUBLISH_STARTED: &str = "live.publish.started";
pub const EVENT_LIVE_PUBLISH_COMPLETED: &str = "live.publish.completed";
pub const EVENT_LIVE_PUBLISH_FAILED: &str = "live.publish.failed";
pub const EVENT_LIVE_PUBLISH_STOPPED: &str = "live.publish.stopped";
pub const EVENT_CHANNEL_CREATED: &str = "channel.created";
pub const EVENT_CHANNEL_STARTED: &str = "channel.started";
pub const EVENT_CHANNEL_STOPPED: &str = "channel.stopped";

/// Event types that can be selected in a subscription filter. `"*"` selects
/// every event, including future ones.
pub const KNOWN_EVENTS: [&str; 9] = [
    EVENT_PACKAGE_MATERIALIZATION_COMPLETED,
    EVENT_PACKAGE_MATERIALIZATION_FAILED,
    EVENT_LIVE_PUBLISH_STARTED,
    EVENT_LIVE_PUBLISH_COMPLETED,
    EVENT_LIVE_PUBLISH_FAILED,
    EVENT_LIVE_PUBLISH_STOPPED,
    EVENT_CHANNEL_CREATED,
    EVENT_CHANNEL_STARTED,
    EVENT_CHANNEL_STOPPED,
];

/// Maximum delivery attempts per queued event (initial try + 2 retries).
pub const MAX_ATTEMPTS: u32 = 3;
/// Bounded backoff delays between attempts (200 ms before attempt 2, 500 ms
/// before attempt 3).
pub const RETRY_BACKOFF_MS: [u64; 2] = [200, 500];
/// Per-attempt connect/read/write timeout.
pub const DELIVERY_TIMEOUT: Duration = Duration::from_secs(5);
/// Maximum response bytes read (and discarded) from a webhook endpoint.
pub const MAX_RESPONSE_BYTES: usize = 16 * 1024;
/// Maximum serialized envelope size accepted for a delivery.
pub const MAX_ENVELOPE_BYTES: usize = 64 * 1024;
/// Maximum retained delivery log entries (in memory, newest first).
pub const MAX_LOG_ENTRIES: usize = 200;
/// Maximum queued deliveries waiting for the background worker.
pub const MAX_QUEUE: usize = 256;
/// Maximum accepted webhook URL length.
pub const MAX_URL_LEN: usize = 2048;
/// Maximum accepted subscription name length (characters).
pub const MAX_NAME_LEN: usize = 120;
/// Signing secret length bounds (characters).
pub const MIN_SECRET_LEN: usize = 8;
pub const MAX_SECRET_LEN: usize = 256;
/// Default number of deliveries returned by the deliveries API.
pub const DEFAULT_DELIVERY_LIMIT: usize = 50;

static ID_COUNTER: AtomicU64 = AtomicU64::new(0);

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

fn unique_id(prefix: &str) -> String {
    let counter = ID_COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or(0);
    let seed = format!("{prefix}:{}:{nanos}:{counter}", std::process::id());
    let digest = crate::sigv4::sha256(seed.as_bytes());
    format!("{prefix}_{}", &crate::sigv4::hex_encode(&digest)[..20])
}

/// RFC 3339 UTC timestamp with millisecond precision (`2026-12-19T12:00:00.000Z`).
pub fn format_rfc3339_ms(epoch_ms: u64) -> String {
    let millis = i64::try_from(epoch_ms).unwrap_or(i64::MAX);
    match DateTime::<Utc>::from_timestamp_millis(millis) {
        Some(dt) => dt.to_rfc3339_opts(SecondsFormat::Millis, true),
        None => format!("{epoch_ms}"),
    }
}

/// Compute the `X-OCStream-Signature` header value for `body` under `secret`.
pub fn signature_header(secret: &str, body: &[u8]) -> String {
    let mac = crate::sigv4::hmac_sha256(secret.as_bytes(), body);
    format!("sha256={}", crate::sigv4::hex_encode(&mac))
}

/* ------------------------------------------------------------------------- */
/* Validation                                                                */
/* ------------------------------------------------------------------------- */

fn validate_name(raw: &str) -> Result<String, String> {
    let name = raw.trim();
    if name.is_empty() {
        return Err("field 'name' is required and must not be empty".into());
    }
    if name.chars().count() > MAX_NAME_LEN {
        return Err(format!(
            "field 'name' must be at most {MAX_NAME_LEN} characters"
        ));
    }
    if name.chars().any(|ch| ch.is_control()) {
        return Err("field 'name' must not contain control characters".into());
    }
    Ok(name.to_string())
}

fn validate_secret(raw: &str) -> Result<String, String> {
    if raw.chars().any(|ch| ch.is_control()) {
        return Err("field 'secret' must not contain control characters".into());
    }
    let count = raw.chars().count();
    if count < MIN_SECRET_LEN || count > MAX_SECRET_LEN {
        return Err(format!(
            "field 'secret' must be {MIN_SECRET_LEN}..={MAX_SECRET_LEN} characters"
        ));
    }
    Ok(raw.to_string())
}

fn validate_events(raw: &[String]) -> Result<Vec<String>, String> {
    if raw.is_empty() {
        return Err("field 'events' must contain at least one event type or '*'".into());
    }
    if raw.len() > 64 {
        return Err("field 'events' must contain at most 64 entries".into());
    }
    let mut out: Vec<String> = Vec::new();
    for item in raw {
        let event = item.trim();
        if event != "*" && !KNOWN_EVENTS.contains(&event) {
            return Err(format!(
                "unknown webhook event '{event}'; allowed: \"*\" or one of {}",
                KNOWN_EVENTS.join(", ")
            ));
        }
        if event == "*" {
            return Ok(vec!["*".to_string()]);
        }
        if !out.iter().any(|existing| existing == event) {
            out.push(event.to_string());
        }
    }
    Ok(out)
}

/// Parsed and validated webhook destination URL.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedWebhookUrl {
    scheme: &'static str,
    /// Lowercase `host[:port]` used for the HTTP `Host` header and TLS errors.
    authority: String,
    /// `host:port` passed to DNS/TCP connect.
    connect_addr: String,
    /// Host name without brackets or port, used for TLS SNI/hostname checks.
    tls_host: String,
    /// Origin-form request target (`/path?query`).
    request_target: String,
}

fn validate_webhook_url(raw: &str) -> Result<ParsedWebhookUrl, String> {
    let text = raw.trim();
    if text.is_empty() {
        return Err("field 'url' is required".into());
    }
    if text.len() > MAX_URL_LEN {
        return Err(format!("field 'url' must be at most {MAX_URL_LEN} characters"));
    }
    if !text.is_ascii() {
        return Err("field 'url' must contain printable ASCII characters only".into());
    }
    if text.chars().any(|ch| ch.is_whitespace() || ch.is_control()) {
        return Err("field 'url' must not contain whitespace or control characters".into());
    }
    if text.contains('\\') {
        return Err("field 'url' must not contain '\\'".into());
    }
    let (scheme, rest, default_port) = if let Some(rest) = text.strip_prefix("http://") {
        ("http", rest, 80u16)
    } else if let Some(rest) = text.strip_prefix("https://") {
        ("https", rest, 443u16)
    } else {
        return Err("field 'url' must start with lowercase http:// or https://".into());
    };
    if rest.is_empty() {
        return Err("field 'url' must include a host".into());
    }
    if rest.contains('#') {
        return Err("field 'url' must not contain a fragment ('#')".into());
    }
    // Authority ends at the first '/', '?' or end of string.
    let authority_end = rest.find(['/', '?']).unwrap_or(rest.len());
    let authority_raw = &rest[..authority_end];
    let tail = &rest[authority_end..];
    if authority_raw.is_empty() || authority_raw.starts_with(':') {
        return Err("field 'url' must include a host".into());
    }
    if authority_raw.contains('@') {
        return Err("credentials/userinfo in webhook URLs are not supported".into());
    }
    let (host, port_text, connect_suffix) = if authority_raw.starts_with('[') {
        let close = authority_raw
            .find(']')
            .ok_or_else(|| "field 'url' has an invalid IPv6 authority".to_string())?;
        let host = &authority_raw[1..close];
        let after = &authority_raw[close + 1..];
        let port_text = if after.is_empty() {
            None
        } else if let Some(port) = after.strip_prefix(':') {
            Some(port)
        } else {
            return Err("field 'url' has an invalid IPv6 authority".into());
        };
        (host, port_text, format!("[{host}]"))
    } else if let Some((host, port)) = authority_raw.rsplit_once(':') {
        if host.is_empty() || port.is_empty() {
            return Err("field 'url' has an empty port".into());
        }
        (host, Some(port), host.to_string())
    } else {
        (authority_raw, None, authority_raw.to_string())
    };
    if host.is_empty() {
        return Err("field 'url' must include a host".into());
    }
    let port: u16 = match port_text {
        Some(port_text) => {
            if !port_text.chars().all(|ch| ch.is_ascii_digit()) {
                return Err("field 'url' port must be an integer in 1..=65535".into());
            }
            let parsed: u32 = port_text
                .parse()
                .map_err(|_| "field 'url' port must be an integer in 1..=65535".to_string())?;
            if !(1..=65_535).contains(&parsed) {
                return Err("field 'url' port must be an integer in 1..=65535".into());
            }
            parsed as u16
        }
        None => default_port,
    };
    let connect_addr = if authority_raw.starts_with('[') {
        format!("{connect_suffix}:{port}")
    } else {
        format!("{connect_suffix}:{port}")
    };
    let request_target = if tail.is_empty() {
        "/".to_string()
    } else if tail.starts_with('?') {
        format!("/{tail}")
    } else {
        tail.to_string()
    };
    if request_target.len() > MAX_URL_LEN {
        return Err(format!("field 'url' must be at most {MAX_URL_LEN} characters"));
    }
    Ok(ParsedWebhookUrl {
        scheme,
        authority: authority_raw.to_ascii_lowercase(),
        connect_addr,
        tls_host: host.to_string(),
        request_target,
    })
}

/* ------------------------------------------------------------------------- */
/* Store model                                                               */
/* ------------------------------------------------------------------------- */

/// Delivery statistics persisted with each subscription.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WebhookStats {
    /// Total HTTP attempts made (including retries).
    pub attempts: u64,
    /// Deliveries that finished with a 2xx response.
    pub delivered: u64,
    /// Deliveries that finished failed (non-2xx after retries or non-retryable).
    pub failed: u64,
    /// Deliveries dropped because the bounded queue was full.
    pub dropped: u64,
    pub last_status: Option<u16>,
    pub last_error: Option<String>,
    pub last_attempt_ms: Option<u64>,
    pub last_success_ms: Option<u64>,
}

impl WebhookStats {
    pub fn to_json(&self) -> Value {
        json!({
            "attempts": self.attempts,
            "delivered": self.delivered,
            "failed": self.failed,
            "dropped": self.dropped,
            "last_status": self.last_status,
            "last_error": self.last_error,
            "last_attempt_ms": self.last_attempt_ms,
            "last_success_ms": self.last_success_ms,
        })
    }

    fn from_json(value: &Value) -> Result<Self, String> {
        let obj = value
            .as_object()
            .ok_or_else(|| "stats must be a JSON object".to_string())?;
        let count = |key: &str| -> Result<u64, String> {
            match obj.get(key) {
                None | Some(Value::Null) => Ok(0),
                Some(raw) => raw
                    .as_u64()
                    .ok_or_else(|| format!("stats.{key} must be a non-negative integer")),
            }
        };
        let opt_u64 = |key: &str| -> Result<Option<u64>, String> {
            match obj.get(key) {
                None | Some(Value::Null) => Ok(None),
                Some(raw) => raw
                    .as_u64()
                    .map(Some)
                    .ok_or_else(|| format!("stats.{key} must be a non-negative integer or null")),
            }
        };
        let last_status = match obj.get("last_status") {
            None | Some(Value::Null) => None,
            Some(raw) => Some(
                raw.as_u64()
                    .and_then(|n| u16::try_from(n).ok())
                    .ok_or_else(|| "stats.last_status must be an HTTP status or null".to_string())?,
            ),
        };
        let last_error = match obj.get("last_error") {
            None | Some(Value::Null) => None,
            Some(Value::String(text)) => Some(text.clone()),
            Some(_) => return Err("stats.last_error must be a string or null".into()),
        };
        Ok(Self {
            attempts: count("attempts")?,
            delivered: count("delivered")?,
            failed: count("failed")?,
            dropped: count("dropped")?,
            last_status,
            last_error,
            last_attempt_ms: opt_u64("last_attempt_ms")?,
            last_success_ms: opt_u64("last_success_ms")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct WebhookSubscription {
    id: u32,
    name: String,
    url: String,
    secret: String,
    events: Vec<String>,
    enabled: bool,
    created_ms: u64,
    updated_ms: u64,
    stats: WebhookStats,
}

impl WebhookSubscription {
    /// API representation: never includes the signing secret.
    fn to_public_json(&self) -> Value {
        json!({
            "id": self.id,
            "name": self.name,
            "url": self.url,
            "events": self.events,
            "enabled": self.enabled,
            "has_secret": true,
            "created_ms": self.created_ms,
            "updated_ms": self.updated_ms,
            "stats": self.stats.to_json(),
        })
    }

    /// Persisted representation (state file only): includes the secret.
    fn to_persist_json(&self) -> Value {
        let mut value = self.to_public_json();
        if let Some(obj) = value.as_object_mut() {
            obj.remove("has_secret");
            obj.insert("secret".to_string(), Value::String(self.secret.clone()));
        }
        value
    }

    fn from_persist_json(value: &Value) -> Result<Self, String> {
        let obj = value
            .as_object()
            .ok_or_else(|| "webhook entry must be a JSON object".to_string())?;
        let id = obj
            .get("id")
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
            .filter(|id| *id > 0)
            .ok_or_else(|| "webhook id must be a positive integer".to_string())?;
        let name = match obj.get("name") {
            Some(Value::String(text)) => validate_name(text)?,
            _ => return Err("webhook name must be a string".into()),
        };
        let url = match obj.get("url") {
            Some(Value::String(text)) => {
                validate_webhook_url(text)?;
                text.trim().to_string()
            }
            _ => return Err("webhook url must be a string".into()),
        };
        let secret = match obj.get("secret") {
            Some(Value::String(text)) => validate_secret(text)?,
            _ => return Err("webhook secret must be a string".into()),
        };
        let events_raw: Vec<String> = match obj.get("events") {
            None | Some(Value::Null) => vec!["*".to_string()],
            Some(Value::Array(items)) => {
                let mut events = Vec::with_capacity(items.len());
                for item in items {
                    match item {
                        Value::String(text) => events.push(text.clone()),
                        _ => return Err("webhook events must be strings".into()),
                    }
                }
                events
            }
            Some(_) => return Err("webhook events must be an array".into()),
        };
        let events = validate_events(&events_raw)?;
        let enabled = match obj.get("enabled") {
            None | Some(Value::Null) => true,
            Some(Value::Bool(flag)) => *flag,
            Some(_) => return Err("webhook enabled must be a boolean".into()),
        };
        let time_field = |key: &str| -> Result<u64, String> {
            match obj.get(key) {
                None | Some(Value::Null) => Ok(0),
                Some(raw) => raw
                    .as_u64()
                    .ok_or_else(|| format!("webhook {key} must be a non-negative integer")),
            }
        };
        let created_ms = time_field("created_ms")?;
        let updated_ms = time_field("updated_ms")?;
        let stats = match obj.get("stats") {
            None | Some(Value::Null) => WebhookStats::default(),
            Some(raw) => WebhookStats::from_json(raw)?,
        };
        Ok(Self {
            id,
            name,
            url,
            secret,
            events,
            enabled,
            created_ms,
            updated_ms,
            stats,
        })
    }

    fn matches(&self, event_type: &str) -> bool {
        self.events
            .iter()
            .any(|filter| filter == "*" || filter == event_type)
    }
}

/// Validation error surfaced to HTTP handlers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WebhookError {
    Invalid(String),
    NotFound(u32),
}

impl fmt::Display for WebhookError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WebhookError::Invalid(message) => f.write_str(message),
            WebhookError::NotFound(id) => write!(f, "webhook {id} not found"),
        }
    }
}

impl std::error::Error for WebhookError {}

/// Validated input for creating a subscription.
#[derive(Debug, Clone)]
pub struct WebhookCreate {
    pub name: String,
    pub url: String,
    pub secret: String,
    pub events: Vec<String>,
    pub enabled: bool,
}

/// Partial update: `None` fields keep their stored value (in particular an
/// omitted or blank `secret` preserves the existing signing secret).
#[derive(Debug, Clone, Default)]
pub struct WebhookPatch {
    pub name: Option<String>,
    pub url: Option<String>,
    pub secret: Option<String>,
    pub events: Option<Vec<String>>,
    pub enabled: Option<bool>,
}

#[derive(Default)]
struct WebhookInner {
    subscriptions: Vec<WebhookSubscription>,
    next_id: u32,
    /// Bounded delivery log, newest first. Never contains secrets/signatures.
    log: VecDeque<Value>,
    worker_tx: Option<SyncSender<DeliveryJob>>,
}

impl WebhookInner {
    fn apply_outcome(&mut self, outcome: DeliveryOutcome) {
        let now = now_epoch_ms();
        let entry = outcome.to_log_json(now);
        if let Some(sub) = self
            .subscriptions
            .iter_mut()
            .find(|sub| sub.id == outcome.webhook_id)
        {
            sub.stats.attempts = sub.stats.attempts.saturating_add(outcome.attempt_count());
            match outcome.status {
                OutcomeStatus::Delivered => {
                    sub.stats.delivered = sub.stats.delivered.saturating_add(1);
                }
                OutcomeStatus::Failed => {
                    sub.stats.failed = sub.stats.failed.saturating_add(1);
                }
                OutcomeStatus::Dropped => {
                    sub.stats.dropped = sub.stats.dropped.saturating_add(1);
                }
            }
            if let Some(code) = outcome.http_status {
                sub.stats.last_status = Some(code);
            }
            if let Some(error) = &outcome.error {
                sub.stats.last_error = Some(error.clone());
            } else if outcome.status == OutcomeStatus::Delivered {
                sub.stats.last_error = None;
            }
            if outcome.status != OutcomeStatus::Dropped {
                sub.stats.last_attempt_ms = Some(now);
            }
            if outcome.status == OutcomeStatus::Delivered {
                sub.stats.last_success_ms = Some(now);
            }
        }
        self.log.push_front(entry);
        while self.log.len() > MAX_LOG_ENTRIES {
            self.log.pop_back();
        }
    }
}

/// Cloneable handle to the webhook subscriptions, statistics and runtime
/// delivery worker. Clones share the same underlying state.
#[derive(Clone)]
pub struct WebhookStore {
    inner: Arc<Mutex<WebhookInner>>,
}

impl fmt::Debug for WebhookStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let guard = lock_inner(&self.inner);
        f.debug_struct("WebhookStore")
            .field("subscriptions", &guard.subscriptions.len())
            .field("log_entries", &guard.log.len())
            .finish()
    }
}

impl Default for WebhookStore {
    fn default() -> Self {
        Self::new()
    }
}

fn lock_inner(inner: &Arc<Mutex<WebhookInner>>) -> MutexGuard<'_, WebhookInner> {
    inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl WebhookStore {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(WebhookInner {
                subscriptions: Vec::new(),
                next_id: 1,
                log: VecDeque::new(),
                worker_tx: None,
            })),
        }
    }

    /// Persisted snapshot of the subscription store:
    /// `{"next_id": N, "items": [...]}` (items include signing secrets and
    /// delivery statistics because they live in the state document).
    pub fn snapshot_json(&self) -> Value {
        let guard = lock_inner(&self.inner);
        let items: Vec<Value> = guard
            .subscriptions
            .iter()
            .map(WebhookSubscription::to_persist_json)
            .collect();
        json!({
            "next_id": guard.next_id,
            "items": items,
        })
    }

    /// Restore subscriptions from a persisted snapshot. Unknown fields are
    /// ignored; invalid entries or duplicate ids are rejected.
    pub fn from_snapshot_json(value: &Value) -> Result<Self, String> {
        let obj = value
            .as_object()
            .ok_or_else(|| "webhooks section must be a JSON object".to_string())?;
        let items = match obj.get("items") {
            None | Some(Value::Null) => &Vec::new(),
            Some(Value::Array(items)) => items,
            Some(_) => return Err("field 'items' must be an array".into()),
        };
        let mut subscriptions: Vec<WebhookSubscription> = Vec::with_capacity(items.len());
        let mut max_id: u32 = 0;
        for (index, item) in items.iter().enumerate() {
            let sub = WebhookSubscription::from_persist_json(item)
                .map_err(|err| format!("items[{index}]: {err}"))?;
            if subscriptions.iter().any(|existing| existing.id == sub.id) {
                return Err(format!("items[{index}]: duplicate webhook id {}", sub.id));
            }
            max_id = max_id.max(sub.id);
            subscriptions.push(sub);
        }
        let declared = match obj.get("next_id") {
            None | Some(Value::Null) => None,
            Some(raw) => Some(
                raw.as_u64()
                    .and_then(|n| u32::try_from(n).ok())
                    .filter(|n| *n > 0)
                    .ok_or_else(|| "field 'next_id' must be a positive integer".to_string())?,
            ),
        };
        let next_id = declared
            .unwrap_or(1)
            .max(max_id.saturating_add(1))
            .max(1);
        Ok(Self {
            inner: Arc::new(Mutex::new(WebhookInner {
                subscriptions,
                next_id,
                log: VecDeque::new(),
                worker_tx: None,
            })),
        })
    }

    /// Typed copies of the subscriptions for rollback on a failed state save.
    /// Log entries and queued deliveries are runtime-only and untouched.
    pub(crate) fn snapshot_persist(&self) -> (u32, Vec<Value>) {
        let guard = lock_inner(&self.inner);
        (
            guard.next_id,
            guard
                .subscriptions
                .iter()
                .map(WebhookSubscription::to_persist_json)
                .collect(),
        )
    }

    /// Restore the subscriptions captured by [`Self::snapshot_persist`].
    pub(crate) fn restore_persist(&self, snapshot: (u32, Vec<Value>)) {
        let mut restored: Vec<WebhookSubscription> = Vec::with_capacity(snapshot.1.len());
        for item in &snapshot.1 {
            if let Ok(sub) = WebhookSubscription::from_persist_json(item) {
                restored.push(sub);
            }
        }
        let mut guard = lock_inner(&self.inner);
        guard.subscriptions = restored;
        guard.next_id = snapshot.0.max(1);
    }

    /// Public list reply: redacted subscriptions plus known event names.
    pub fn list_json(&self) -> Value {
        let guard = lock_inner(&self.inner);
        let items: Vec<Value> = guard
            .subscriptions
            .iter()
            .map(WebhookSubscription::to_public_json)
            .collect();
        json!({
            "ok": true,
            "webhooks": items,
            "events": KNOWN_EVENTS,
            "test_event": TEST_EVENT,
            "signature_header": SIGNATURE_HEADER,
            "max_attempts": MAX_ATTEMPTS,
            "retry_backoff_ms": RETRY_BACKOFF_MS,
            "delivery_timeout_secs": DELIVERY_TIMEOUT.as_secs(),
            "log_bound": MAX_LOG_ENTRIES,
            "queue_bound": MAX_QUEUE,
        })
    }

    /// Public subscription JSON (secret redacted) or `None`.
    pub fn get_json(&self, id: u32) -> Option<Value> {
        let guard = lock_inner(&self.inner);
        guard
            .subscriptions
            .iter()
            .find(|sub| sub.id == id)
            .map(WebhookSubscription::to_public_json)
    }

    /// Create a subscription; returns the public (redacted) JSON.
    pub fn create(&self, input: WebhookCreate, now_ms: u64) -> Result<Value, WebhookError> {
        let name = validate_name(&input.name).map_err(WebhookError::Invalid)?;
        validate_webhook_url(&input.url).map_err(WebhookError::Invalid)?;
        let secret = validate_secret(&input.secret).map_err(WebhookError::Invalid)?;
        let events = validate_events(&input.events).map_err(WebhookError::Invalid)?;
        let mut guard = lock_inner(&self.inner);
        let id = guard.next_id.max(1);
        guard.next_id = id.saturating_add(1);
        let sub = WebhookSubscription {
            id,
            name,
            url: input.url.trim().to_string(),
            secret,
            events,
            enabled: input.enabled,
            created_ms: now_ms,
            updated_ms: now_ms,
            stats: WebhookStats::default(),
        };
        let public = sub.to_public_json();
        guard.subscriptions.push(sub);
        Ok(public)
    }

    /// Update a subscription. Omitted fields keep their stored values; in
    /// particular `secret: None` preserves the existing signing secret.
    pub fn update(
        &self,
        id: u32,
        patch: WebhookPatch,
        now_ms: u64,
    ) -> Result<Value, WebhookError> {
        let name = match &patch.name {
            Some(raw) => Some(validate_name(raw).map_err(WebhookError::Invalid)?),
            None => None,
        };
        let url = match &patch.url {
            Some(raw) => {
                validate_webhook_url(raw).map_err(WebhookError::Invalid)?;
                Some(raw.trim().to_string())
            }
            None => None,
        };
        let secret = match &patch.secret {
            Some(raw) => Some(validate_secret(raw).map_err(WebhookError::Invalid)?),
            None => None,
        };
        let events = match &patch.events {
            Some(raw) => Some(validate_events(raw).map_err(WebhookError::Invalid)?),
            None => None,
        };
        let mut guard = lock_inner(&self.inner);
        let sub = guard
            .subscriptions
            .iter_mut()
            .find(|sub| sub.id == id)
            .ok_or(WebhookError::NotFound(id))?;
        if let Some(value) = name {
            sub.name = value;
        }
        if let Some(value) = url {
            sub.url = value;
        }
        if let Some(value) = secret {
            sub.secret = value;
        }
        if let Some(value) = events {
            sub.events = value;
        }
        if let Some(value) = patch.enabled {
            sub.enabled = value;
        }
        sub.updated_ms = now_ms;
        Ok(sub.to_public_json())
    }

    /// Remove a subscription; returns the removed public JSON.
    pub fn remove(&self, id: u32) -> Option<Value> {
        let mut guard = lock_inner(&self.inner);
        let index = guard.subscriptions.iter().position(|sub| sub.id == id)?;
        let removed = guard.subscriptions.remove(index);
        Some(removed.to_public_json())
    }

    /// Emit an event: build one envelope and enqueue a delivery for every
    /// enabled subscription whose filter matches `event_type`. Returns the
    /// queued delivery ids. Never blocks on network I/O.
    pub fn emit(&self, event_type: &str, data: Value) -> Vec<String> {
        let now_ms = now_epoch_ms();
        let event_id = unique_id("evt");
        let mut guard = lock_inner(&self.inner);
        let targets: Vec<(u32, String, String, String)> = guard
            .subscriptions
            .iter()
            .filter(|sub| sub.enabled && sub.matches(event_type))
            .map(|sub| {
                (
                    sub.id,
                    sub.name.clone(),
                    sub.url.clone(),
                    sub.secret.clone(),
                )
            })
            .collect();
        if targets.is_empty() {
            return Vec::new();
        }
        let payload = match build_envelope(&event_id, event_type, now_ms, data) {
            Ok(payload) => payload,
            Err(_) => return Vec::new(),
        };
        let mut delivery_ids = Vec::with_capacity(targets.len());
        for (webhook_id, webhook_name, url, secret) in targets {
            let delivery_id = unique_id("dlv");
            let job = DeliveryJob {
                delivery_id: delivery_id.clone(),
                webhook_id,
                webhook_name,
                url,
                secret,
                event_id: event_id.clone(),
                event_type: event_type.to_string(),
                timestamp_ms: now_ms,
                payload: payload.clone(),
                test: false,
                enqueued_ms: now_ms,
            };
            self.enqueue_locked(&mut guard, job, true);
            delivery_ids.push(delivery_id);
        }
        delivery_ids
    }

    /// Enqueue a `webhook.test` delivery for one subscription regardless of
    /// its enabled flag or event filter. Returns the queued request JSON
    /// (`delivery_id`, `event_id`, envelope, `queued`).
    pub fn enqueue_test(&self, id: u32, note: Option<&str>) -> Result<Value, WebhookError> {
        let now_ms = now_epoch_ms();
        let event_id = unique_id("evt");
        let mut guard = lock_inner(&self.inner);
        let (name, url, secret) = {
            let sub = guard
                .subscriptions
                .iter()
                .find(|sub| sub.id == id)
                .ok_or(WebhookError::NotFound(id))?;
            (sub.name.clone(), sub.url.clone(), sub.secret.clone())
        };
        let mut data = json!({
            "webhook_id": id,
            "webhook_name": name,
            "message": "Test delivery from OpenCapture Stream",
        });
        if let Some(note) = note.map(str::trim).filter(|note| !note.is_empty()) {
            let truncated: String = note.chars().take(200).collect();
            data["note"] = Value::String(truncated);
        }
        let payload = build_envelope(&event_id, TEST_EVENT, now_ms, data)
            .map_err(|err| WebhookError::Invalid(err.to_string()))?;
        let envelope: Value = serde_json::from_slice(&payload).unwrap_or(Value::Null);
        let delivery_id = unique_id("dlv");
        let job = DeliveryJob {
            delivery_id: delivery_id.clone(),
            webhook_id: id,
            webhook_name: name.clone(),
            url: url.clone(),
            secret,
            event_id: event_id.clone(),
            event_type: TEST_EVENT.to_string(),
            timestamp_ms: now_ms,
            payload,
            test: true,
            enqueued_ms: now_ms,
        };
        let queued = self.enqueue_locked(&mut guard, job, true);
        Ok(json!({
            "ok": true,
            "queued": queued,
            "webhook_id": id,
            "delivery_id": delivery_id,
            "event_id": event_id,
            "event": envelope,
        }))
    }

    /// Enqueue `job`, starting the background worker on first use. `count_drop`
    /// records queue overflow against the subscription statistics.
    fn enqueue_locked(&self, guard: &mut WebhookInner, job: DeliveryJob, count_drop: bool) -> bool {
        if guard.worker_tx.is_none() {
            let (tx, rx) = mpsc::sync_channel::<DeliveryJob>(MAX_QUEUE);
            let weak = Arc::downgrade(&self.inner);
            let _ = std::thread::Builder::new()
                .name("ocstream-webhooks".into())
                .spawn(move || worker_loop(rx, weak));
            guard.worker_tx = Some(tx);
        }
        let Some(tx) = guard.worker_tx.clone() else {
            return false;
        };
        let retry_job = match tx.try_send(job) {
            Ok(()) => return true,
            Err(TrySendError::Full(job)) => job,
            Err(TrySendError::Disconnected(job)) => {
                // Worker exited unexpectedly: drop this job and allow a fresh
                // worker to be started on the next enqueue.
                guard.worker_tx = None;
                job
            }
        };
        if count_drop {
            let dropped = DeliveryOutcome::dropped(&retry_job, "delivery queue is full");
            guard.apply_outcome(dropped);
        }
        false
    }

    /// Bounded delivery history, newest first. `webhook_id` filters to one
    /// subscription; `limit` is clamped to `1..=MAX_LOG_ENTRIES`.
    pub fn deliveries_json(&self, webhook_id: Option<u32>, limit: Option<usize>) -> Value {
        let guard = lock_inner(&self.inner);
        let limit = limit
            .unwrap_or(DEFAULT_DELIVERY_LIMIT)
            .clamp(1, MAX_LOG_ENTRIES);
        let items: Vec<Value> = guard
            .log
            .iter()
            .filter(|entry| match webhook_id {
                Some(id) => entry.get("webhook_id").and_then(Value::as_u64) == Some(id as u64),
                None => true,
            })
            .take(limit)
            .cloned()
            .collect();
        json!({
            "ok": true,
            "deliveries": items,
            "retained": guard.log.len(),
            "bound": MAX_LOG_ENTRIES,
            "limit": limit,
        })
    }

    /// Number of retained delivery log entries (tests / diagnostics).
    pub fn retained_log_entries(&self) -> usize {
        lock_inner(&self.inner).log.len()
    }
}

/// Build the serialized JSON envelope for an event. Rejects envelopes larger
/// than [`MAX_ENVELOPE_BYTES`].
pub fn build_envelope(
    event_id: &str,
    event_type: &str,
    timestamp_ms: u64,
    data: Value,
) -> Result<Vec<u8>, WebhookError> {
    let envelope = json!({
        "id": event_id,
        "type": event_type,
        "timestamp": format_rfc3339_ms(timestamp_ms),
        "timestamp_ms": timestamp_ms,
        "data": data,
    });
    let bytes = serde_json::to_vec(&envelope)
        .map_err(|err| WebhookError::Invalid(format!("cannot serialize event envelope: {err}")))?;
    if bytes.len() > MAX_ENVELOPE_BYTES {
        return Err(WebhookError::Invalid(format!(
            "event envelope is {} bytes, above the {MAX_ENVELOPE_BYTES}-byte bound",
            bytes.len()
        )));
    }
    Ok(bytes)
}

/* ------------------------------------------------------------------------- */
/* Background delivery worker                                                */
/* ------------------------------------------------------------------------- */

#[derive(Clone)]
struct DeliveryJob {
    delivery_id: String,
    webhook_id: u32,
    webhook_name: String,
    url: String,
    secret: String,
    event_id: String,
    event_type: String,
    timestamp_ms: u64,
    payload: Vec<u8>,
    test: bool,
    enqueued_ms: u64,
}

#[derive(Debug, Clone)]
struct AttemptRecord {
    attempt: u32,
    http_status: Option<u16>,
    error: Option<String>,
    retryable: bool,
    duration_ms: u64,
}

impl AttemptRecord {
    fn to_json(&self) -> Value {
        json!({
            "attempt": self.attempt,
            "http_status": self.http_status,
            "error": self.error,
            "retryable": self.retryable,
            "duration_ms": self.duration_ms,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OutcomeStatus {
    Delivered,
    Failed,
    Dropped,
}

impl OutcomeStatus {
    fn as_str(&self) -> &'static str {
        match self {
            OutcomeStatus::Delivered => "delivered",
            OutcomeStatus::Failed => "failed",
            OutcomeStatus::Dropped => "dropped",
        }
    }
}

#[derive(Debug, Clone)]
struct DeliveryOutcome {
    delivery_id: String,
    webhook_id: u32,
    webhook_name: String,
    event_id: String,
    event_type: String,
    url: String,
    test: bool,
    status: OutcomeStatus,
    http_status: Option<u16>,
    error: Option<String>,
    attempts: Vec<AttemptRecord>,
    duration_ms: u64,
    enqueued_ms: u64,
}

impl DeliveryOutcome {
    fn dropped(job: &DeliveryJob, reason: &str) -> Self {
        Self {
            delivery_id: job.delivery_id.clone(),
            webhook_id: job.webhook_id,
            webhook_name: job.webhook_name.clone(),
            event_id: job.event_id.clone(),
            event_type: job.event_type.clone(),
            url: job.url.clone(),
            test: job.test,
            status: OutcomeStatus::Dropped,
            http_status: None,
            error: Some(reason.to_string()),
            attempts: Vec::new(),
            duration_ms: 0,
            enqueued_ms: job.enqueued_ms,
        }
    }

    fn attempt_count(&self) -> u64 {
        self.attempts.len() as u64
    }

    fn to_log_json(&self, completed_ms: u64) -> Value {
        json!({
            "id": self.delivery_id,
            "webhook_id": self.webhook_id,
            "webhook_name": self.webhook_name,
            "event_id": self.event_id,
            "event_type": self.event_type,
            "url": self.url,
            "test": self.test,
            "status": self.status.as_str(),
            "success": self.status == OutcomeStatus::Delivered,
            "attempts": self.attempts.len(),
            "http_status": self.http_status,
            "error": self.error,
            "duration_ms": self.duration_ms,
            "enqueued_ms": self.enqueued_ms,
            "completed_ms": completed_ms,
            "attempt_log": self.attempts.iter().map(AttemptRecord::to_json).collect::<Vec<_>>(),
        })
    }
}

fn worker_loop(rx: Receiver<DeliveryJob>, weak: Weak<Mutex<WebhookInner>>) {
    while let Ok(job) = rx.recv() {
        let outcome = deliver_with_retries(&job);
        if let Some(inner) = weak.upgrade() {
            lock_inner(&inner).apply_outcome(outcome);
        }
    }
}

/// Execute the retry policy for one queued delivery.
fn deliver_with_retries(job: &DeliveryJob) -> DeliveryOutcome {
    let started = Instant::now();
    let mut attempts: Vec<AttemptRecord> = Vec::new();
    let parsed = validate_webhook_url(&job.url);
    let parsed = match parsed {
        Ok(parsed) => parsed,
        Err(message) => {
            attempts.push(AttemptRecord {
                attempt: 1,
                http_status: None,
                error: Some(format!("invalid webhook url: {message}")),
                retryable: false,
                duration_ms: 0,
            });
            return finish_outcome(job, attempts, OutcomeStatus::Failed, started);
        }
    };
    let tls = if parsed.scheme == "https" {
        let ca_file = s3push::tls_ca_file_path();
        match s3push::build_tls_client_config(ca_file.as_deref()) {
            Ok(config) => Some(config),
            Err(err) => {
                attempts.push(AttemptRecord {
                    attempt: 1,
                    http_status: None,
                    error: Some(err.to_string()),
                    retryable: false,
                    duration_ms: 0,
                });
                return finish_outcome(job, attempts, OutcomeStatus::Failed, started);
            }
        }
    } else {
        None
    };

    let mut final_status = OutcomeStatus::Failed;
    let mut last_code: Option<u16> = None;
    let mut last_error: Option<String> = None;
    for attempt in 1..=MAX_ATTEMPTS {
        let record = attempt_delivery(job, &parsed, tls.as_ref(), attempt);
        let ok = record.http_status.is_some_and(|code| (200..300).contains(&code));
        last_code = record.http_status;
        last_error = record.error.clone();
        let retryable = record.retryable;
        attempts.push(record);
        if ok {
            final_status = OutcomeStatus::Delivered;
            last_error = None;
            break;
        }
        if !retryable || attempt == MAX_ATTEMPTS {
            break;
        }
        let delay_index = ((attempt - 1) as usize).min(RETRY_BACKOFF_MS.len() - 1);
        std::thread::sleep(Duration::from_millis(RETRY_BACKOFF_MS[delay_index]));
    }
    let mut outcome = finish_outcome(job, attempts, final_status, started);
    if outcome.status != OutcomeStatus::Delivered {
        outcome.error = last_error.or_else(|| {
            last_code.map(|code| format!("webhook endpoint returned HTTP {code}"))
        });
    }
    outcome
}

fn finish_outcome(
    job: &DeliveryJob,
    attempts: Vec<AttemptRecord>,
    status: OutcomeStatus,
    started: Instant,
) -> DeliveryOutcome {
    let http_status = attempts.iter().rev().find_map(|record| record.http_status);
    let error = if status == OutcomeStatus::Delivered {
        None
    } else {
        attempts
            .iter()
            .rev()
            .find_map(|record| record.error.clone())
            .or_else(|| http_status.map(|code| format!("webhook endpoint returned HTTP {code}")))
    };
    DeliveryOutcome {
        delivery_id: job.delivery_id.clone(),
        webhook_id: job.webhook_id,
        webhook_name: job.webhook_name.clone(),
        event_id: job.event_id.clone(),
        event_type: job.event_type.clone(),
        url: job.url.clone(),
        test: job.test,
        status,
        http_status,
        error,
        attempts,
        duration_ms: started.elapsed().as_millis() as u64,
        enqueued_ms: job.enqueued_ms,
    }
}

fn build_request(job: &DeliveryJob, parsed: &ParsedWebhookUrl, attempt: u32) -> Vec<u8> {
    let signature = signature_header(&job.secret, &job.payload);
    let head = format!(
        "POST {} HTTP/1.1\r\n\
         Host: {}\r\n\
         Content-Type: application/json\r\n\
         Content-Length: {}\r\n\
         User-Agent: ocstream/{}\r\n\
         {EVENT_HEADER}: {}\r\n\
         {DELIVERY_HEADER}: {}\r\n\
         {TIMESTAMP_HEADER}: {}\r\n\
         X-OCStream-Attempt: {attempt}\r\n\
         {SIGNATURE_HEADER}: {signature}\r\n\
         Connection: close\r\n\
         \r\n",
        parsed.request_target,
        parsed.authority,
        job.payload.len(),
        env!("CARGO_PKG_VERSION"),
        job.event_type,
        job.delivery_id,
        job.timestamp_ms,
    );
    let mut request = Vec::with_capacity(head.len() + job.payload.len());
    request.extend_from_slice(head.as_bytes());
    request.extend_from_slice(&job.payload);
    request
}

fn is_timeout(err: &io::Error) -> bool {
    matches!(
        err.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
    )
}

fn connect_webhook(connect_addr: &str) -> Result<TcpStream, String> {
    let addresses: Vec<_> = connect_addr
        .to_socket_addrs()
        .map_err(|err| format!("cannot resolve {connect_addr}: {err}"))?
        .collect();
    if addresses.is_empty() {
        return Err(format!("cannot resolve {connect_addr}: no addresses"));
    }
    let mut last_error = None;
    for address in addresses {
        match TcpStream::connect_timeout(&address, DELIVERY_TIMEOUT) {
            Ok(stream) => {
                let _ = stream.set_read_timeout(Some(DELIVERY_TIMEOUT));
                let _ = stream.set_write_timeout(Some(DELIVERY_TIMEOUT));
                return Ok(stream);
            }
            Err(err) => last_error = Some(err),
        }
    }
    Err(format!(
        "cannot connect to {connect_addr}: {}",
        last_error
            .map(|err| err.to_string())
            .unwrap_or_else(|| "connect failed".into())
    ))
}

fn parse_status_code(raw: &[u8]) -> Option<u16> {
    let text = String::from_utf8_lossy(raw);
    let line = text.lines().next()?.trim_end_matches('\r');
    let mut parts = line.split_whitespace();
    let version = parts.next()?;
    if !version.starts_with("HTTP/") {
        return None;
    }
    let code = parts.next()?;
    if code.len() != 3 || !code.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    code.parse::<u16>().ok()
}

/// Read up to the end of the response header block (bounded), then parse the
/// HTTP status code. The body is not needed and is never buffered further.
fn read_status_code<R: Read + ?Sized>(stream: &mut R) -> Result<u16, String> {
    let mut buf: Vec<u8> = Vec::with_capacity(512);
    let mut chunk = [0u8; 1024];
    loop {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => {
                buf.extend_from_slice(&chunk[..read]);
                if find_header_end(&buf).is_some() {
                    break;
                }
                if buf.len() >= MAX_RESPONSE_BYTES {
                    return Err(format!(
                        "webhook endpoint response headers exceed {MAX_RESPONSE_BYTES} bytes"
                    ));
                }
            }
            Err(err) if is_timeout(&err) => {
                return Err("timed out waiting for webhook response".into())
            }
            Err(err) => return Err(format!("cannot read webhook response: {err}")),
        }
    }
    parse_status_code(&buf).ok_or_else(|| "malformed HTTP response from webhook endpoint".into())
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|window| window == b"\r\n\r\n")
}

fn is_retryable_status(status: u16) -> bool {
    status == 429 || (500..600).contains(&status)
}

/// Perform one delivery attempt (no retries) and classify the outcome.
fn attempt_delivery(
    job: &DeliveryJob,
    parsed: &ParsedWebhookUrl,
    tls: Option<&Arc<ClientConfig>>,
    attempt: u32,
) -> AttemptRecord {
    let started = Instant::now();
    let request = build_request(job, parsed, attempt);
    let result: Result<u16, String> = if let Some(config) = tls {
        (|| -> Result<u16, String> {
            let server_name = ServerName::try_from(parsed.tls_host.clone()).map_err(|err| {
                format!(
                    "TLS: invalid server name '{}' for {}: {err}",
                    parsed.tls_host, parsed.authority
                )
            })?;
            let tcp = connect_webhook(&parsed.connect_addr)?;
            let connection = ClientConnection::new(config.clone(), server_name)
                .map_err(|err| format!("TLS setup failed for {}: {err}", parsed.authority))?;
            let mut stream = StreamOwned::new(connection, tcp);
            if let Err(err) = stream.write_all(&request).and_then(|_| stream.flush()) {
                if is_timeout(&err) {
                    return Err("timed out sending webhook request".into());
                }
                if stream.conn.is_handshaking() || s3push::looks_like_tls_error(&err.to_string())
                {
                    return Err(s3push::tls_error_detail(
                        &parsed.authority,
                        &parsed.tls_host,
                        &err.to_string(),
                    ));
                }
                return Err(format!("cannot send webhook request: {err}"));
            }
            match read_status_code(&mut stream) {
                Ok(status) => Ok(status),
                Err(detail) => {
                    if stream.conn.is_handshaking() || s3push::looks_like_tls_error(&detail) {
                        Err(s3push::tls_error_detail(
                            &parsed.authority,
                            &parsed.tls_host,
                            &detail,
                        ))
                    } else {
                        Err(detail)
                    }
                }
            }
        })()
    } else {
        (|| -> Result<u16, String> {
            let mut tcp = connect_webhook(&parsed.connect_addr)?;
            tcp.write_all(&request)
                .and_then(|_| tcp.flush())
                .map_err(|err| {
                    if is_timeout(&err) {
                        "timed out sending webhook request".to_string()
                    } else {
                        format!("cannot send webhook request: {err}")
                    }
                })?;
            read_status_code(&mut tcp)
        })()
    };
    let duration_ms = started.elapsed().as_millis() as u64;
    match result {
        Ok(status) if (200..300).contains(&status) => AttemptRecord {
            attempt,
            http_status: Some(status),
            error: None,
            retryable: false,
            duration_ms,
        },
        Ok(status) => AttemptRecord {
            attempt,
            http_status: Some(status),
            error: Some(format!("webhook endpoint returned HTTP {status}")),
            retryable: is_retryable_status(status),
            duration_ms,
        },
        Err(detail) => AttemptRecord {
            attempt,
            http_status: None,
            error: Some(detail),
            retryable: true,
            duration_ms,
        },
    }
}

/* ------------------------------------------------------------------------- */
/* Live publisher event wiring                                               */
/* ------------------------------------------------------------------------- */

/// Adapt a [`WebhookStore`] into a [`crate::live_publish::PublishEventSink`]
/// so terminal live publish transitions (`completed`, `failed`, `stopped`)
/// emit webhook events. The sink only enqueues; it performs no network I/O.
pub fn live_publish_event_sink(
    store: WebhookStore,
) -> crate::live_publish::PublishEventSink {
    Arc::new(move |event: PublishEvent, job: Value| {
        let event_type = match event {
            PublishEvent::Completed => EVENT_LIVE_PUBLISH_COMPLETED,
            PublishEvent::Failed => EVENT_LIVE_PUBLISH_FAILED,
            PublishEvent::Stopped => EVENT_LIVE_PUBLISH_STOPPED,
        };
        let _ = store.emit(event_type, json!({ "job": job }));
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_validation_accepts_http_https_and_rejects_unsafe_urls() {
        let ok = validate_webhook_url("https://hooks.example.test:8443/v1/events?token=abc").unwrap();
        assert_eq!(ok.scheme, "https");
        assert_eq!(ok.authority, "hooks.example.test:8443");
        assert_eq!(ok.connect_addr, "hooks.example.test:8443");
        assert_eq!(ok.tls_host, "hooks.example.test");
        assert_eq!(ok.request_target, "/v1/events?token=abc");

        let plain = validate_webhook_url("http://127.0.0.1/hook").unwrap();
        assert_eq!(plain.scheme, "http");
        assert_eq!(plain.connect_addr, "127.0.0.1:80");
        assert_eq!(plain.request_target, "/hook");
        let query_only = validate_webhook_url("https://example.test?x=1").unwrap();
        assert_eq!(query_only.request_target, "/?x=1");
        assert_eq!(query_only.connect_addr, "example.test:443");
        let ipv6 = validate_webhook_url("http://[::1]:8080/hook").unwrap();
        assert_eq!(ipv6.tls_host, "::1");
        assert_eq!(ipv6.connect_addr, "[::1]:8080");

        for bad in [
            "",
            "ftp://example.test/hook",
            "HTTP://example.test/hook",
            "https://",
            "https:///hook",
            "https://user:pass@example.test/hook",
            "https://example.test/hook#frag",
            "https://example.test:0/hook",
            "https://example.test:70000/hook",
            "https://example.test:abc/hook",
            "https://example.test/hook with space",
            "https://example.test/hook\nX-Injected: 1",
            "https://example.test\\hook",
            "https://example.test/héllo",
        ] {
            assert!(validate_webhook_url(bad).is_err(), "should reject {bad:?}");
        }
        let long = format!("https://example.test/{}", "a".repeat(MAX_URL_LEN));
        assert!(validate_webhook_url(&long).is_err());
    }

    #[test]
    fn event_filter_secret_and_name_validation() {
        assert_eq!(validate_events(&["*".into(), "channel.created".into()]).unwrap(), vec!["*"]);
        assert_eq!(
            validate_events(&[
                "channel.created".into(),
                "channel.created".into(),
                EVENT_LIVE_PUBLISH_STARTED.into()
            ])
            .unwrap(),
            vec!["channel.created".to_string(), EVENT_LIVE_PUBLISH_STARTED.to_string()]
        );
        assert!(validate_events(&[]).is_err());
        assert!(validate_events(&["bogus.event".into()]).is_err());
        assert!(validate_secret("short").is_err());
        assert!(validate_secret("long-enough-secret").is_ok());
        assert!(validate_secret("bad\nsecret-value").is_err());
        assert!(validate_name("   ").is_err());
        assert!(validate_name("Primary hook").is_ok());
        assert!(validate_name(&"x".repeat(MAX_NAME_LEN + 1)).is_err());
    }

    #[test]
    fn signature_matches_rfc4231_hmac_test_vector_and_envelope_is_bounded() {
        // RFC 4231 test case 2: key "Jefe", data "what do ya want for nothing?"
        let header = signature_header("Jefe", b"what do ya want for nothing?");
        assert_eq!(
            header,
            "sha256=5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
        let payload = build_envelope("evt_1", EVENT_CHANNEL_CREATED, 1_700_000_000_000, json!({"channel": {"id": 1}})).unwrap();
        let value: Value = serde_json::from_slice(&payload).unwrap();
        assert_eq!(value["id"], "evt_1");
        assert_eq!(value["type"], EVENT_CHANNEL_CREATED);
        assert_eq!(value["timestamp"], "2023-11-14T22:13:20.000Z");
        assert_eq!(value["timestamp_ms"], 1_700_000_000_000u64);
        assert_eq!(value["data"]["channel"]["id"], 1);
        let huge = build_envelope("evt_big", EVENT_CHANNEL_CREATED, 0, json!({"blob": "x".repeat(MAX_ENVELOPE_BYTES)}));
        assert!(huge.is_err());
    }

    #[test]
    fn store_crud_redaction_validation_and_secret_preservation() {
        let store = WebhookStore::new();
        let created = store
            .create(
                WebhookCreate {
                    name: "  Ops hook ".into(),
                    url: "https://hooks.example.test/events".into(),
                    secret: "super-secret-value".into(),
                    events: vec![EVENT_CHANNEL_CREATED.into()],
                    enabled: true,
                },
                1_000,
            )
            .unwrap();
        assert_eq!(created["id"], 1);
        assert_eq!(created["name"], "Ops hook");
        assert_eq!(created["has_secret"], true);
        assert!(created.get("secret").is_none(), "create reply must not expose the secret");
        assert!(!created.to_string().contains("super-secret-value"));
        assert_eq!(created["created_ms"], 1_000);
        assert_eq!(created["updated_ms"], 1_000);
        assert_eq!(created["stats"]["delivered"], 0);

        let listed = store.list_json();
        assert_eq!(listed["webhooks"].as_array().unwrap().len(), 1);
        assert!(!listed.to_string().contains("super-secret-value"));
        assert_eq!(listed["events"].as_array().unwrap().len(), KNOWN_EVENTS.len());

        for (patch, needle) in [
            (WebhookPatch { name: Some("  ".into()), ..Default::default() }, "name"),
            (WebhookPatch { url: Some("ftp://bad".into()), ..Default::default() }, "url"),
            (WebhookPatch { secret: Some("short".into()), ..Default::default() }, "secret"),
            (WebhookPatch { events: Some(vec!["nope".into()]), ..Default::default() }, "unknown webhook event"),
        ] {
            let err = store.update(1, patch, 2_000).unwrap_err();
            assert!(matches!(err, WebhookError::Invalid(_)));
            assert!(err.to_string().contains(needle), "{err}");
        }
        assert!(matches!(
            store.update(99, WebhookPatch::default(), 2_000),
            Err(WebhookError::NotFound(99))
        ));

        // Partial update without a secret keeps the stored secret intact.
        let updated = store
            .update(
                1,
                WebhookPatch {
                    name: Some("Renamed".into()),
                    enabled: Some(false),
                    secret: None,
                    ..Default::default()
                },
                2_500,
            )
            .unwrap();
        assert_eq!(updated["name"], "Renamed");
        assert_eq!(updated["enabled"], false);
        assert_eq!(updated["created_ms"], 1_000);
        assert_eq!(updated["updated_ms"], 2_500);
        let persisted = store.snapshot_json();
        assert_eq!(persisted["items"][0]["secret"], "super-secret-value");
        assert_eq!(persisted["next_id"], 2);
        assert_eq!(persisted["items"][0]["stats"]["delivered"], 0);

        // Rotating the secret replaces it.
        let _ = store
            .update(
                1,
                WebhookPatch {
                    secret: Some("rotated-secret-value".into()),
                    ..Default::default()
                },
                3_000,
            )
            .unwrap();
        assert_eq!(
            store.snapshot_json()["items"][0]["secret"],
            "rotated-secret-value"
        );

        let removed = store.remove(1).unwrap();
        assert_eq!(removed["id"], 1);
        assert!(removed.get("secret").is_none());
        assert!(store.remove(1).is_none());
        assert!(store.list_json()["webhooks"].as_array().unwrap().is_empty());
    }

    #[test]
    fn snapshot_round_trip_validates_and_keeps_ids_monotonic() {
        let store = WebhookStore::new();
        let created = store
            .create(
                WebhookCreate {
                    name: "Hook".into(),
                    url: "http://127.0.0.1:9999/hook".into(),
                    secret: "signing-secret-1".into(),
                    events: vec!["*".into()],
                    enabled: true,
                },
                100,
            )
            .unwrap();
        assert_eq!(created["id"], 1);
        let _ = store.remove(1).unwrap();
        let second = store
            .create(
                WebhookCreate {
                    name: "Second".into(),
                    url: "http://127.0.0.1:9999/second".into(),
                    secret: "signing-secret-2".into(),
                    events: vec![EVENT_LIVE_PUBLISH_STOPPED.into()],
                    enabled: false,
                },
                200,
            )
            .unwrap();
        assert_eq!(second["id"], 2);
        let snapshot = store.snapshot_json();
        let restored = WebhookStore::from_snapshot_json(&snapshot).unwrap();
        assert_eq!(restored.snapshot_json(), snapshot);
        let third = restored
            .create(
                WebhookCreate {
                    name: "Third".into(),
                    url: "https://example.test/hook".into(),
                    secret: "signing-secret-3".into(),
                    events: vec!["*".into()],
                    enabled: true,
                },
                300,
            )
            .unwrap();
        assert_eq!(third["id"], 3);

        for bad in [
            json!([]),
            json!({"items": "x"}),
            json!({"items": [{"id": 0, "name": "x", "url": "http://a.test/", "secret": "12345678"}]}),
            json!({"items": [{"id": 1, "name": "x", "url": "ftp://a.test/", "secret": "12345678"}]}),
            json!({"items": [{"id": 1, "name": "x", "url": "http://a.test/", "secret": "short"}]}),
            json!({"items": [{"id": 1, "name": "x", "url": "http://a.test/", "secret": "12345678", "events": ["nope"]}]}),
            json!({"items": [
                {"id": 1, "name": "a", "url": "http://a.test/", "secret": "12345678"},
                {"id": 1, "name": "b", "url": "http://b.test/", "secret": "12345678"}
            ]}),
            json!({"next_id": 0, "items": []}),
        ] {
            assert!(WebhookStore::from_snapshot_json(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn emit_filters_disabled_and_non_matching_subscriptions() {
        let store = WebhookStore::new();
        // Unreachable loopback port (port 9) is fine: we only inspect the log
        // state immediately after queue overflow, before the worker finishes.
        let _ = store
            .create(
                WebhookCreate {
                    name: "Disabled".into(),
                    url: "http://127.0.0.1:9/never".into(),
                    secret: "signing-secret-1".into(),
                    events: vec!["*".into()],
                    enabled: false,
                },
                1,
            )
            .unwrap();
        let _ = store
            .create(
                WebhookCreate {
                    name: "Other".into(),
                    url: "http://127.0.0.1:9/other".into(),
                    secret: "signing-secret-2".into(),
                    events: vec![EVENT_CHANNEL_CREATED.into()],
                    enabled: true,
                },
                1,
            )
            .unwrap();
        assert!(store.emit(EVENT_CHANNEL_STARTED, json!({})).is_empty());
        assert_eq!(store.retained_log_entries(), 0);
        let queued = store.emit(EVENT_CHANNEL_CREATED, json!({"channel": {"id": 1}}));
        assert_eq!(queued.len(), 1, "only the enabled matching subscription is queued");
        assert!(queued[0].starts_with("dlv_"));
        // The disabled wildcard subscription and the non-matching enabled one
        // never receive this event.
        let snapshot = store.snapshot_json();
        assert_eq!(snapshot["items"][0]["stats"]["delivered"], 0);
        assert_eq!(snapshot["items"][0]["stats"]["attempts"], 0);
    }

    #[test]
    fn delivery_log_is_bounded_newest_first_and_never_contains_secrets() {
        let store = WebhookStore::new();
        let _ = store
            .create(
                WebhookCreate {
                    name: "Bounded".into(),
                    url: "http://127.0.0.1:1/hook".into(),
                    secret: "secret-must-not-leak".into(),
                    events: vec!["*".into()],
                    enabled: true,
                },
                1,
            )
            .unwrap();
        let job = DeliveryJob {
            delivery_id: "dlv_0".into(),
            webhook_id: 1,
            webhook_name: "Bounded".into(),
            url: "http://127.0.0.1:1/hook".into(),
            secret: "secret-must-not-leak".into(),
            event_id: "evt_0".into(),
            event_type: EVENT_CHANNEL_CREATED.into(),
            timestamp_ms: 1,
            payload: b"{}".to_vec(),
            test: false,
            enqueued_ms: 1,
        };
        {
            let mut guard = lock_inner(&store.inner);
            for index in 0..(MAX_LOG_ENTRIES + 25) {
                let mut outcome = DeliveryOutcome::dropped(&job, "queue full");
                outcome.delivery_id = format!("dlv_{index}");
                guard.apply_outcome(outcome);
            }
        }
        let log = store.deliveries_json(Some(1), Some(MAX_LOG_ENTRIES));
        assert_eq!(store.retained_log_entries(), MAX_LOG_ENTRIES);
        let entries = log["deliveries"].as_array().unwrap();
        assert_eq!(entries.len(), MAX_LOG_ENTRIES);
        assert_eq!(entries[0]["id"], format!("dlv_{}", MAX_LOG_ENTRIES + 24));
        assert_eq!(entries[MAX_LOG_ENTRIES - 1]["id"], "dlv_25");
        assert!(!log.to_string().contains("secret-must-not-leak"));
        let stats = &store.get_json(1).unwrap()["stats"];
        assert_eq!(stats["dropped"], (MAX_LOG_ENTRIES + 25) as u64);
        assert_eq!(stats["failed"], 0);
        assert_eq!(stats["attempts"], 0);
        // Filtering to another webhook id yields no entries.
        assert!(store.deliveries_json(Some(99), None)["deliveries"]
            .as_array()
            .unwrap()
            .is_empty());
    }
}
