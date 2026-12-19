//! Minimal std-only etcd v3 client over the HTTP JSON gateway (`/v3/kv/*`,
//! `/v3/lease/*`). Key layout follows the recovered persistence model:
//! `context + TypeName + "\0" + Guid`, collection range end `... + "\x01"`.
//!
//! Values are opaque bytes (typically XML produced by persistence); the gateway
//! carries base64-encoded keys and values. Leases default to 5 s.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};

use crate::cred_store::{base64_decode, base64_encode};

pub const DEFAULT_ENDPOINT: &str = "http://127.0.0.1:2379";
pub const DEFAULT_LEASE_TTL_SECS: i64 = 5;

/// Item key: `context + TypeName + "\0" + id`.
pub fn item_key(context: &str, type_name: &str, id: &str) -> String {
    format!("{context}{type_name}\u{0}{id}")
}

/// Collection range bounds: start `context+TypeName+"\0"`, end `context+TypeName+"\x01"`.
pub fn range_bounds(context: &str, type_name: &str) -> (String, String) {
    (
        format!("{context}{type_name}\u{0}"),
        format!("{context}{type_name}\u{1}"),
    )
}

/// Recursive cascade delete range for one item id: increment the last byte of
/// the key (for ASCII ids) so child keys `...id + child` are included.
pub fn cascade_range_end(key: &str) -> String {
    let mut bytes = key.as_bytes().to_vec();
    if let Some(last) = bytes.last_mut() {
        if *last < 0xFF {
            *last += 1;
        } else {
            bytes.push(0);
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Decode an HTTP/1.1 `Transfer-Encoding: chunked` body into its raw bytes as text.
fn decode_chunked(body: &str) -> String {
    let bytes = body.as_bytes();
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos < bytes.len() {
        let Some(rel_end) = body[pos..].find("\r\n") else { break };
        let line = &body[pos..pos + rel_end];
        let size_text = line.split(';').next().unwrap_or("").trim();
        let Ok(size) = usize::from_str_radix(size_text, 16) else { break };
        pos += rel_end + 2;
        if size == 0 {
            break;
        }
        if pos + size > bytes.len() {
            break;
        }
        out.extend_from_slice(&bytes[pos..pos + size]);
        pos += size;
        if body[pos..].starts_with("\r\n") {
            pos += 2;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KvEntry {
    pub key: String,
    pub value: Vec<u8>,
    pub create_revision: i64,
    pub mod_revision: i64,
    pub version: i64,
}

impl KvEntry {
    pub fn value_text(&self) -> String {
        String::from_utf8_lossy(&self.value).into_owned()
    }
}

#[derive(Debug, Clone)]
pub struct EtcdV3Client {
    pub endpoint: String,
}

impl Default for EtcdV3Client {
    fn default() -> Self {
        Self::new(DEFAULT_ENDPOINT)
    }
}

impl EtcdV3Client {
    pub fn new(endpoint: impl Into<String>) -> Self {
        Self { endpoint: endpoint.into().trim_end_matches('/').to_string() }
    }

    fn post_json(&self, path: &str, body: &Value) -> Result<Value, String> {
        let rest = self
            .endpoint
            .strip_prefix("http://")
            .ok_or("only http:// etcd endpoints are supported")?;
        let (hostport, base_path) = match rest.split_once('/') {
            Some((h, p)) => (h, format!("/{}", p.trim_end_matches('/'))),
            None => (rest, String::new()),
        };
        let mut stream = TcpStream::connect(hostport).map_err(|e| format!("etcd connect {hostport}: {e}"))?;
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .and_then(|_| stream.set_write_timeout(Some(Duration::from_secs(5))))
            .ok();
        let payload = serde_json::to_vec(body).map_err(|e| format!("encode body: {e}"))?;
        let head = format!(
            "POST {base_path}{path} HTTP/1.1\r\nHost: {hostport}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            payload.len()
        );
        stream
            .write_all(head.as_bytes())
            .and_then(|_| stream.write_all(&payload))
            .map_err(|e| format!("etcd write: {e}"))?;
        let mut raw = Vec::new();
        stream.read_to_end(&mut raw).map_err(|e| format!("etcd read: {e}"))?;
        let text = String::from_utf8_lossy(&raw);
        let (head, body) = text
            .split_once("\r\n\r\n")
            .ok_or_else(|| "etcd response missing headers".to_string())?;
        let status: u16 = head
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        if !(200..300).contains(&status) {
            return Err(format!("etcd HTTP {status}: {}", body.trim()));
        }
        let decoded;
        let body = if head.to_ascii_lowercase().contains("transfer-encoding: chunked") {
            decoded = decode_chunked(body);
            decoded.as_str()
        } else {
            body
        };
        // Streaming gateway endpoints (e.g. keepalive) may emit newline-delimited
        // JSON values; parse the first complete JSON value we see.
        let value: Value = match serde_json::from_str(body) {
            Ok(v) => v,
            Err(first_err) => {
                let mut parsed = None;
                for line in body.lines() {
                    let line = line.trim();
                    if line.starts_with('{') {
                        if let Ok(v) = serde_json::from_str::<Value>(line) {
                            parsed = Some(v);
                            break;
                        }
                    }
                }
                match parsed {
                    Some(v) => v,
                    None => return Err(format!("etcd invalid JSON: {first_err}; body={body}")),
                }
            }
        };
        if let Some(err) = value.get("error").and_then(Value::as_str) {
            return Err(format!("etcd error: {err}"));
        }
        Ok(value)
    }

    fn b64(s: &str) -> String {
        base64_encode(s.as_bytes())
    }

    fn b64_bytes(bytes: &[u8]) -> String {
        base64_encode(bytes)
    }

    fn field_i64(obj: &Value, key: &str) -> i64 {
        obj.get(key).and_then(|v| match v {
            Value::String(s) => s.parse().ok(),
            Value::Number(n) => n.as_i64(),
            _ => None,
        }).unwrap_or(0)
    }

    /// `PUT` an item value with an optional lease id.
    pub fn put(&self, key: &str, value: &[u8], lease: Option<i64>) -> Result<(), String> {
        let mut body = json!({ "key": Self::b64(key), "value": Self::b64_bytes(value) });
        if let Some(id) = lease {
            body["lease"] = json!(id.to_string());
        }
        self.post_json("/v3/kv/put", &body)?;
        Ok(())
    }

    /// Range query `[key, range_end)`; an empty `range_end` reads the single key.
    pub fn range(&self, key: &str, range_end: &str) -> Result<Vec<KvEntry>, String> {
        let mut body = json!({ "key": Self::b64(key) });
        if !range_end.is_empty() {
            body["range_end"] = json!(Self::b64(range_end));
        }
        let resp = self.post_json("/v3/kv/range", &body)?;
        let mut out = Vec::new();
        if let Some(kvs) = resp.get("kvs").and_then(Value::as_array) {
            for kv in kvs {
                let key_b64 = kv.get("key").and_then(Value::as_str).unwrap_or("");
                let val_b64 = kv.get("value").and_then(Value::as_str).unwrap_or("");
                out.push(KvEntry {
                    key: String::from_utf8_lossy(&base64_decode(key_b64)?).into_owned(),
                    value: base64_decode(val_b64)?,
                    create_revision: Self::field_i64(kv, "create_revision"),
                    mod_revision: Self::field_i64(kv, "mod_revision"),
                    version: Self::field_i64(kv, "version"),
                });
            }
        }
        Ok(out)
    }

/// Load every item in a collection (`context + TypeName` range).
    pub fn load_collection(&self, context: &str, type_name: &str) -> Result<Vec<KvEntry>, String> {
        let (start, end) = range_bounds(context, type_name);
        self.range(&start, &end)
    }

    /// Save an item under `context + TypeName + "\0" + id`.
    pub fn save_item(
        &self,
        context: &str,
        type_name: &str,
        id: &str,
        value: &[u8],
        lease: Option<i64>,
    ) -> Result<String, String> {
        let key = item_key(context, type_name, id);
        self.put(&key, value, lease)?;
        Ok(key)
    }

    /// Delete a single key or range via `/v3/kv/deleterange`.
    pub fn delete_range(&self, key: &str, range_end: &str) -> Result<i64, String> {
        let mut body = json!({ "key": Self::b64(key) });
        if !range_end.is_empty() {
            body["range_end"] = json!(Self::b64(range_end));
        }
        let resp = self.post_json("/v3/kv/deleterange", &body)?;
        Ok(Self::field_i64(&resp, "deleted"))
    }

    /// Grant a lease (TTL seconds, default 5).
    pub fn lease_grant(&self, ttl_secs: i64) -> Result<i64, String> {
        let ttl = ttl_secs.max(1);
        let resp = self.post_json("/v3/lease/grant", &json!({ "TTL": ttl.to_string() }))?;
        let id = resp.get("ID").and_then(|v| match v {
            Value::String(s) => s.parse::<i64>().ok(),
            Value::Number(n) => n.as_i64(),
            _ => None,
        });
        id.ok_or_else(|| format!("lease grant response missing ID: {resp}"))
    }

    /// Keep a lease alive once; returns the granted TTL if present.
    pub fn lease_keep_alive(&self, id: i64) -> Result<i64, String> {
        let resp = self.post_json("/v3/lease/keepalive", &json!({ "ID": id.to_string() }))?;
        // The gateway may emit the keepalive reply as a JSON object or as a
        // newline-delimited stream; take the first JSON value line.
        let result = resp.get("result").cloned().unwrap_or(resp);
        Ok(Self::field_i64(&result, "TTL"))
    }

    pub fn lease_revoke(&self, id: i64) -> Result<(), String> {
        self.post_json("/v3/lease/revoke", &json!({ "ID": id.to_string() }))?;
        Ok(())
    }

    /// Open a gateway watch stream for `[key, range_end)` and wait up to
    /// `wait_ms` for the first PUT event, then drop the stream. Returns `None`
    /// on timeout.
    pub fn watch_first_put(
        &self,
        key: &str,
        range_end: &str,
        wait_ms: u64,
    ) -> Result<Option<KvEntry>, String> {
        let rest = self
            .endpoint
            .strip_prefix("http://")
            .ok_or("only http:// etcd endpoints are supported")?;
        let (hostport, base_path) = match rest.split_once('/') {
            Some((h, p)) => (h, format!("/{}", p.trim_end_matches('/'))),
            None => (rest, String::new()),
        };
        let mut stream = TcpStream::connect(hostport).map_err(|e| format!("etcd connect {hostport}: {e}"))?;
        stream
            .set_read_timeout(Some(Duration::from_millis(wait_ms)))
            .map_err(|e| format!("set timeout: {e}"))?;
        let mut create = json!({ "key": Self::b64(key) });
        if !range_end.is_empty() {
            create["range_end"] = json!(Self::b64(range_end));
        }
        let payload = serde_json::to_vec(&json!({ "create_request": create })).unwrap();
        let head = format!(
            "POST {base_path}/v3/watch HTTP/1.1\r\nHost: {hostport}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            payload.len()
        );
        stream
            .write_all(head.as_bytes())
            .and_then(|_| stream.write_all(&payload))
            .map_err(|e| format!("etcd watch write: {e}"))?;
        let mut acc: Vec<u8> = Vec::new();
        let deadline = std::time::Instant::now() + Duration::from_millis(wait_ms);
        loop {
            let mut chunk = [0u8; 4096];
            match stream.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    acc.extend_from_slice(&chunk[..n]);
                    // Strip HTTP headers once, then scan newline-delimited JSON objects.
                    let text = String::from_utf8_lossy(&acc);
                    let body = text.split_once("\r\n\r\n").map(|(_, b)| b).unwrap_or("");
                    for line in body.lines() {
                        let line = line.trim();
                        if !line.starts_with('{') {
                            continue;
                        }
                        if let Ok(value) = serde_json::from_str::<Value>(line) {
                            let root = value.get("result").unwrap_or(&value);
                            if let Some(ev) = root
                                .get("events")
                                .and_then(Value::as_array)
                                .and_then(|arr| arr.first())
                            {
                                let Some(kv) = ev.get("kv") else { continue };
                                let key = kv.get("key").and_then(Value::as_str).unwrap_or("");
                                let val = kv.get("value").and_then(Value::as_str).unwrap_or("");
                                let is_delete = ev.get("type").and_then(Value::as_str) == Some("DELETE");
                                if is_delete {
                                    continue;
                                }
                                return Ok(Some(KvEntry {
                                    key: String::from_utf8_lossy(&base64_decode(key)?).into_owned(),
                                    value: base64_decode(val)?,
                                    create_revision: Self::field_i64(kv, "create_revision"),
                                    mod_revision: Self::field_i64(kv, "mod_revision"),
                                    version: Self::field_i64(kv, "version"),
                                }));
                            }
                        }
                    }
                }
                Err(e)
                    if e.kind() == std::io::ErrorKind::WouldBlock
                        || e.kind() == std::io::ErrorKind::TimedOut =>
                {
                    if std::time::Instant::now() >= deadline {
                        return Ok(None);
                    }
                }
                Err(e) => return Err(format!("etcd watch read: {e}")),
            }
            if std::time::Instant::now() >= deadline {
                return Ok(None);
            }
        }
        Ok(None)
    }
}

/// Background lease renewer: calls `/v3/lease/keepalive` every `interval` until
/// dropped or `stop()` is called. Keeps a 5 s lease alive in the background.
pub struct LeaseKeeper {
stop: Arc<AtomicBool>,
handle: Option<std::thread::JoinHandle<()>>,
pub lease_id: i64,
pub renewals: Arc<std::sync::atomic::AtomicU64>,
pub last_error: Arc<std::sync::Mutex<Option<String>>>,
}

impl LeaseKeeper {
pub fn spawn(endpoint: &str, lease_id: i64, interval: Duration) -> Self {
    let stop = Arc::new(AtomicBool::new(false));
    let renewals = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let last_error = Arc::new(std::sync::Mutex::new(None));
    let stop_t = Arc::clone(&stop);
    let renewals_t = Arc::clone(&renewals);
    let err_t = Arc::clone(&last_error);
    let client = EtcdV3Client::new(endpoint);
    let handle = std::thread::spawn(move || {
        while !stop_t.load(Ordering::SeqCst) {
            match client.lease_keep_alive(lease_id) {
                Ok(ttl) if ttl >= 0 => {
                    renewals_t.fetch_add(1, Ordering::SeqCst);
                    if let Ok(mut guard) = err_t.lock() {
                        *guard = None;
                    }
                }
                Ok(ttl) => {
                    if let Ok(mut guard) = err_t.lock() {
                        *guard = Some(format!("lease expired or unknown (TTL {ttl})"));
                    }
                }
                Err(e) => {
                    if let Ok(mut guard) = err_t.lock() {
                        *guard = Some(e);
                    }
                }
            }
            let mut slept = Duration::ZERO;
            while slept < interval && !stop_t.load(Ordering::SeqCst) {
                let step = Duration::from_millis(50).min(interval - slept);
                std::thread::sleep(step);
                slept += step;
            }
        }
    });
    Self { stop, handle: Some(handle), lease_id, renewals, last_error }
}

pub fn stop(&mut self) {
    self.stop.store(true, Ordering::SeqCst);
    if let Some(handle) = self.handle.take() {
        let _ = handle.join();
    }
}

pub fn renewals(&self) -> u64 {
    self.renewals.load(Ordering::SeqCst)
}

pub fn last_error(&self) -> Option<String> {
    self.last_error.lock().ok().and_then(|g| g.clone())
}
}

impl Drop for LeaseKeeper {
fn drop(&mut self) {
    self.stop();
}
}


#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    #[test]
    fn key_layout_matches_recovered_model() {
        assert_eq!(item_key("", "Configuration", "abc"), "Configuration\u{0}abc");
        assert_eq!(item_key("Machine7", "Source", "s1"), "Machine7Source\u{0}s1");
        let (start, end) = range_bounds("", "Configuration");
        assert_eq!(start, "Configuration\u{0}");
        assert_eq!(end, "Configuration\u{1}");
        let (start, end) = range_bounds("Source5", "SourceTrack");
        assert_eq!(start, "Source5SourceTrack\u{0}");
        assert_eq!(end, "Source5SourceTrack\u{1}");
        assert_eq!(cascade_range_end("Machine7Source\u{0}1"), "Machine7Source\u{0}2");
    }

    fn mock_etcd(expected: Vec<(&'static str, Value)>, replies: Vec<Value>) -> (String, Arc<Mutex<Vec<String>>>, std::thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let seen_clone = Arc::clone(&seen);
        let handle = std::thread::spawn(move || {
            for (i, path) in expected.iter().enumerate() {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buf = Vec::new();
                let mut tmp = [0u8; 2048];
                let mut header_end = None;
                let mut content_len = 0usize;
                loop {
                    let n = stream.read(&mut tmp).unwrap_or(0);
                    if n == 0 { break; }
                    buf.extend_from_slice(&tmp[..n]);
                    if header_end.is_none() {
                        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            header_end = Some(pos + 4);
                            let head = String::from_utf8_lossy(&buf[..pos]);
                            for line in head.lines() {
                                if line.to_ascii_lowercase().starts_with("content-length:") {
                                    content_len = line.split(':').nth(1).unwrap().trim().parse().unwrap_or(0);
                                }
                            }
                        }
                    }
                    if let Some(he) = header_end {
                        if buf.len() >= he + content_len { break; }
                    }
                }
                let he = header_end.unwrap_or(0);
                let head = String::from_utf8_lossy(&buf[..he]).to_string();
                let body = String::from_utf8_lossy(&buf[he..]).to_string();
                let request_line = head.lines().next().unwrap_or("").to_string();
                assert!(request_line.contains(path.0), "expected {} got {}", path.0, request_line);
                let req_json: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                assert_eq!(req_json, path.1);
                seen_clone.lock().unwrap().push(format!("{request_line}\n{body}"));
                let reply = serde_json::to_string(&replies[i]).unwrap();
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
                    reply.len()
                );
                let _ = stream.write_all(resp.as_bytes());
            }
        });
        (format!("http://{addr}"), seen, handle)
    }

    #[test]
    fn client_speaks_gateway_json_shapes() {
        let (endpoint, seen, server) = mock_etcd(
            vec![
                ("/v3/lease/grant", json!({"TTL": "5"})),
                ("/v3/kv/put", json!({
                    "key": base64_encode(b"Machine7Source\0s1"),
                    "value": base64_encode(b"<Source>hi</Source>"),
                    "lease": "42",
                })),
                ("/v3/kv/range", json!({
                    "key": base64_encode(b"Machine7Source\0"),
                    "range_end": base64_encode(b"Machine7Source\x01"),
                })),
                ("/v3/kv/deleterange", json!({
                    "key": base64_encode(b"Machine7Source\0s1"),
                })),
                ("/v3/lease/keepalive", json!({"ID": "42"})),
                ("/v3/lease/revoke", json!({"ID": "42"})),
            ],
            vec![
                json!({"ID": "42", "TTL": "5"}),
                json!({}),
                json!({"kvs": [{
                    "key": base64_encode(b"Machine7Source\0s1"),
                    "value": base64_encode(b"<Source>hi</Source>"),
                    "create_revision": "3", "mod_revision": "4", "version": "2"
                }], "count": "1"}),
                json!({"deleted": "1"}),
                json!({"result": {"ID": "42", "TTL": "5"}}),
                json!({}),
            ],
        );
        let client = EtcdV3Client::new(endpoint);
        let lease = client.lease_grant(5).unwrap();
        assert_eq!(lease, 42);
        let key = client
            .save_item("Machine7", "Source", "s1", b"<Source>hi</Source>", Some(lease))
            .unwrap();
        assert_eq!(key, "Machine7Source\u{0}s1");
        let items = client.load_collection("Machine7", "Source").unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].key, "Machine7Source\u{0}s1");
        assert_eq!(items[0].value_text(), "<Source>hi</Source>");
        assert_eq!(items[0].mod_revision, 4);
        assert_eq!(client.delete_range(&key, "").unwrap(), 1);
        assert_eq!(client.lease_keep_alive(42).unwrap(), 5);
        client.lease_revoke(42).unwrap();
        server.join().unwrap();
        assert_eq!(seen.lock().unwrap().len(), 6);
    }

    #[test]
    fn watch_stream_returns_first_put_and_times_out() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0u8; 2048];
            let _ = stream.read(&mut buf);
            let created = serde_json::json!({"result": {"created": true}}).to_string();
            let event = serde_json::json!({"result": {"events": [{
                "type": "PUT",
                "kv": {"key": base64_encode(b"C\0k1"), "value": base64_encode(b"<X/>"), "create_revision": "1", "mod_revision": "2", "version": "1"}
            }]}}).to_string();
            let body = format!("{created}\n{event}\n");
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\n\r\n{body}"
            );
            let _ = stream.write_all(resp.as_bytes());
            std::thread::sleep(std::time::Duration::from_millis(200));
        });
        let client = EtcdV3Client::new(format!("http://{addr}"));
        let event = client.watch_first_put("C\0", "C\x01", 1000).unwrap().unwrap();
        assert_eq!(event.key, "C\u{0}k1");
        assert_eq!(event.value_text(), "<X/>");
        assert_eq!(event.mod_revision, 2);
        server.join().unwrap();

        // No listener accepts the second call -> connect error (use a closed port).
        let closed = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = closed.local_addr().unwrap().port();
        drop(closed);
        assert!(EtcdV3Client::new(format!("http://127.0.0.1:{port}")).watch_first_put("k", "", 50).is_err());
    }

    /// Real etcd integration test: set `OCSTREAM_TEST_ETCD=http://127.0.0.1:<port>`
    /// to run (skipped otherwise).
    #[test]
    fn lease_keeper_keeps_key_alive_on_real_etcd() {
        let Ok(endpoint) = std::env::var("OCSTREAM_TEST_ETCD") else {
            return;
        };
        let client = EtcdV3Client::new(&endpoint);
        let lease = client.lease_grant(2).unwrap();
        let mut keeper = LeaseKeeper::spawn(&endpoint, lease, Duration::from_millis(400));
        let key = format!("OcStreamRound7\u{0}{}", std::process::id());
        client.put(&key, b"alive", Some(lease)).unwrap();
        std::thread::sleep(Duration::from_millis(3200));
        assert!(keeper.renewals() >= 4, "renewals {} err {:?}", keeper.renewals(), keeper.last_error());
        let got = client.range(&key, "").unwrap();
        assert_eq!(got.len(), 1, "key should survive beyond its 2 s TTL");
        assert_eq!(got[0].value_text(), "alive");
        keeper.stop();
        client.lease_revoke(lease).unwrap();
        let gone = client.range(&key, "").unwrap();
        assert!(gone.is_empty(), "revoking the lease deletes attached keys");
    }
}
