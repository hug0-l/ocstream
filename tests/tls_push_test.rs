//! Real loopback TLS integration tests for the S3 push client.
//!
//! A local `rustls` server presents a certificate signed by an ephemeral test
//! CA generated with `rcgen`. The client trusts that CA through
//! `OCSTREAM_TLS_CA_FILE` and performs real certificate-chain and hostname
//! verification: a trusted request succeeds with unchanged SigV4 signing,
//! while an untrusted chain and a hostname-mismatched certificate are rejected
//! with clear TLS errors.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ocstream::http::{route, AppState};
use ocstream::outputs::{OutputMode, S3OutputConfig};
use ocstream::s3push::{self, PushError, TLS_CA_FILE_ENV};
use ocstream::sigv4::{self, SigningInput};
use ocstream::ws::base64_encode;
use rcgen::{
    BasicConstraints, CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa, KeyPair,
    KeyUsagePurpose,
};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::server::ServerConnection;
use rustls::{ServerConfig, StreamOwned};
use serde_json::json;

const ACCESS_KEY: &str = "AKIAIOSFODNN7EXAMPLE";
const SECRET_KEY: &str = "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY";

/// Tests in this binary mutate the process-global CA file environment variable,
/// so they take this lock to run one at a time.
static ENV_LOCK: Mutex<()> = Mutex::new(());

struct EnvGuard {
    key: &'static str,
    previous: Option<OsString>,
}

impl EnvGuard {
    fn set(key: &'static str, value: &OsStr) -> Self {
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
        "ocstream-tls-{tag}-{}-{stamp}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

struct TestPki {
    ca_pem: String,
    chain: Vec<CertificateDer<'static>>,
    key_der: Vec<u8>,
}

/// Generate a test CA and a CA-signed server certificate for `server_names`.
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
        .push(DnType::CommonName, "ocstream local test server");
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

/// Read one HTTP request (headers + Content-Length body) from `stream`.
fn read_request<R: Read>(stream: &mut R) -> Result<Vec<u8>, ()> {
    let mut request = Vec::new();
    let mut buf = [0u8; 4096];
    let mut expected_total: Option<usize> = None;
    loop {
        match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                request.extend_from_slice(&buf[..n]);
                if expected_total.is_none() {
                    if let Some(pos) = request
                        .windows(4)
                        .position(|window| window == b"\r\n\r\n")
                    {
                        let head = String::from_utf8_lossy(&request[..pos]);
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
                    }
                }
                if let Some(total) = expected_total {
                    if request.len() >= total {
                        break;
                    }
                }
            }
            Err(_) => return Err(()),
        }
    }
    match expected_total {
        Some(_) => Ok(request),
        None => Err(()),
    }
}

/// Spawn a single-connection loopback TLS server. Sends the raw request on the
/// returned channel (`None` when the TLS handshake/read failed on the server
/// side, for example because the client rejected our certificate).
fn spawn_tls_server(
    pki: &TestPki,
) -> (
    u16,
    mpsc::Receiver<Option<Vec<u8>>>,
    thread::JoinHandle<()>,
) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let config = server_config(pki);
    let (tx, rx) = mpsc::channel();
    let handle = thread::spawn(move || {
        let Ok((tcp, _)) = listener.accept() else {
            let _ = tx.send(None);
            return;
        };
        let _ = tcp.set_read_timeout(Some(Duration::from_secs(10)));
        let Ok(conn) = ServerConnection::new(config) else {
            let _ = tx.send(None);
            return;
        };
        let mut stream = StreamOwned::new(conn, tcp);
        match read_request(&mut stream) {
            Ok(request) => {
                let body = "OK";
                let response = format!(
                    "HTTP/1.1 200 OK\r\nETag: \"tls-etag\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(response.as_bytes());
                let _ = stream.flush();
                stream.conn.send_close_notify();
                let _ = stream.flush();
                let _ = stream.conn.complete_io(&mut stream.sock);
                let _ = tx.send(Some(request));
            }
            Err(()) => {
                let _ = tx.send(None);
            }
        }
    });
    (port, rx, handle)
}

