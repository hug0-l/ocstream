//! Integration tests for `POST /api/outputs/push`: SigV4-signed HTTP PUT to a
//! local mock S3-compatible TCP server, validation, error mapping and region
//! configuration.

use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ocstream::http::{route, AppState};
use ocstream::sigv4::{self, SigningInput};
use ocstream::ws::base64_encode;
use serde_json::json;

const ACCESS_KEY: &str = "AKIAIOSFODNN7EXAMPLE";
const SECRET_KEY: &str = "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY";

fn temp_dir(tag: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "ocstream-push-{tag}-{}-{stamp}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// Minimal HTTP/1.1 mock server: accepts `requests` connections, captures each
/// raw request (headers + body) and answers 200 with an ETag.
fn spawn_mock_server(requests: usize) -> (String, mpsc::Receiver<Vec<u8>>, thread::JoinHandle<()>) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let addr = listener.local_addr().unwrap();
    let (tx, rx) = mpsc::channel();
    let handle = thread::spawn(move || {
        for _ in 0..requests {
            let (mut stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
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
                    Err(_) => break,
                }
            }
            let _ = tx.send(request);
            let body = "OK";
            let response = format!(
                "HTTP/1.1 200 OK\r\nETag: \"integration-etag\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(response.as_bytes());
            let _ = stream.flush();
        }
    });
    (addr.to_string(), rx, handle)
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

fn configure_outputs(state: &mut AppState, endpoint: &str, region: &str) {
    let body = json!({
        "endpoint": endpoint,
        "bucket": "push-bucket",
        "access_key": ACCESS_KEY,
        "secret_key": SECRET_KEY,
        "mode": "push",
        "region": region,
    });
    let (status, value) = route(
        state,
        "PUT",
        "/api/outputs/config",
        &body.to_string(),
    );
    assert_eq!(status, 200, "configure outputs: {value}");
}

fn closed_local_port() -> u16 {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    port
}

#[test]
fn push_route_uploads_base64_and_file_path_with_valid_sigv4() {
    let dir = temp_dir("ok");
    let (addr, rx, handle) = spawn_mock_server(2);
    let mut state = AppState::new();
    configure_outputs(&mut state, &format!("http://{addr}"), "us-west-2");

    // Config view exposes the configured region.
    let (status, value) = route(&mut state, "GET", "/api/outputs/config", "");
    assert_eq!(status, 200);
    assert_eq!(value["outputs"]["region"], "us-west-2");

    // 1. content_base64 source, explicit object key.
    let manifest = "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:2\n#EXTINF:2.0,\nseg000000.ts\n#EXT-X-ENDLIST\n";
    let body = json!({
        "file_name": "index.m3u8",
        "content_base64": base64_encode(manifest.as_bytes()),
        "object": "live/cam 1/index.m3u8",
    });
    let (status, value) = route(&mut state, "POST", "/api/outputs/push", &body.to_string());
    assert_eq!(status, 200, "push manifest: {value}");
    assert_eq!(value["ok"], true);
    assert_eq!(value["file_name"], "index.m3u8");
    assert_eq!(value["push"]["bucket"], "push-bucket");
    assert_eq!(value["push"]["uploaded"][0], "index.m3u8");
    assert_eq!(value["push"]["failed"].as_array().unwrap().len(), 0);
    assert_eq!(value["push"]["manifestComplete"], true);
    assert_eq!(value["result"]["status"], 200);
    assert_eq!(value["result"]["region"], "us-west-2");
    assert_eq!(value["result"]["key"], "live/cam 1/index.m3u8");
    assert_eq!(value["result"]["bytes_sent"], manifest.len());
    assert_eq!(value["result"]["etag"], "integration-etag");

    // Recorded in AppState via S3PushState.
    let recorded = state.last_push.as_ref().expect("last_push recorded");
    assert_eq!(recorded.uploaded, vec!["index.m3u8".to_string()]);
    assert!(recorded.is_complete());

    let captured = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    let (head, received_body) = split_request(&captured);
    assert_eq!(
        head.lines().next().unwrap(),
        "PUT /push-bucket/live/cam%201/index.m3u8 HTTP/1.1",
        "{head}"
    );
    let authorization = header_value(&head, "Authorization").unwrap();
    assert!(authorization.starts_with("AWS4-HMAC-SHA256 "), "{authorization}");
    assert!(authorization.contains(&format!("Credential={ACCESS_KEY}/")), "{authorization}");
    assert!(authorization.contains("/us-west-2/s3/aws4_request"), "{authorization}");
    assert!(
        authorization.contains("SignedHeaders=content-type;host;x-amz-content-sha256;x-amz-date"),
        "{authorization}"
    );
    assert_eq!(header_value(&head, "Content-Type").unwrap(), "application/vnd.apple.mpegurl");
    assert_eq!(received_body, manifest.as_bytes());

    // Independently recompute the SigV4 signature from the captured request.
    let host = header_value(&head, "host").unwrap();
    let amz_date = header_value(&head, "x-amz-date").unwrap();
    let payload_hash = header_value(&head, "x-amz-content-sha256").unwrap();
    assert_eq!(payload_hash, sigv4::hex_encode(&sigv4::sha256(&received_body)));
    let mut expected_input = SigningInput::s3_put(
        host,
        "/push-bucket/live/cam%201/index.m3u8",
        ACCESS_KEY,
        SECRET_KEY,
        "us-west-2",
        payload_hash,
        amz_date,
    );
    expected_input
        .extra_headers
        .push(("content-type".into(), "application/vnd.apple.mpegurl".into()));
    let expected = sigv4::sign_request(&expected_input);
    assert_eq!(authorization, expected.authorization);
    assert_eq!(value["result"]["authorization"], expected.authorization);

    // 2. path source, object key derived from s3_path + file_name.
    let file_path = dir.join("seg000000.ts");
    let mut segment = vec![0u8; 188];
    segment[0] = 0x47;
    for (index, byte) in segment.iter_mut().enumerate() {
        *byte = (index % 251) as u8;
    }
    segment[0] = 0x47;
    fs::write(&file_path, &segment).unwrap();
    let body = json!({
        "file_name": "seg000000.ts",
        "path": file_path.to_string_lossy(),
        "s3_path": "live/cam1",
    });
    let (status, value) = route(&mut state, "POST", "/api/outputs/push", &body.to_string());
    assert_eq!(status, 200, "push path: {value}");
    assert_eq!(value["push"]["uploaded"][0], "seg000000.ts");
    assert_eq!(value["push"]["s3Path"], "live/cam1/");
    assert_eq!(value["result"]["bytes_sent"], 188);
    let captured = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    let (head, received_body) = split_request(&captured);
    assert_eq!(
        head.lines().next().unwrap(),
        "PUT /push-bucket/live/cam1/seg000000.ts HTTP/1.1"
    );
    assert_eq!(received_body, segment);
    assert!(state
        .last_push
        .as_ref()
        .unwrap()
        .uploaded
        .contains(&"seg000000.ts".to_string()));
    handle.join().unwrap();

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn push_route_returns_clear_errors_for_https_validation_and_transport_failures() {
    let dir = temp_dir("errors");
    let mut state = AppState::new();

    // https endpoint with no reachable TLS listener: a real transport failure
    // (mapped to 502), not a validation error and never a plaintext fallback.
    let tls_port = closed_local_port();
    configure_outputs(&mut state, &format!("https://127.0.0.1:{tls_port}"), "us-east-1");
    let body = json!({"file_name": "a.txt", "content_base64": base64_encode(b"hello")});
    let (status, value) = route(&mut state, "POST", "/api/outputs/push", &body.to_string());
    assert_eq!(status, 502, "{value}");
    assert_eq!(value["ok"], false);
    let error = value["error"].as_str().unwrap();
    assert!(error.contains("transport"), "{error}");
    assert_eq!(value["push"]["uploaded"].as_array().unwrap().len(), 0);
    assert_eq!(value["push"]["attempts"][0]["file"], "a.txt");
    assert_eq!(value["push"]["attempts"][0]["attempts"], 1);

    // Request validation errors never reach the network and return 400.
    configure_outputs(&mut state, "http://127.0.0.1:1", "us-east-1");
    for bad in [
        "",
        "[]",
        r#"{}"#,
        r#"{"content_base64":"aGk="}"#,
        r#"{"file_name":"a.txt"}"#,
        r#"{"file_name":"a.txt","content_base64":"aGk=","path":"x"}"#,
        r#"{"file_name":"a.txt","content_base64":"not base64!!"}"#,
        r#"{"file_name":"a.txt","content_base64":123}"#,
        r#"{"file_name":"a.txt","path":123}"#,
        r#"{"file_name":"a.txt","path":""}"#,
        r#"{"file_name":"a.txt","path":"Z:\\definitely\\missing\\file.bin"}"#,
        r#"{"file_name":"/abs.txt","content_base64":"aGk="}"#,
        r#"{"file_name":"../escape.txt","content_base64":"aGk="}"#,
        r#"{"file_name":"a.txt","content_base64":"aGk=","object":"../bad"}"#,
        r#"{"file_name":"a.txt","content_base64":"aGk=","object":5}"#,
        r#"{"file_name":"a.txt","content_base64":"aGk=","s3_path":"a/../b"}"#,
        r#"{"file_name":"a.txt","content_base64":"aGk=","s3_path":7}"#,
    ] {
        let (status, value) = route(&mut state, "POST", "/api/outputs/push", bad);
        assert_eq!(status, 400, "bad push body {bad:?}: {value}");
        assert!(value["error"].is_string(), "{value}");
        assert!(value["ok"].is_null() || value["ok"] == false, "{value}");
    }

    // Directory path is rejected.
    let dir_body = json!({"file_name": "a.txt", "path": dir.to_string_lossy()});
    let (status, value) = route(&mut state, "POST", "/api/outputs/push", &dir_body.to_string());
    assert_eq!(status, 400, "{value}");
    assert!(value["error"].as_str().unwrap().contains("not a regular file"));

    // Connection refused -> 502 and the failed attempt is recorded.
    let port = closed_local_port();
    configure_outputs(&mut state, &format!("http://127.0.0.1:{port}"), "us-east-1");
    let body = json!({"file_name": "a.txt", "content_base64": base64_encode(b"hello")});
    let (status, value) = route(&mut state, "POST", "/api/outputs/push", &body.to_string());
    assert_eq!(status, 502, "{value}");
    assert_eq!(value["ok"], false);
    assert!(value["error"].as_str().unwrap().contains("transport"));
    assert_eq!(value["push"]["uploaded"].as_array().unwrap().len(), 0);
    assert_eq!(value["push"]["attempts"][0]["file"], "a.txt");
    let recorded = state.last_push.as_ref().unwrap();
    assert!(recorded.uploaded.is_empty());
    assert_eq!(recorded.attempts, vec![("a.txt".to_string(), 1)]);

    // Wrong method on the push route is 405 (known path).
    assert_eq!(route(&mut state, "GET", "/api/outputs/push", "").0, 405);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn outputs_region_is_configurable_defaults_and_survives_regionless_updates() {
    let mut state = AppState::new();

    // Default region.
    let (_, value) = route(&mut state, "GET", "/api/outputs/config", "");
    assert_eq!(value["outputs"]["region"], "us-east-1");
    assert_eq!(state.outputs.region, "us-east-1");

    // Configure a non-default region explicitly.
    let (status, value) = route(
        &mut state,
        "PUT",
        "/api/outputs/config",
        r#"{"endpoint":"http://127.0.0.1:9000","bucket":"b","access_key":"a","secret_key":"s","mode":"push","region":"eu-central-1"}"#,
    );
    assert_eq!(status, 200, "{value}");
    assert_eq!(value["outputs"]["region"], "eu-central-1");

    // A later update from a pre-region client (no `region` key) keeps the region.
    let (status, value) = route(
        &mut state,
        "PUT",
        "/api/outputs/config",
        r#"{"endpoint":"http://127.0.0.1:9001","bucket":"b2","access_key":"a","secret_key":"s","mode":"deploy"}"#,
    );
    assert_eq!(status, 200, "{value}");
    assert_eq!(value["outputs"]["region"], "eu-central-1");
    assert_eq!(state.outputs.bucket, "b2");

    // Explicit region changes are applied; invalid regions are rejected (400).
    let (status, value) = route(
        &mut state,
        "PUT",
        "/api/outputs/config",
        r#"{"endpoint":"http://127.0.0.1:9001","bucket":"b2","access_key":"a","secret_key":"s","mode":"deploy","region":"ap-south-1"}"#,
    );
    assert_eq!(status, 200, "{value}");
    assert_eq!(value["outputs"]["region"], "ap-south-1");
    for bad in [
        r#"{"endpoint":"http://127.0.0.1:9001","bucket":"b2","access_key":"a","secret_key":"s","mode":"deploy","region":""}"#,
        r#"{"endpoint":"http://127.0.0.1:9001","bucket":"b2","access_key":"a","secret_key":"s","mode":"deploy","region":"bad region"}"#,
        r#"{"endpoint":"http://127.0.0.1:9001","bucket":"b2","access_key":"a","secret_key":"s","mode":"deploy","region":7}"#,
    ] {
        let (status, value) = route(&mut state, "PUT", "/api/outputs/config", bad);
        assert_eq!(status, 400, "bad region body {bad:?}: {value}");
        assert!(value["error"].as_str().unwrap().contains("region"));
    }
    assert_eq!(state.outputs.region, "ap-south-1");
}
