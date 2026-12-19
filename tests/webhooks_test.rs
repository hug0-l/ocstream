//! Integration tests for outbound event webhooks (M2 P1).
//!
//! Local plain-HTTP and HTTPS (rustls, ephemeral rcgen CA) receivers record
//! the exact requests sent by the background delivery worker so the tests
//! verify the JSON envelope, HMAC-SHA256 signature header, retry/no-retry
//! policy, bounded history, state persistence/redaction and event wiring.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ocstream::http::{route, AppState};
use ocstream::packages::PACKAGE_DIR_ENV;
use ocstream::s3push::TLS_CA_FILE_ENV;
use ocstream::sigv4;
use ocstream::webhooks::{
    self, DELIVERY_HEADER, EVENT_HEADER, EVENT_CHANNEL_CREATED, EVENT_CHANNEL_STARTED,
    EVENT_CHANNEL_STOPPED, EVENT_LIVE_PUBLISH_COMPLETED, EVENT_LIVE_PUBLISH_FAILED,
    EVENT_LIVE_PUBLISH_STARTED, EVENT_LIVE_PUBLISH_STOPPED,
    EVENT_PACKAGE_MATERIALIZATION_COMPLETED, EVENT_PACKAGE_MATERIALIZATION_FAILED,
    SIGNATURE_HEADER, TEST_EVENT, TIMESTAMP_HEADER,
};
use rcgen::{
    BasicConstraints, CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa, KeyPair,
    KeyUsagePurpose,
};
use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::server::ServerConnection;
use rustls::{ServerConfig, StreamOwned};
use serde_json::{json, Value};

static ENV_LOCK: Mutex<()> = Mutex::new(());

struct EnvGuard {
    key: &'static str,
    previous: Option<OsString>,
}

impl EnvGuard {
    fn set(key: &'static str, value: &std::ffi::OsStr) -> Self {
        let previous = std::env::var_os(key);
        std::env::set_var(key, value);
        Self { key, previous }
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        match &self.previous {
            Some(value) => std::env::set_var(self.key, value),
            None => std::env::remove_var(self.key),
        }
    }
}

fn temp_dir(tag: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "ocstream-webhooks-{tag}-{}-{stamp}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn free_port() -> u16 {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    listener.local_addr().unwrap().port()
}

fn ffmpeg_available() -> bool {
    Command::new("ffmpeg")
        .arg("-version")
        .output()
        .map(|out| out.status.success())
        .unwrap_or(false)
}

/* ------------------------------------------------------------------------- */
/* Local HTTP receiver                                                       */
/* ------------------------------------------------------------------------- */

#[derive(Debug, Clone)]
struct RecordedRequest {
    head: String,
    body: Vec<u8>,
}

impl RecordedRequest {
    fn request_line(&self) -> &str {
        self.head.lines().next().unwrap_or("")
    }

    fn header(&self, name: &str) -> Option<String> {
        self.head.lines().skip(1).find_map(|line| {
            let (key, value) = line.split_once(':')?;
            if key.trim().eq_ignore_ascii_case(name) {
                Some(value.trim().to_string())
            } else {
                None
            }
        })
    }

    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).expect("webhook body is JSON")
    }
}

fn read_http_request<R: Read>(stream: &mut R) -> Option<RecordedRequest> {
    let mut raw = Vec::new();
    let mut buf = [0u8; 4096];
    let mut expected_total: Option<usize> = None;
    loop {
        let read = match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(_) => return None,
        };
        raw.extend_from_slice(&buf[..read]);
        if expected_total.is_none() {
            if let Some(pos) = raw.windows(4).position(|window| window == b"\r\n\r\n") {
                let head = String::from_utf8_lossy(&raw[..pos]).to_string();
                let len = head
                    .lines()
                    .find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        if name.trim().eq_ignore_ascii_case("content-length") {
                            value.trim().parse::<usize>().ok()
                        } else {
                            None
                        }
                    })
                    .unwrap_or(0);
                expected_total = Some(pos + 4 + len);
                let _ = head;
            }
        }
        if let Some(total) = expected_total {
            if raw.len() >= total {
                break;
            }
        }
    }
    let pos = raw.windows(4).position(|window| window == b"\r\n\r\n")?;
    let head = String::from_utf8(raw[..pos].to_vec()).ok()?;
    let body = raw[pos + 4..].to_vec();
    Some(RecordedRequest { head, body })
}

fn status_reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        201 => "Created",
        204 => "No Content",
        400 => "Bad Request",
        404 => "Not Found",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        _ => "Status",
    }
}

struct TestServer {
    port: u16,
    requests: Arc<Mutex<Vec<RecordedRequest>>>,
    script: Arc<Mutex<VecDeque<u16>>>,
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl TestServer {
    fn start() -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        listener.set_nonblocking(true).unwrap();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let script = Arc::new(Mutex::new(VecDeque::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let reqs = requests.clone();
        let script_clone = script.clone();
        let stop_clone = stop.clone();
        let handle = thread::spawn(move || {
            while !stop_clone.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
                        let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));
                        if let Some(request) = read_http_request(&mut stream) {
                            reqs.lock().unwrap().push(request);
                            let status = script_clone
                                .lock()
                                .unwrap()
                                .pop_front()
                                .unwrap_or(200);
                            let body = if status == 204 { "" } else { "ok" };
                            let response = format!(
                                "HTTP/1.1 {status} {}\r\nContent-Length: {}\r\nContent-Type: text/plain\r\nConnection: close\r\n\r\n{body}",
                                status_reason(status),
                                body.len()
                            );
                            let _ = stream.write_all(response.as_bytes());
                            let _ = stream.flush();
                        }
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            port,
            requests,
            script,
            stop,
            handle: Some(handle),
        }
    }

    fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }

    fn respond(&self, statuses: &[u16]) {
        self.script.lock().unwrap().extend(statuses.iter().copied());
    }