fn split_request(request: &[u8]) -> (String, Vec<u8>) {
    let pos = request
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .expect("captured request has header terminator");
    let head = String::from_utf8_lossy(&request[..pos]).into_owned();
    let body = request[pos + 4..].to_vec();
    (head, body)
}

fn header_value<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    head.lines().skip(1).find_map(|line| {
        let (key, value) = line.split_once(':')?;
        if key.trim().eq_ignore_ascii_case(name) {
            Some(value.trim())
        } else {
            None
        }
    })
}

fn tls_config(port: u16) -> S3OutputConfig {
    S3OutputConfig {
        endpoint: format!("https://localhost:{port}"),
        bucket: "tls-bucket".into(),
        access_key: ACCESS_KEY.into(),
        secret_key: SECRET_KEY.into(),
        mode: OutputMode::Push,
        region: "eu-central-1".into(),
    }
}

#[test]
fn https_push_with_trusted_local_ca_sends_verified_sigv4_request() {
    let _lock = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = temp_dir("trusted");
    let pki = generate_pki("ocstream trusted test CA", vec!["localhost"]);
    let ca_path = dir.join("ca.pem");
    fs::write(&ca_path, &pki.ca_pem).unwrap();
    let _env = EnvGuard::set(TLS_CA_FILE_ENV, ca_path.as_os_str());

    let (port, rx, handle) = spawn_tls_server(&pki);
    let config = tls_config(port);
    let body = b"#EXTM3U\n#EXT-X-ENDLIST\n";
    let result = s3push::put_object_with_headers(
        &config,
        "out/cam 1/index.m3u8",
        body,
        &[("content-type", "application/vnd.apple.mpegurl")],
    )
    .expect("trusted TLS push succeeds");

    let captured = rx
        .recv_timeout(Duration::from_secs(10))
        .unwrap()
        .expect("server captured the TLS request");
    handle.join().unwrap();

    let (head, received_body) = split_request(&captured);
    // Request line, path encoding and headers are unchanged from the http path.
    assert_eq!(
        head.lines().next().unwrap(),
        "PUT /tls-bucket/out/cam%201/index.m3u8 HTTP/1.1",
        "{head}"
    );
    assert_eq!(
        header_value(&head, "Host"),
        Some(format!("localhost:{port}").as_str())
    );
    assert_eq!(
        header_value(&head, "Content-Type"),
        Some("application/vnd.apple.mpegurl")
    );
    let authorization = header_value(&head, "Authorization").unwrap();
    assert!(
        authorization.starts_with(&format!(
            "AWS4-HMAC-SHA256 Credential={ACCESS_KEY}/"
        )),
        "{authorization}"
    );
    assert!(authorization.contains("/eu-central-1/s3/aws4_request"), "{authorization}");
    assert!(
        authorization.contains("SignedHeaders=content-type;host;x-amz-content-sha256;x-amz-date"),
        "{authorization}"
    );
    let payload_hash = header_value(&head, "x-amz-content-sha256").unwrap();
    assert_eq!(payload_hash, sigv4::hex_encode(&sigv4::sha256(body)));
    let amz_date = header_value(&head, "x-amz-date").unwrap();
    assert_eq!(received_body, body);

    // Independently recompute the SigV4 signature over the captured request.
    let mut signing = SigningInput::s3_put(
        header_value(&head, "host").unwrap(),
        "/tls-bucket/out/cam%201/index.m3u8",
        ACCESS_KEY,
        SECRET_KEY,
        "eu-central-1",
        payload_hash,
        amz_date,
    );
    signing
        .extra_headers
        .push(("content-type".into(), "application/vnd.apple.mpegurl".into()));
    let expected = sigv4::sign_request(&signing);
    assert_eq!(authorization, expected.authorization);

    assert_eq!(result.status, 200);
    assert_eq!(result.etag.as_deref(), Some("tls-etag"));
    assert_eq!(result.bytes_sent, body.len());
    assert_eq!(result.authorization, authorization);
    assert_eq!(
        result.url,
        format!("https://localhost:{port}/tls-bucket/out/cam%201/index.m3u8")
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn https_push_rejects_untrusted_certificate_chain() {
    let _lock = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = temp_dir("untrusted");
    let trusted = generate_pki("ocstream trusted test CA", vec!["localhost"]);
    let untrusted = generate_pki("ocstream untrusted test CA", vec!["localhost"]);
    let ca_path = dir.join("trusted-ca.pem");
    fs::write(&ca_path, &trusted.ca_pem).unwrap();
    let _env = EnvGuard::set(TLS_CA_FILE_ENV, ca_path.as_os_str());

    let (port, _rx, handle) = spawn_tls_server(&untrusted);
    let config = tls_config(port);
    let err = s3push::put_object(&config, "a.ts", b"payload").unwrap_err();
    handle.join().unwrap();
    match &err {
        PushError::Transport(message) => {
            assert!(message.contains("TLS"), "{message}");
            assert!(
                message.contains("certificate") || message.contains("verification"),
                "{message}"
            );
            assert!(message.contains("UnknownIssuer") || message.contains("invalid peer certificate"), "{message}");
        }
        other => panic!("unexpected error: {other:?}"),
    }
    assert!(!err.is_validation());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn https_push_rejects_hostname_mismatched_certificate() {
    let _lock = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = temp_dir("hostname");
    // Certificate is valid for DNS name `localhost` only (no IP SAN).
    let pki = generate_pki("ocstream hostname test CA", vec!["localhost"]);
    let ca_path = dir.join("ca.pem");
    fs::write(&ca_path, &pki.ca_pem).unwrap();
    let _env = EnvGuard::set(TLS_CA_FILE_ENV, ca_path.as_os_str());

    let (port, _rx, handle) = spawn_tls_server(&pki);
    let mut config = tls_config(port);
    config.endpoint = format!("https://127.0.0.1:{port}");
    let err = s3push::put_object(&config, "a.ts", b"payload").unwrap_err();
    handle.join().unwrap();
    match &err {
        PushError::Transport(message) => {
            assert!(message.contains("TLS"), "{message}");
            assert!(message.contains("hostname"), "{message}");
            assert!(message.contains("127.0.0.1"), "{message}");
        }
        other => panic!("unexpected error: {other:?}"),
    }
    assert!(!err.is_validation());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn https_push_reports_missing_or_invalid_ca_file_as_validation_error() {
    let _lock = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = temp_dir("badca");
    let config = S3OutputConfig {
        endpoint: "https://localhost:1".into(),
        ..tls_config(1)
    };

    let missing = dir.join("does-not-exist.pem");
    {
        let _env = EnvGuard::set(TLS_CA_FILE_ENV, missing.as_os_str());
        let err = s3push::put_object(&config, "a.ts", b"x").unwrap_err();
        assert!(matches!(err, PushError::Validation(_)), "{err:?}");
        assert!(err.is_validation());
        let text = err.to_string();
        assert!(text.contains(TLS_CA_FILE_ENV), "{text}");
        assert!(text.contains("cannot read"), "{text}");
    }

    let empty = dir.join("empty.pem");
    fs::write(&empty, b"not a certificate\n").unwrap();
    {
        let _env = EnvGuard::set(TLS_CA_FILE_ENV, empty.as_os_str());
        let err = s3push::put_object(&config, "a.ts", b"x").unwrap_err();
        assert!(matches!(err, PushError::Validation(_)), "{err:?}");
        let text = err.to_string();
        assert!(text.contains(TLS_CA_FILE_ENV), "{text}");
        assert!(text.contains("no CERTIFICATE"), "{text}");
    }

    let garbage = dir.join("garbage.pem");
    fs::write(&garbage, b"-----BEGIN CERTIFICATE-----\n!!!not-base64!!!\n-----END CERTIFICATE-----\n").unwrap();
    {
        let _env = EnvGuard::set(TLS_CA_FILE_ENV, garbage.as_os_str());
        let err = s3push::put_object(&config, "a.ts", b"x").unwrap_err();
        assert!(matches!(err, PushError::Validation(_)), "{err:?}");
        assert!(err.to_string().contains(TLS_CA_FILE_ENV));
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn push_route_over_https_uses_verified_tls_and_maps_failures_to_502() {
    let _lock = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = temp_dir("route");
    let pki = generate_pki("ocstream route test CA", vec!["localhost"]);
    let ca_path = dir.join("ca.pem");
    fs::write(&ca_path, &pki.ca_pem).unwrap();
    let _env = EnvGuard::set(TLS_CA_FILE_ENV, ca_path.as_os_str());

    let mut state = AppState::new();
    let (port, rx, handle) = spawn_tls_server(&pki);
    let (status, value) = route(
        &mut state,
        "PUT",
        "/api/outputs/config",
        &json!({
            "endpoint": format!("https://localhost:{port}"),
            "bucket": "route-bucket",
            "access_key": ACCESS_KEY,
            "secret_key": SECRET_KEY,
            "mode": "push",
            "region": "us-east-1",
        })
        .to_string(),
    );
    assert_eq!(status, 200, "{value}");

    let body = json!({
        "file_name": "index.m3u8",
        "content_base64": base64_encode(b"#EXTM3U\n#EXT-X-ENDLIST\n"),
        "s3_path": "live/cam1",
    });
    let (status, value) = route(&mut state, "POST", "/api/outputs/push", &body.to_string());
    assert_eq!(status, 200, "{value}");
    assert_eq!(value["ok"], true);
    assert_eq!(value["result"]["status"], 200);
    assert!(value["result"]["url"]
        .as_str()
        .unwrap()
        .starts_with(&format!("https://localhost:{port}/route-bucket/live/cam1/index.m3u8")));
    let captured = rx
        .recv_timeout(Duration::from_secs(10))
        .unwrap()
        .expect("TLS request captured");
    handle.join().unwrap();
    let (head, received) = split_request(&captured);
    assert_eq!(
        head.lines().next().unwrap(),
        "PUT /route-bucket/live/cam1/index.m3u8 HTTP/1.1"
    );
    assert_eq!(header_value(&head, "Content-Type"), Some("application/vnd.apple.mpegurl"));
    assert!(header_value(&head, "Authorization")
        .unwrap()
        .starts_with("AWS4-HMAC-SHA256 Credential="));
    assert_eq!(received, b"#EXTM3U\n#EXT-X-ENDLIST\n");

    // Untrusted certificate through the route maps to 502 with a clear TLS error.
    let untrusted = generate_pki("ocstream other CA", vec!["localhost"]);
    let (bad_port, _bad_rx, bad_handle) = spawn_tls_server(&untrusted);
    let (status, value) = route(
        &mut state,
        "PUT",
        "/api/outputs/config",
        &json!({
            "endpoint": format!("https://localhost:{bad_port}"),
            "bucket": "route-bucket",
            "access_key": ACCESS_KEY,
            "secret_key": SECRET_KEY,
            "mode": "push",
            "region": "us-east-1",
        })
        .to_string(),
    );
    assert_eq!(status, 200, "{value}");
    let (status, value) = route(&mut state, "POST", "/api/outputs/push", &body.to_string());
    bad_handle.join().unwrap();
    assert_eq!(status, 502, "{value}");
    assert_eq!(value["ok"], false);
    let error = value["error"].as_str().unwrap();
    assert!(error.contains("TLS"), "{error}");
    assert!(error.contains("certificate"), "{error}");
    let _ = fs::remove_dir_all(&dir);
}