    fn requests(&self) -> Vec<RecordedRequest> {
        self.requests.lock().unwrap().clone()
    }

    fn request_count(&self) -> usize {
        self.requests.lock().unwrap().len()
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

/* ------------------------------------------------------------------------- */
/* Local HTTPS receiver (rustls + rcgen test PKI)                            */
/* ------------------------------------------------------------------------- */

struct TestPki {
    ca_pem: String,
    chain: Vec<rustls::pki_types::CertificateDer<'static>>,
    key_der: Vec<u8>,
}

fn generate_pki(ca_name: &str, server_names: Vec<&str>) -> TestPki {
    let mut ca_params = CertificateParams::new(Vec::<String>::new()).unwrap();
    ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    ca_params.key_usages = vec![
        KeyUsagePurpose::KeyCertSign,
        KeyUsagePurpose::CrlSign,
        KeyUsagePurpose::DigitalSignature,
    ];
    ca_params
        .distinguished_name
        .push(DnType::CommonName, ca_name);
    let ca_key = KeyPair::generate().unwrap();
    let ca_cert = ca_params.self_signed(&ca_key).unwrap();

    let mut server_params = CertificateParams::new(
        server_names
            .into_iter()
            .map(str::to_string)
            .collect::<Vec<_>>(),
    )
    .unwrap();
    server_params
        .distinguished_name
        .push(DnType::CommonName, "ocstream local webhook receiver");
    server_params.is_ca = IsCa::ExplicitNoCa;
    server_params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    let server_key = KeyPair::generate().unwrap();
    let server_cert = server_params
        .signed_by(&server_key, &ca_cert, &ca_key)
        .unwrap();

    TestPki {
        ca_pem: ca_cert.pem(),
        chain: vec![server_cert.der().clone(), ca_cert.der().clone()],
        key_der: server_key.serialize_der(),
    }
}

fn server_config(pki: &TestPki) -> Arc<ServerConfig> {
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(pki.key_der.clone()));
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(pki.chain.clone(), key)
        .unwrap();
    Arc::new(config)
}

struct HttpsTestServer {
    port: u16,
    requests: Arc<Mutex<Vec<RecordedRequest>>>,
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl HttpsTestServer {
    fn start(pki: &TestPki) -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        listener.set_nonblocking(true).unwrap();
        let config = server_config(pki);
        let requests = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let reqs = requests.clone();
        let stop_clone = stop.clone();
        let handle = thread::spawn(move || {
            while !stop_clone.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((tcp, _)) => {
                        let _ = tcp.set_nonblocking(false);
                        let _ = tcp.set_read_timeout(Some(Duration::from_secs(3)));
                        let _ = tcp.set_write_timeout(Some(Duration::from_secs(3)));
                        let Ok(conn) = ServerConnection::new(config.clone()) else {
                            continue;
                        };
                        let mut stream = StreamOwned::new(conn, tcp);
                        if let Some(request) = read_http_request(&mut stream) {
                            reqs.lock().unwrap().push(request);
                            let response = "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok";
                            let _ = stream.write_all(response.as_bytes());
                            let _ = stream.flush();
                        }
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            port,
            requests,
            stop,
            handle: Some(handle),
        }
    }

    fn url(&self) -> String {
        format!("https://localhost:{}/hook", self.port)
    }

    fn requests(&self) -> Vec<RecordedRequest> {
        self.requests.lock().unwrap().clone()
    }
}

impl Drop for HttpsTestServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

/* ------------------------------------------------------------------------- */
/* Route helpers                                                             */
/* ------------------------------------------------------------------------- */

fn create_webhook(
    state: &mut AppState,
    name: &str,
    url: &str,
    secret: &str,
    events: Value,
) -> Value {
    let body = json!({
        "name": name,
        "url": url,
        "secret": secret,
        "events": events,
    });
    let (status, reply) = route(state, "POST", "/api/webhooks", &body.to_string());
    assert_eq!(status, 201, "create webhook {body}: {reply}");
    assert_eq!(reply["ok"], true, "{reply}");
    reply["webhook"].clone()
}

fn wait_delivery(state: &mut AppState, delivery_id: &str, timeout: Duration) -> Value {
    let deadline = Instant::now() + timeout;
    loop {
        let (status, value) = route(state, "GET", "/api/webhooks/deliveries?limit=200", "");
        assert_eq!(status, 200, "{value}");
        if let Some(found) = value["deliveries"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["id"] == delivery_id)
        {
            return found.clone();
        }
        if Instant::now() >= deadline {
            panic!("delivery {delivery_id} did not finish in {timeout:?}: {value}");
        }
        thread::sleep(Duration::from_millis(40));
    }
}

fn wait_for_event(
    state: &mut AppState,
    event_type: &str,
    predicate: impl Fn(&Value) -> bool,
    timeout: Duration,
) -> Value {
    let deadline = Instant::now() + timeout;
    loop {
        let (status, value) = route(state, "GET", "/api/webhooks/deliveries?limit=200", "");
        assert_eq!(status, 200, "{value}");
        if let Some(found) = value["deliveries"].as_array().unwrap().iter().find(|entry| {
            entry["event_type"] == event_type && entry["status"] == "delivered" && predicate(entry)
        }) {
            return found.clone();
        }
        if Instant::now() >= deadline {
            panic!("no delivered {event_type} event within {timeout:?}: {value}");
        }
        thread::sleep(Duration::from_millis(50));
    }
}

fn assert_signed(requests: &[RecordedRequest], secret: &str) {
    for request in requests {
        let expected = format!(
            "sha256={}",
            sigv4::hex_encode(&sigv4::hmac_sha256(secret.as_bytes(), &request.body))
        );
        assert_eq!(
            request.header(SIGNATURE_HEADER).as_deref(),
            Some(expected.as_str()),
            "signature header must be HMAC-SHA256 over the raw body"
        );
        let envelope = request.json();
        for key in ["id", "type", "timestamp", "timestamp_ms", "data"] {
            assert!(envelope.get(key).is_some(), "envelope missing {key}: {envelope}");
        }
        assert_eq!(
            request.header(TIMESTAMP_HEADER).map(|v| v.parse::<u64>().ok()),
            Some(envelope["timestamp_ms"].as_u64()),
            "timestamp header mirrors the envelope"
        );
        assert!(request
            .header("content-type")
            .unwrap_or_default()
            .starts_with("application/json"));
    }
}

/* ------------------------------------------------------------------------- */
/* Tests                                                                     */
/* ------------------------------------------------------------------------- */

#[test]
fn webhook_crud_redaction_validation_and_state_persistence() {
    let dir = temp_dir("crud");
    let state_path = dir.join("state.json");
    let mut state = AppState::new().with_state_path(&state_path);

    // Legacy state without a `webhooks` section loads as an empty store.
    let mut legacy = AppState::new().to_persist_json();
    legacy.as_object_mut().unwrap().remove("webhooks");
    let legacy_state = AppState::from_persist_json(&legacy).expect("legacy state loads");
    assert_eq!(legacy_state.webhooks.list_json()["webhooks"].as_array().unwrap().len(), 0);
    assert!(legacy_state.to_persist_json().get("webhooks").is_some());

    let secret = "primary-signing-secret-0001";
    let created = create_webhook(
        &mut state,
        "Primary hook",
        "https://hooks.example.test:8443/events?source=ocstream",
        secret,
        json!([EVENT_CHANNEL_CREATED, EVENT_LIVE_PUBLISH_STOPPED]),
    );
    assert_eq!(created["id"], 1);
    assert_eq!(created["name"], "Primary hook");
    assert_eq!(created["enabled"], true);
    assert_eq!(created["has_secret"], true);
    assert!(created.get("secret").is_none(), "create reply must not expose secret");
    assert!(!created.to_string().contains(secret));
    assert_eq!(created["stats"]["delivered"], 0);
    assert!(created["created_ms"].as_u64().unwrap() > 0);

    // List and get never expose the signing secret.
    let (status, listed) = route(&mut state, "GET", "/api/webhooks", "");
    assert_eq!(status, 200, "{listed}");
    assert!(!listed.to_string().contains(secret));
    assert_eq!(listed["webhooks"].as_array().unwrap().len(), 1);
    assert!(listed["events"].as_array().unwrap().contains(&json!(EVENT_LIVE_PUBLISH_STOPPED)));
    assert_eq!(listed["signature_header"], SIGNATURE_HEADER);
    assert_eq!(listed["max_attempts"], 3);
    let (status, fetched) = route(&mut state, "GET", "/api/webhooks/1", "");
    assert_eq!(status, 200, "{fetched}");
    assert!(!fetched.to_string().contains(secret));
    assert_eq!(fetched["webhook"]["id"], 1);
    let (status, events_reply) = route(&mut state, "GET", "/api/webhooks/events", "");
    assert_eq!(status, 200, "{events_reply}");
    assert_eq!(events_reply["events"].as_array().unwrap().len(), webhooks::KNOWN_EVENTS.len());

    // Validation errors.
    for (body, needle) in [
        (json!({"name": "x", "url": "ftp://example.test/hook", "secret": secret}), "http"),
        (json!({"name": "x", "url": "https://user:pw@example.test/hook", "secret": secret}), "userinfo"),
        (json!({"name": "x", "url": "https://example.test/hook", "secret": "short"}), "secret"),
        (json!({"name": "x", "url": "https://example.test/hook", "secret": secret, "events": ["nope"]}), "unknown webhook event"),
        (json!({"name": "x", "url": "https://example.test/hook", "secret": secret, "events": []}), "events"),
        (json!({"name": "x", "url": "https://example.test/hook", "secret": secret, "enabled": "yes"}), "enabled"),
        (json!({"name": " ", "url": "https://example.test/hook", "secret": secret}), "name"),
        (json!({"name": "x", "url": "https://example.test/hook"}), "secret"),
        (json!({"name": "x", "token": "t"}), "url"),
    ] {
        let (status, reply) = route(&mut state, "POST", "/api/webhooks", &body.to_string());
        assert_eq!(status, 400, "body {body}: {reply}");
        assert!(reply["error"].as_str().unwrap().contains(needle), "{reply}");
    }
    assert_eq!(route(&mut state, "GET", "/api/webhooks/abc", "").0, 400);
    assert_eq!(route(&mut state, "GET", "/api/webhooks/0", "").0, 400);
    assert_eq!(route(&mut state, "GET", "/api/webhooks/99", "").0, 404);
    assert_eq!(route(&mut state, "DELETE", "/api/webhooks/99", "").0, 404);
    assert_eq!(route(&mut state, "POST", "/api/webhooks/99/test", "").0, 404);
    assert_eq!(route(&mut state, "GET", "/api/webhooks/99/deliveries", "").0, 404);
    assert_eq!(route(&mut state, "POST", "/api/webhooks/1/test", "{bad").0, 400);
    assert_eq!(route(&mut state, "GET", "/api/webhooks/1/deliveries?limit=abc", "").0, 400);
    assert_eq!(route(&mut state, "DELETE", "/api/webhooks", "").0, 405);
    assert_eq!(route(&mut state, "PUT", "/api/webhooks/events", "{}").0, 405);
    assert_eq!(route(&mut state, "GET", "/api/webhooks/1/unknown", "").0, 404);

    // State file stores the secret for delivery after restart.
    let persisted_text = fs::read_to_string(&state_path).unwrap();
    let persisted: Value = serde_json::from_str(&persisted_text).unwrap();
    assert_eq!(persisted["webhooks"]["next_id"], 2);
    assert_eq!(persisted["webhooks"]["items"][0]["secret"], secret);
    assert!(persisted["webhooks"].get("log").is_none());
    assert_eq!(persisted["webhooks"]["items"][0]["stats"]["delivered"], 0);

    // Update without a secret (and with a blank secret) preserves the stored
    // secret; the API reply stays redacted.
    let (status, updated) = route(
        &mut state,
        "PUT",
        "/api/webhooks/1",
        &json!({"name": "Renamed hook", "enabled": false, "secret": "", "events": ["*"]}).to_string(),
    );
    assert_eq!(status, 200, "{updated}");
    assert_eq!(updated["webhook"]["name"], "Renamed hook");
    assert_eq!(updated["webhook"]["enabled"], false);
    assert_eq!(updated["webhook"]["events"], json!(["*"]));
    assert!(!updated.to_string().contains(secret));
    assert!(updated["webhook"].get("secret").is_none());
    let persisted: Value = serde_json::from_str(&fs::read_to_string(&state_path).unwrap()).unwrap();
    assert_eq!(persisted["webhooks"]["items"][0]["secret"], secret);
    assert_eq!(persisted["webhooks"]["items"][0]["name"], "Renamed hook");
    assert_eq!(persisted["webhooks"]["items"][0]["enabled"], false);

    // PUT with an invalid field is rejected without mutating the stored hook.
    let (status, bad) = route(&mut state, "PUT", "/api/webhooks/1", r#"{"url":"ftp://bad"}"#);
    assert_eq!(status, 400, "{bad}");
    let (status, bad) = route(&mut state, "PUT", "/api/webhooks/1", r#"{"secret":"tiny"}"#);
    assert_eq!(status, 400, "{bad}");

    // Reload from disk: the secret survives and can be rotated later.
    let mut reloaded = AppState::load_or_new(&state_path).unwrap();
    let (status, listed) = route(&mut reloaded, "GET", "/api/webhooks", "");
    assert_eq!(status, 200, "{listed}");
    assert_eq!(listed["webhooks"][0]["name"], "Renamed hook");
    assert!(!listed.to_string().contains(secret));
    let rotated = "rotated-signing-secret-0002";
    let (status, updated) = route(
        &mut reloaded,
        "PUT",
        "/api/webhooks/1",
        &json!({"secret": rotated, "enabled": true}).to_string(),
    );
    assert_eq!(status, 200, "{updated}");
    assert!(!updated.to_string().contains(rotated));
    let persisted: Value = serde_json::from_str(&fs::read_to_string(&state_path).unwrap()).unwrap();
    assert_eq!(persisted["webhooks"]["items"][0]["secret"], rotated);

    // Delete.
    let (status, removed) = route(&mut reloaded, "DELETE", "/api/webhooks/1", "");
    assert_eq!(status, 200, "{removed}");
    assert_eq!(removed["id"], 1);
    assert!(!removed.to_string().contains(rotated));
    assert_eq!(route(&mut reloaded, "GET", "/api/webhooks/1", "").0, 404);
    assert_eq!(
        route(&mut reloaded, "GET", "/api/webhooks", "").1["webhooks"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn failed_state_save_rolls_back_webhook_mutation() {
    let dir = temp_dir("rollback");
    // Pointing the state path at a directory makes the atomic save fail.
    let mut state = AppState::new().with_state_path(&dir);
    let body = json!({
        "name": "Rollback hook",
        "url": "http://127.0.0.1:9/hook",
        "secret": "rollback-signing-secret-1",
        "events": ["*"],
    });
    let (status, reply) = route(&mut state, "POST", "/api/webhooks", &body.to_string());
    assert_eq!(status, 500, "{reply}");
    assert!(reply["error"].as_str().unwrap().contains("state save failed"), "{reply}");
    let (status, listed) = route(&mut state, "GET", "/api/webhooks", "");
    assert_eq!(status, 200, "{listed}");
    assert!(listed["webhooks"].as_array().unwrap().is_empty(), "rolled back: {listed}");
    let snapshot = state.webhooks.snapshot_json();
    assert!(snapshot["items"].as_array().unwrap().is_empty(), "{snapshot}");
    assert_eq!(snapshot["next_id"], 1, "next_id rolled back: {snapshot}");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn webhook_delivery_signs_envelope_and_applies_retry_policy() {
    let dir = temp_dir("delivery");
    let state_path = dir.join("state.json");
    let server = TestServer::start();
    let mut state = AppState::new().with_state_path(&state_path);
    let secret = "delivery-signing-secret-01";
    create_webhook(&mut state, "Retry hook", &server.url("/hook?src=test"), secret, json!(["*"]));

    // --- 500 then 200: retried, delivered with a valid signature ----------
    server.respond(&[500, 200]);
    let (status, queued) = route(&mut state, "POST", "/api/webhooks/1/test", r#"{"note":"retry me"}"#);
    assert_eq!(status, 202, "{queued}");
    assert_eq!(queued["ok"], true);
    assert_eq!(queued["queued"], true);
    let delivery_id = queued["delivery_id"].as_str().unwrap().to_string();
    assert!(delivery_id.starts_with("dlv_"));
    assert!(queued["event_id"].as_str().unwrap().starts_with("evt_"));
    assert_eq!(queued["event"]["type"], TEST_EVENT);
    let entry = wait_delivery(&mut state, &delivery_id, Duration::from_secs(10));
    assert_eq!(entry["status"], "delivered", "{entry}");
    assert_eq!(entry["success"], true);
    assert_eq!(entry["attempts"], 2, "{entry}");
    assert_eq!(entry["http_status"], 200);
    assert_eq!(entry["test"], true);
    assert_eq!(entry["event_type"], TEST_EVENT);
    assert_eq!(entry["attempt_log"][0]["http_status"], 500, "{entry}");
    assert_eq!(entry["attempt_log"][0]["retryable"], true, "{entry}");
    assert_eq!(entry["attempt_log"][1]["http_status"], 200, "{entry}");
    let first_two = server.requests();
    assert_eq!(first_two.len(), 2, "one retry after the 500 response");
    assert_signed(&first_two, secret);
    for request in &first_two {
        assert_eq!(request.request_line(), "POST /hook?src=test HTTP/1.1");
        assert_eq!(request.header(EVENT_HEADER).as_deref(), Some(TEST_EVENT));
        assert_eq!(request.header(DELIVERY_HEADER).as_deref(), Some(delivery_id.as_str()));
        let envelope = request.json();
        assert_eq!(envelope["id"], queued["event_id"]);
        assert_eq!(envelope["type"], TEST_EVENT);
        assert_eq!(envelope["data"]["webhook_id"], 1);
        assert_eq!(envelope["data"]["note"], "retry me");
        assert!(envelope["timestamp"].as_str().unwrap().ends_with('Z'), "{envelope}");
        assert_eq!(envelope["data"].as_object().unwrap().len(), 4);
    }
    // Both attempts carry the exact same signed body; only attempt header differs.
    assert_eq!(first_two[0].body, first_two[1].body);
    assert_eq!(first_two[0].header("x-ocstream-attempt").as_deref(), Some("1"));
    assert_eq!(first_two[1].header("x-ocstream-attempt").as_deref(), Some("2"));

    // --- 400: no retry, immediate failure ---------------------------------
    let before = server.request_count();
    server.respond(&[400]);
    let (status, queued) = route(&mut state, "POST", "/api/webhooks/1/test", "");
    assert_eq!(status, 202, "{queued}");
    let entry = wait_delivery(
        &mut state,
        queued["delivery_id"].as_str().unwrap(),
        Duration::from_secs(10),
    );
    assert_eq!(entry["status"], "failed", "{entry}");
    assert_eq!(entry["attempts"], 1, "4xx other than 429 is not retried: {entry}");
    assert_eq!(entry["http_status"], 400);
    assert_eq!(entry["attempt_log"][0]["retryable"], false);
    thread::sleep(Duration::from_millis(450));
    assert_eq!(server.request_count() - before, 1, "no second request for HTTP 400");

    // --- 429 then 204: retried and delivered ------------------------------
    server.respond(&[429, 204]);
    let (status, queued) = route(&mut state, "POST", "/api/webhooks/1/test", "");
    assert_eq!(status, 202, "{queued}");
    let entry = wait_delivery(
        &mut state,
        queued["delivery_id"].as_str().unwrap(),
        Duration::from_secs(10),
    );
    assert_eq!(entry["status"], "delivered", "{entry}");
    assert_eq!(entry["attempts"], 2, "{entry}");
    assert_eq!(entry["attempt_log"][0]["http_status"], 429);
    assert_eq!(entry["attempt_log"][0]["retryable"], true);
    assert_eq!(entry["attempt_log"][1]["http_status"], 204);

    // --- 503 three times: bounded at 3 attempts ---------------------------
    let before = server.request_count();
    server.respond(&[503, 503, 503]);
    let (status, queued) = route(&mut state, "POST", "/api/webhooks/1/test", "");
    assert_eq!(status, 202, "{queued}");
    let entry = wait_delivery(
        &mut state,
        queued["delivery_id"].as_str().unwrap(),
        Duration::from_secs(15),
    );
    assert_eq!(entry["status"], "failed", "{entry}");
    assert_eq!(entry["attempts"], 3, "{entry}");
    assert_eq!(entry["http_status"], 503);
    assert_eq!(entry["attempt_log"].as_array().unwrap().len(), 3);
    assert!(entry["error"].as_str().unwrap().contains("503"), "{entry}");
    thread::sleep(Duration::from_millis(450));
    assert_eq!(server.request_count() - before, 3, "retries stop at MAX_ATTEMPTS");

    // Statistics are updated in memory and included in the persisted state.
    let (status, fetched) = route(&mut state, "GET", "/api/webhooks/1", "");
    assert_eq!(status, 200, "{fetched}");
    let stats = &fetched["webhook"]["stats"];
    assert_eq!(stats["delivered"], 2, "{stats}");
    assert_eq!(stats["failed"], 2, "{stats}");
    assert_eq!(stats["attempts"], 2 + 1 + 2 + 3, "{stats}");
    assert_eq!(stats["last_status"], 503, "{stats}");
    assert!(stats["last_error"].as_str().unwrap().contains("503"), "{stats}");
    assert!(stats["last_success_ms"].as_u64().unwrap() > 0, "{stats}");
    let _ = route(&mut state, "PUT", "/api/webhooks/1", r#"{"name":"Renamed"}"#);
    let persisted: Value = serde_json::from_str(&fs::read_to_string(&state_path).unwrap()).unwrap();
    assert_eq!(persisted["webhooks"]["items"][0]["stats"]["delivered"], 2);
    assert_eq!(persisted["webhooks"]["items"][0]["stats"]["failed"], 2);

    // The bounded history is exposed newest-first and filterable per hook.
    let (status, history) = route(&mut state, "GET", "/api/webhooks/1/deliveries?limit=3", "");
    assert_eq!(status, 200, "{history}");
    assert_eq!(history["bound"], webhooks::MAX_LOG_ENTRIES);
    assert_eq!(history["deliveries"].as_array().unwrap().len(), 3);
    assert!(history["retained"].as_u64().unwrap() <= webhooks::MAX_LOG_ENTRIES as u64);
    assert_eq!(history["webhook_id"], 1);
    assert!(history["deliveries"][0]["completed_ms"].as_u64().unwrap()
        >= history["deliveries"][1]["completed_ms"].as_u64().unwrap());

    // --- transport error (closed port): retried up to 3 attempts ----------
    let closed_port = free_port();
    create_webhook(
        &mut state,
        "Closed port",
        &format!("http://127.0.0.1:{closed_port}/unreachable"),
        "closed-port-secret-0001",
        json!(["*"]),
    );
    let (status, queued) = route(&mut state, "POST", "/api/webhooks/2/test", "");
    assert_eq!(status, 202, "{queued}");
    let entry = wait_delivery(
        &mut state,
        queued["delivery_id"].as_str().unwrap(),
        Duration::from_secs(15),
    );
    assert_eq!(entry["status"], "failed", "{entry}");
    assert_eq!(entry["attempts"], 3, "{entry}");
    assert!(entry["http_status"].is_null());
    assert!(entry["error"].as_str().unwrap().contains("connect"), "{entry}");

    // Deleting the hook leaves its history entries readable.
    assert_eq!(route(&mut state, "DELETE", "/api/webhooks/2", "").0, 200);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn webhook_https_delivery_verifies_peer_certificate_and_signature() {
    let _lock = ENV_LOCK.lock().unwrap_or_else(|err| err.into_inner());
    let dir = temp_dir("https");
    let ca_path = dir.join("ca.pem");
    let pki = generate_pki("ocstream webhook trusted CA", vec!["localhost"]);
    fs::write(&ca_path, &pki.ca_pem).unwrap();
    let trusted = HttpsTestServer::start(&pki);

    let _env = EnvGuard::set(TLS_CA_FILE_ENV, ca_path.as_os_str());
    let mut state = AppState::new();
    let secret = "https-signing-secret-0001";
    create_webhook(&mut state, "HTTPS hook", &trusted.url(), secret, json!(["*"]));
    let (status, queued) = route(&mut state, "POST", "/api/webhooks/1/test", "");
    assert_eq!(status, 202, "{queued}");
    let entry = wait_delivery(
        &mut state,
        queued["delivery_id"].as_str().unwrap(),
        Duration::from_secs(15),
    );
    assert_eq!(entry["status"], "delivered", "{entry}");
    assert_eq!(entry["attempts"], 1, "{entry}");
    assert_eq!(entry["http_status"], 200);
    let requests = trusted.requests();
    assert_eq!(requests.len(), 1, "TLS request reached the HTTPS receiver");
    assert_eq!(requests[0].request_line(), "POST /hook HTTP/1.1");
    assert_signed(&requests, secret);
    assert_eq!(requests[0].json()["type"], TEST_EVENT);

    // Without the extra CA in trust, the self-signed test chain is rejected:
    // no request reaches the receiver and the failure mentions TLS.
    drop(_env);
    let untrusted_pki = generate_pki("ocstream webhook untrusted CA", vec!["localhost"]);
    let untrusted = HttpsTestServer::start(&untrusted_pki);
    create_webhook(
        &mut state,
        "Untrusted HTTPS hook",
        &untrusted.url(),
        "https-signing-secret-0002",
        json!(["*"]),
    );
    let (status, queued) = route(&mut state, "POST", "/api/webhooks/2/test", "");
    assert_eq!(status, 202, "{queued}");
    let entry = wait_delivery(
        &mut state,
        queued["delivery_id"].as_str().unwrap(),
        Duration::from_secs(20),
    );
    assert_eq!(entry["status"], "failed", "{entry}");
    assert_eq!(entry["attempts"], 3, "TLS transport errors are retried: {entry}");
    assert!(entry["http_status"].is_null());
    let error = entry["error"].as_str().unwrap_or_default();
    assert!(error.contains("TLS"), "TLS error expected, got: {error}");
    assert!(untrusted.requests().is_empty(), "untrusted handshake must not deliver the event");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn webhook_events_fire_for_channels_and_package_materialization() {
    let _lock = ENV_LOCK.lock().unwrap_or_else(|err| err.into_inner());
    let dir = temp_dir("events");
    let package_dir = dir.join("packages");
    fs::create_dir_all(&package_dir).unwrap();
    let previous_pkg = std::env::var_os(PACKAGE_DIR_ENV);
    std::env::set_var(PACKAGE_DIR_ENV, &package_dir);

    let server = TestServer::start();
    let mut state = AppState::new();
    let secret = "events-signing-secret-0001";
    create_webhook(&mut state, "All events", &server.url("/events"), secret, json!(["*"]));

    // channel.created / channel.started / channel.stopped
    let (status, created) = route(
        &mut state,
        "POST",
        "/api/channels",
        r#"{"name":"Webhook channel","source":"testsrc"}"#,
    );
    assert_eq!(status, 201, "{created}");
    let channel_id = created["id"].as_u64().unwrap();
    let (status, started) = route(&mut state, "POST", &format!("/api/channels/{channel_id}/start"), "");
    assert_eq!(status, 200, "{started}");
    let (status, stopped) = route(&mut state, "POST", &format!("/api/channels/{channel_id}/stop"), "");
    assert_eq!(status, 200, "{stopped}");

    // package.materialization.completed (HLS placeholder) and .failed (live
    // destination with a target refuses to fabricate media).
    let (status, pkg) = route(
        &mut state,
        "POST",
        "/api/packages",
        r#"{"name":"Hook HLS","package_type":"hls","config":{}}"#,
    );
    assert_eq!(status, 201, "{pkg}");
    let (status, materialized) = route(&mut state, "POST", "/api/packages/1/materialize", "");
    assert_eq!(status, 200, "{materialized}");
    let (status, live_pkg) = route(
        &mut state,
        "POST",
        "/api/packages",
        r#"{"name":"Hook RTMP","package_type":"rtmp","config":{"target":"rtmp://127.0.0.1:1935/live/key"}}"#,
    );
    assert_eq!(status, 201, "{live_pkg}");
    let (status, failed_materialize) = route(&mut state, "POST", "/api/packages/2/materialize", "");
    assert_eq!(status, 500, "{failed_materialize}");
    assert!(failed_materialize["error"].as_str().unwrap().contains("live publish"));

    for event_type in [
        EVENT_CHANNEL_CREATED,
        EVENT_CHANNEL_STARTED,
        EVENT_CHANNEL_STOPPED,
        EVENT_PACKAGE_MATERIALIZATION_COMPLETED,
        EVENT_PACKAGE_MATERIALIZATION_FAILED,
    ] {
        wait_for_event(&mut state, event_type, |_| true, Duration::from_secs(10));
    }

    let deadline = Instant::now() + Duration::from_secs(10);
    let mut saw_channel_created = false;
    let mut saw_channel_started = false;
    let mut saw_channel_stopped = false;
    let mut saw_completed = false;
    let mut saw_failed = false;
    while !(saw_channel_created && saw_channel_started && saw_channel_stopped && saw_completed && saw_failed) {
        for request in server.requests() {
            let envelope = request.json();
            match envelope["type"].as_str().unwrap_or("") {
                EVENT_CHANNEL_CREATED => {
                    assert_eq!(envelope["data"]["channel"]["id"], channel_id);
                    saw_channel_created = true;
                }
                EVENT_CHANNEL_STARTED => {
                    assert_eq!(envelope["data"]["channel"]["id"], channel_id);
                    assert_eq!(envelope["data"]["channel"]["state"], "Recording");
                    saw_channel_started = true;
                }
                EVENT_CHANNEL_STOPPED => {
                    assert_eq!(envelope["data"]["channel"]["id"], channel_id);
                    saw_channel_stopped = true;
                }
                EVENT_PACKAGE_MATERIALIZATION_COMPLETED => {
                    assert_eq!(envelope["data"]["package_id"], 1);
                    assert_eq!(envelope["data"]["package_type"], "hls");
                    assert!(envelope["data"]["files"].as_array().unwrap().len() >= 1);
                    saw_completed = true;
                }
                EVENT_PACKAGE_MATERIALIZATION_FAILED => {
                    assert_eq!(envelope["data"]["package_id"], 2);
                    assert_eq!(envelope["data"]["package_type"], "rtmp");
                    assert!(envelope["data"]["error"].as_str().unwrap().contains("live publish"));
                    saw_failed = true;
                }
                _ => {}
            }
        }
        if Instant::now() >= deadline {
            panic!(
                "missing events: created={saw_channel_created} started={saw_channel_started} stopped={saw_channel_stopped} materialized={saw_completed} failed={saw_failed}"
            );
        }
        thread::sleep(Duration::from_millis(50));
    }
    assert_signed(&server.requests(), secret);

    // Event filter: a hook subscribed only to channel.created receives only
    // that event from /api/webhooks/1/test? No: use a second hook with a
    // narrow filter and trigger a channel create.
    let filtered = TestServer::start();
    create_webhook(
        &mut state,
        "Created only",
        &filtered.url("/created"),
        "filtered-signing-secret-01",
        json!([EVENT_CHANNEL_CREATED]),
    );
    let (status, created) = route(
        &mut state,
        "POST",
        "/api/channels",
        r#"{"name":"Filtered channel","source":"testsrc"}"#,
    );
    assert_eq!(status, 201, "{created}");
    let channel2 = created["id"].as_u64().unwrap();
    let (status, start_reply) = route(&mut state, "POST", &format!("/api/channels/{channel2}/start"), "");
    assert_eq!(status, 200, "{start_reply}");
    let (status, stop_reply) = route(&mut state, "POST", &format!("/api/channels/{channel2}/stop"), "");
    assert_eq!(status, 200, "{stop_reply}");
    let deadline = Instant::now() + Duration::from_secs(10);
    while filtered.request_count() < 1 {
        if Instant::now() >= deadline {
            panic!("filtered hook did not receive channel.created");
        }
        thread::sleep(Duration::from_millis(40));
    }
    // Give a stray wrong event a chance to show up before asserting.
    thread::sleep(Duration::from_millis(300));
    let filtered_requests = filtered.requests();
    assert_eq!(filtered_requests.len(), 1, "only channel.created matches the filter");
    let envelope = filtered_requests[0].json();
    assert_eq!(envelope["type"], EVENT_CHANNEL_CREATED);
    assert_eq!(envelope["data"]["channel"]["name"], "Filtered channel");

    match previous_pkg {
        Some(value) => std::env::set_var(PACKAGE_DIR_ENV, value),
        None => std::env::remove_var(PACKAGE_DIR_ENV),
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn webhook_events_fire_for_live_publish_lifecycle() {
    if !ffmpeg_available() {
        eprintln!("skipping live publish webhook test: ffmpeg not available");
        return;
    }
    let dir = temp_dir("live-events");
    let server = TestServer::start();
    let mut state = AppState::new();
    let secret = "live-events-signing-secret-1";
    create_webhook(&mut state, "Live events", &server.url("/live"), secret, json!(["*"]));

    // Tiny 1-second source clip for the natural-completion publish.
    let source = dir.join("source.mp4");
    let output = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=64x36:rate=10:duration=1",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
        ])
        .arg(&source)
        .output()
        .expect("run ffmpeg to generate source clip");
    assert!(
        output.status.success(),
        "source generation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let src_text = source.to_string_lossy().to_string();

    let start_publish = |state: &mut AppState, body: Value| -> Value {
        let mut body = body;
        body["prefer"] = json!("cpu");
        body["threads"] = json!(1);
        body["low_priority"] = json!(true);
        if body.get("timeout_secs").is_none() {
            body["timeout_secs"] = json!(20);
        }
        let (status, reply) = route(state, "POST", "/api/live/publish", &body.to_string());
        assert_eq!(status, 201, "start publish {body}: {reply}");
        reply["job"].clone()
    };
    let wait_job_terminal = |state: &mut AppState, id: u64, timeout: Duration| -> Value {
        let deadline = Instant::now() + timeout;
        loop {
            let (status, value) = route(state, "GET", &format!("/api/live/publish/{id}"), "");
            assert_eq!(status, 200, "job status {id}: {value}");
            if value["job"]["status"] != "running" {
                return value["job"].clone();
            }
            if Instant::now() >= deadline {
                panic!("publish job {id} did not finish in {timeout:?}: {value}");
            }
            thread::sleep(Duration::from_millis(60));
        }
    };

    // 1. started + completed: publish the 1 s clip to a local TCP receiver.
    {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let drain = thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
                let mut buf = [0u8; 8192];
                loop {
                    match stream.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {}
                    }
                }
            }
        });
        let job = start_publish(
            &mut state,
            json!({
                "protocol": "tcp",
                "target": format!("tcp://127.0.0.1:{port}"),
                "source_file": src_text,
                "video_bitrate": "300k",
                "audio_bitrate": "64k"
            }),
        );
        assert_eq!(job["protocol"], "tcp");
        let done = wait_job_terminal(&mut state, job["id"].as_u64().unwrap(), Duration::from_secs(20));
        assert_eq!(done["status"], "exited", "{done}");
        let _ = drain.join();
        let completed = wait_for_event(
            &mut state,
            EVENT_LIVE_PUBLISH_COMPLETED,
            |entry| entry["event_id"].is_string(),
            Duration::from_secs(10),
        );
        assert_eq!(completed["event_type"], EVENT_LIVE_PUBLISH_COMPLETED);
    }

    // 2. started + failed: publish to a closed TCP port; ffmpeg exits non-zero.
    {
        let closed_port = free_port();
        let job = start_publish(
            &mut state,
            json!({
                "protocol": "tcp",
                "target": format!("tcp://127.0.0.1:{closed_port}"),
                "source_file": src_text,
                "video_bitrate": "300k",
                "audio_bitrate": "64k",
                "timeout_secs": 15
            }),
        );
        let done = wait_job_terminal(&mut state, job["id"].as_u64().unwrap(), Duration::from_secs(15));
        assert_eq!(done["status"], "failed", "{done}");
        wait_for_event(
            &mut state,
            EVENT_LIVE_PUBLISH_FAILED,
            |entry| entry["event_id"].is_string(),
            Duration::from_secs(10),
        );
    }

    // 3. started + stopped: publish an unbounded lavfi source to a local TCP
    // listener, then stop the job through the API.
    {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let drain = thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
                let mut buf = [0u8; 8192];
                loop {
                    match stream.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {}
                    }
                }
            }
        });
        let job = start_publish(
            &mut state,
            json!({
                "protocol": "tcp",
                "target": format!("tcp://127.0.0.1:{port}"),
                "source_url": "lavfi:testsrc2=size=64x36:rate=10",
                "video_bitrate": "300k",
                "audio_bitrate": "64k",
                "timeout_secs": 20
            }),
        );
        let id = job["id"].as_u64().unwrap();
        thread::sleep(Duration::from_millis(400));
        let (status, stopped) = route(&mut state, "POST", &format!("/api/live/publish/{id}/stop"), "");
        assert_eq!(status, 200, "{stopped}");
        assert_eq!(stopped["job"]["status"], "stopped", "{stopped}");
        let _ = drain.join();
        wait_for_event(
            &mut state,
            EVENT_LIVE_PUBLISH_STOPPED,
            |entry| entry["event_id"].is_string(),
            Duration::from_secs(10),
        );
    }

    // Every live publish event type is delivered exactly with the job data.
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let (status, value) = route(&mut state, "GET", "/api/webhooks/deliveries?limit=200", "");
        assert_eq!(status, 200, "{value}");
        let deliveries = value["deliveries"].as_array().unwrap();
        let count = |event: &str| {
            deliveries
                .iter()
                .filter(|entry| entry["event_type"] == event && entry["status"] == "delivered")
                .count()
        };
        let started = count(EVENT_LIVE_PUBLISH_STARTED);
        let completed = count(EVENT_LIVE_PUBLISH_COMPLETED);
        let failed = count(EVENT_LIVE_PUBLISH_FAILED);
        let stopped = count(EVENT_LIVE_PUBLISH_STOPPED);
        if started >= 3 && completed >= 1 && failed >= 1 && stopped >= 1 {
            break;
        }
        if Instant::now() >= deadline {
            panic!(
                "missing live publish events: started={started} completed={completed} failed={failed} stopped={stopped}: {value}"
            );
        }
        thread::sleep(Duration::from_millis(60));
    }
    let requests = server.requests();
    let mut started_jobs = 0;
    let mut completed_jobs = 0;
    let mut failed_jobs = 0;
    let mut stopped_jobs = 0;
    for request in &requests {
        let envelope = request.json();
        match envelope["type"].as_str().unwrap_or("") {
            EVENT_LIVE_PUBLISH_STARTED => {
                assert_eq!(envelope["data"]["job"]["status"], "running", "{envelope}");
                assert!(envelope["data"]["job"]["pid"].as_u64().unwrap() > 0);
                started_jobs += 1;
            }
            EVENT_LIVE_PUBLISH_COMPLETED => {
                assert_eq!(envelope["data"]["job"]["status"], "exited", "{envelope}");
                assert_eq!(envelope["data"]["job"]["exit_code"], 0);
                completed_jobs += 1;
            }
            EVENT_LIVE_PUBLISH_FAILED => {
                assert_eq!(envelope["data"]["job"]["status"], "failed", "{envelope}");
                failed_jobs += 1;
            }
            EVENT_LIVE_PUBLISH_STOPPED => {
                assert_eq!(envelope["data"]["job"]["status"], "stopped", "{envelope}");
                stopped_jobs += 1;
            }
            other => panic!("unexpected event type {other}"),
        }
    }
    assert_eq!(started_jobs, 3, "started events: {started_jobs}");
    assert_eq!(completed_jobs, 1, "completed events: {completed_jobs}");
    assert_eq!(failed_jobs, 1, "failed events: {failed_jobs}");
    assert_eq!(stopped_jobs, 1, "stopped events: {stopped_jobs}");
    assert_signed(&requests, secret);
    let _ = fs::remove_dir_all(&dir);
}
