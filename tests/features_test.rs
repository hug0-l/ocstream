//! End-to-end feature tests for the specimen-gap round:
//! real per-channel ffmpeg HLS media pipeline, fMP4 preview init replay and
//! subscriber auto-close, SNMPv2c UDP agent over the configured OID map, and
//! REST `token` GUID authentication with a persisted user store.

use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ocstream::channel::ChannelManager;
use ocstream::http::{route, route_http_with_headers, AppState, ResponseBody};
use serde_json::{json, Value};

fn ocstream_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_ocstream"))
}

fn temp_dir(tag: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "ocstream-features-{tag}-{}-{stamp}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn pid_is_alive(pid: u32) -> bool {
    #[cfg(windows)]
    {
        let filter = format!("PID eq {pid}");
        let output = Command::new("tasklist")
            .args(["/FI", &filter, "/FO", "CSV", "/NH"])
            .output()
            .expect("tasklist runs");
        let text = String::from_utf8_lossy(&output.stdout);
        let wanted = pid.to_string();
        text.lines().any(|line| {
            line.split(',')
                .nth(1)
                .map(|field| field.trim().trim_matches('"') == wanted)
                .unwrap_or(false)
        })
    }
    #[cfg(not(windows))]
    {
        Command::new("sh")
            .arg("-c")
            .arg(format!("kill -0 {pid} 2>/dev/null"))
            .status()
            .map(|status| status.success())
            .unwrap_or(false)
    }
}

fn wait_for<F: FnMut() -> bool>(mut probe: F, timeout: Duration) -> bool {
    let start = Instant::now();
    loop {
        if probe() {
            return true;
        }
        if start.elapsed() >= timeout {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn wait_dead(pid: u32, timeout: Duration) -> bool {
    wait_for(|| !pid_is_alive(pid), timeout)
}

fn state_with_real_workers() -> AppState {
    let mut state = AppState::new();
    state.channels = ChannelManager::new().with_worker_exe(ocstream_bin());
    state
}

fn http_with_headers(
    state: &mut AppState,
    method: &str,
    path: &str,
    body: &str,
    headers: &[(&str, &str)],
) -> ocstream::HttpResponse {
    let owned: Vec<(String, String)> = headers
        .iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect();
    route_http_with_headers(state, method, path, body, &owned)
}

/// Send one raw HTTP request through `handle_connection` and return the raw
/// response text.
fn raw_request(state: AppState, request: &str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = std::thread::spawn(move || {
        let mut state = state;
        let (stream, _) = listener.accept().unwrap();
        ocstream::http::handle_connection(stream, &mut state);
    });
    let mut stream = TcpStream::connect(addr).unwrap();
    stream.write_all(request.as_bytes()).unwrap();
    let mut response = Vec::new();
    stream.read_to_end(&mut response).unwrap();
    handle.join().unwrap();
    String::from_utf8(response).unwrap()
}

fn split_raw_http(raw: &str) -> (u16, String, String) {
    let (head, body) = raw.split_once("\r\n\r\n").expect("header terminator");
    let status: u16 = head
        .lines()
        .next()
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    (status, head.to_ascii_lowercase(), body.to_string())
}

/* ------------------------------------------------------------------------- */
/* 1. Per-channel media pipeline                                             */
/* ------------------------------------------------------------------------- */

#[test]
fn channel_start_spawns_ffmpeg_hls_pipeline_and_stop_kills_it() {
    let dir = temp_dir("pipeline");
    let out = dir.join("ch1");
    let mut state = state_with_real_workers();

    // A channel without source_url starts normally with no media pipeline.
    let (status, value) = route(
        &mut state,
        "POST",
        "/api/channels",
        r#"{"name":"Plain","source":"sdi://1"}"#,
    );
    assert_eq!(status, 201, "{value}");
    let (status, value) = route(&mut state, "POST", "/api/channels/1/start", "");
    assert_eq!(status, 200, "{value}");
    assert_eq!(value["pipeline"]["configured"], false);
    assert_eq!(value["pipeline"]["running"], false);

    // Configured channel: start spawns the ffmpeg HLS segmenter child.
    let create = json!({
        "name": "Live HLS",
        "source": "lavfi",
        "source_url": "lavfi:testsrc2=size=160x90:rate=25",
        "output_dir": out.to_string_lossy(),
        "segment_secs": 1,
    });
    let (status, value) = route(&mut state, "POST", "/api/channels", &create.to_string());
    assert_eq!(status, 201, "{value}");
    assert_eq!(value["channel"]["source_url"], "lavfi:testsrc2=size=160x90:rate=25");
    assert_eq!(value["channel"]["segment_secs"], 1);

    // Invalid segment_secs is rejected before touching the channel.
    let (status, _) = route(
        &mut state,
        "PUT",
        "/api/channels/2",
        r#"{"segment_secs": 99}"#,
    );
    assert_eq!(status, 400);

    let (status, value) = route(&mut state, "POST", "/api/channels/2/start", "");
    assert_eq!(status, 200, "{value}");
    assert_eq!(value["state"], "Recording");
    assert_eq!(value["pipeline"]["configured"], true);
    assert_eq!(value["pipeline"]["running"], true);
    let pid = value["pipeline"]["pid"].as_u64().expect("ffmpeg pid") as u32;
    assert!(pid > 0);
    assert!(pid_is_alive(pid), "ffmpeg child {pid} should be running");
    assert_eq!(value["workers"].as_array().unwrap().len(), 3);
    let worker_pid = |kind: &str| -> u32 {
        value["workers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["kind"] == kind)
            .and_then(|row| row["pid"].as_u64())
            .unwrap_or_else(|| panic!("running {kind} worker pid")) as u32
    };
    let program_pid = worker_pid("program");
    let encode_pid = worker_pid("encode");
    let preview_pid = worker_pid("preview");
    assert!(pid_is_alive(program_pid) && pid_is_alive(encode_pid) && pid_is_alive(preview_pid));

    // Real playlist + segments appear on disk.
    let playlist = out.join("index.m3u8");
    assert!(
        wait_for(
            || {
                playlist.is_file()
                    && fs::read_to_string(&playlist)
                        .map(|text| text.contains("#EXTM3U") && text.contains("#EXTINF"))
                        .unwrap_or(false)
            },
            Duration::from_secs(30)
        ),
        "index.m3u8 was not written under {}",
        out.display()
    );
    let mut segments: Vec<String> = fs::read_dir(&out)
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with("seg") && name.ends_with(".ts"))
        .collect();
    segments.sort();
    assert!(!segments.is_empty(), "expected real TS segments");
    let seg_path = out.join(&segments[0]);
    assert!(fs::metadata(&seg_path).unwrap().len() > 188, "segment has MPEG-TS packets");

    // GET /api/pipelines reports the running child and its files.
    let (status, value) = route(&mut state, "GET", "/api/pipelines", "");
    assert_eq!(status, 200);
    let pipelines = value["pipelines"].as_array().unwrap();
    let row = pipelines
        .iter()
        .find(|row| row["channel_id"] == 2)
        .expect("channel 2 pipeline row");
    assert_eq!(row["running"], true);
    assert_eq!(row["pid"], pid);
    assert_eq!(row["playlist_exists"], true);
    assert!(!row["segments"].as_array().unwrap().is_empty());

    // Stop terminates the segmenter and the program/preview workers while the
    // encode worker keeps draining.
    let (status, value) = route(&mut state, "POST", "/api/channels/2/stop", "");
    assert_eq!(status, 200, "{value}");
    assert_eq!(value["state"], "Pending");
    assert_eq!(value["pipeline"]["running"], false);
    assert!(value["pipeline"]["pid"].is_null());
    assert_eq!(value["pipeline"]["configured"], true);
    assert!(wait_dead(pid, Duration::from_secs(10)), "ffmpeg pid {pid} should be dead after stop");
    assert!(wait_dead(program_pid, Duration::from_secs(10)));
    assert!(wait_dead(preview_pid, Duration::from_secs(10)));
    assert!(pid_is_alive(encode_pid), "encode drains while Pending");

    // Complete stops the encode worker too and leaves no pipeline child.
    let (status, value) = route(&mut state, "POST", "/api/channels/2/complete", "");
    assert_eq!(status, 200, "{value}");
    assert_eq!(value["state"], "Complete");
    assert!(wait_dead(encode_pid, Duration::from_secs(10)));
    assert!(!pid_is_alive(pid));

    // Complete transition from Waiting (channel 1) leaves no runaway children.
    let (status, _) = route(&mut state, "POST", "/api/channels/1/start", "");
    assert_eq!(status, 409);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn media_pipeline_segments_looped_generated_ts_through_http_route() {
    let dir = temp_dir("pipeline-ts");
    let src = dir.join("src.ts");
    let status = Command::new(std::env::var("FFMPEG_BIN").unwrap_or_else(|_| "ffmpeg".into()))
        .args([
            "-hide_banner", "-loglevel", "error", "-y",
            "-f", "lavfi", "-i", "testsrc2=size=160x90:rate=25:duration=2",
            "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000:duration=2",
            "-c:v", "mpeg2video", "-c:a", "mp2", "-f", "mpegts",
        ])
        .arg(&src)
        .status()
        .expect("ffmpeg available");
    assert!(status.success());
    let out = dir.join("ch");
    let mut state = state_with_real_workers();
    let create = json!({
        "name": "Looped TS",
        "source": "ts",
        "source_url": src.to_string_lossy(),
        "output_dir": out.to_string_lossy(),
        "segment_secs": 1,
    });
    assert_eq!(route(&mut state, "POST", "/api/channels", &create.to_string()).0, 201);
    let (status, value) = route(&mut state, "POST", "/api/channels/1/start", "");
    assert_eq!(status, 200, "{value}");
    let pid = value["pipeline"]["pid"].as_u64().unwrap() as u32;
    let playlist = out.join("index.m3u8");
    assert!(
        wait_for(
            || {
                playlist.is_file()
                    && fs::read_to_string(&playlist)
                        .map(|text| text.matches("#EXTINF").count() >= 1)
                        .unwrap_or(false)
            },
            Duration::from_secs(30)
        ),
        "looped file source did not produce a live playlist"
    );
    // Remove kills the pipeline child and its workers.
    let (status, value) = route(&mut state, "POST", "/api/channels/1/stop", "");
    assert_eq!(status, 200, "{value}");
    assert!(wait_dead(pid, Duration::from_secs(10)));
    let _ = fs::remove_dir_all(&dir);
}

/* ------------------------------------------------------------------------- */
/* 2. Preview fMP4 replay + subscriber auto-close                            */
/* ------------------------------------------------------------------------- */

fn boxed(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let size = (8 + payload.len()) as u32;
    let mut out = size.to_be_bytes().to_vec();
    out.extend_from_slice(kind);
    out.extend_from_slice(payload);
    out
}

fn sample_fmp4() -> Vec<u8> {
    let mut stream = boxed(b"ftyp", b"isom\0\0\0\0isom");
    let mut moov_payload = vec![0u8; 40];
    moov_payload[0..4].copy_from_slice(b"mvhd");
    stream.extend_from_slice(&boxed(b"moov", &moov_payload));
    stream.extend_from_slice(&boxed(b"moof", b"fragment"));
    stream.extend_from_slice(&boxed(b"mdat", b"payload-bytes"));
    stream
}

fn hex_encode(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn hex_decode(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}

#[test]
fn preview_replay_endpoint_patches_init_from_hex_base64_and_path() {
    let dir = temp_dir("preview");
    let mut state = AppState::new();
    let stream = sample_fmp4();
    let stream_hex = hex_encode(&stream);
    let stream_b64 = ocstream::cred_store::base64_encode(&stream);

    // data_hex + duration + identifier/context framing.
    let body = json!({
        "data_hex": stream_hex,
        "duration": 4321,
        "identifier": "0102030405060708090a0b0c0d0e0f10",
        "context": "1112131415161718191a1b1c1d1e1f20",
    });
    let (status, value) = route(&mut state, "POST", "/api/preview/replay", &body.to_string());
    assert_eq!(status, 200, "{value}");
    assert_eq!(value["ok"], true);
    assert_eq!(value["duration"], 4321);
    assert_eq!(value["patched_offset"], 32);
    assert_eq!(value["has_ftyp"], true);
    assert_eq!(value["has_moov"], true);
    let init = hex_decode(value["init_hex"].as_str().unwrap());
    let init_b64 = ocstream::cred_store::base64_decode(value["init_base64"].as_str().unwrap()).unwrap();
    assert_eq!(init, init_b64);
    assert_eq!(&init[4..8], b"ftyp");
    assert_eq!(&init[32..36], &4321u32.to_be_bytes());
    assert!(!init.windows(4).any(|w| w == b"moof"), "fragments are not part of init replay");
    assert!(!init.windows(4).any(|w| w == b"mdat"));
    assert_eq!(value["length"], init.len());
    let frame = ocstream::cred_store::base64_decode(value["frame_base64"].as_str().unwrap()).unwrap();
    assert_eq!(frame.len(), 32 + init.len());
    let (id, ctx, payload) = ocstream::preview::parse_binary(&frame).unwrap();
    assert_eq!(id, [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16]);
    assert_eq!(ctx[0], 0x11);
    assert_eq!(payload, init.as_slice());

    // data_base64 with default duration 0.
    let body = json!({ "data_base64": stream_b64 });
    let (status, value) = route(&mut state, "POST", "/api/preview/replay", &body.to_string());
    assert_eq!(status, 200, "{value}");
    assert_eq!(value["duration"], 0);
    assert_eq!(&hex_decode(value["init_hex"].as_str().unwrap())[32..36], &[0, 0, 0, 0]);

    // File path input.
    let path = dir.join("live.fmp4");
    fs::write(&path, &stream).unwrap();
    let body = json!({ "path": path.to_string_lossy(), "duration": 777 });
    let (status, value) = route(&mut state, "POST", "/api/preview/replay", &body.to_string());
    assert_eq!(status, 200, "{value}");
    assert_eq!(&hex_decode(value["init_hex"].as_str().unwrap())[32..36], &777u32.to_be_bytes());

    // Error cases.
    let (status, _) = route(&mut state, "POST", "/api/preview/replay", "{}");
    assert_eq!(status, 400);
    let (status, _) = route(&mut state, "POST", "/api/preview/replay", r#"{"path":"Z:/missing/nope.fmp4"}"#);
    assert_eq!(status, 400);
    let (status, _) = route(
        &mut state,
        "POST",
        "/api/preview/replay",
        &json!({"data_hex": hex_encode(&boxed(b"moof", b"only-fragment"))}).to_string(),
    );
    assert_eq!(status, 400);
    let (status, _) = route(&mut state, "GET", "/api/preview/replay", "");
    assert_eq!(status, 405);

    // Runtime-only: replay never writes persisted state fields.
    let persist = state.to_persist_json();
    assert!(persist.get("preview_subscribers").is_none());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn preview_subscriber_auto_closes_after_300_empty_polls() {
    let mut state = AppState::new();
    let (status, value) = route(&mut state, "POST", "/api/preview/subscribers", r#"{"id":"sub-a"}"#);
    assert_eq!(status, 201, "{value}");
    assert_eq!(value["subscriber"]["id"], "sub-a");
    assert_eq!(value["subscriber"]["empty_polls"], 0);
    assert_eq!(value["subscriber"]["closed"], false);
    // Duplicate id -> 409; invalid id -> 400.
    assert_eq!(route(&mut state, "POST", "/api/preview/subscribers", r#"{"id":"sub-a"}"#).0, 409);
    assert_eq!(route(&mut state, "POST", "/api/preview/subscribers", r#"{"id":"bad id!"}"#).0, 400);
    assert_eq!(route(&mut state, "POST", "/api/preview/subscribers/pollme/poll", "").0, 404);

    // Data resets the empty counter.
    for _ in 0..10 {
        let (status, value) = route(&mut state, "POST", "/api/preview/subscribers/sub-a/poll", r#"{"saw_data":true}"#);
        assert_eq!(status, 200);
        assert_eq!(value["empty_polls"], 0);
    }
    for i in 1..=300u32 {
        let (status, value) = route(&mut state, "POST", "/api/preview/subscribers/sub-a/poll", "");
        assert_eq!(status, 200);
        assert_eq!(value["empty_polls"], i);
        assert_eq!(value["closed"], false, "poll {i} must stay open");
        assert_eq!(value["auto_closed"], false);
    }
    // 301st empty poll auto-closes the subscription.
    let (status, value) = route(&mut state, "POST", "/api/preview/subscribers/sub-a/poll", r#"{"saw_data":false}"#);
    assert_eq!(status, 200);
    assert_eq!(value["closed"], true);
    assert_eq!(value["auto_closed"], true);
    // Once closed it stays closed and does not reset on data.
    let (_, value) = route(&mut state, "POST", "/api/preview/subscribers/sub-a/poll", r#"{"saw_data":true}"#);
    assert_eq!(value["closed"], true);
    assert_eq!(value["auto_closed"], false);

    // Auto-generated id + list + delete.
    let (status, value) = route(&mut state, "POST", "/api/preview/subscribers", "");
    assert_eq!(status, 201);
    let auto_id = value["subscriber"]["id"].as_str().unwrap().to_string();
    assert_eq!(auto_id, "preview-1");
    let (status, value) = route(&mut state, "GET", "/api/preview/subscribers", "");
    assert_eq!(status, 200);
    assert_eq!(value["empty_poll_limit"], 300);
    assert_eq!(value["subscribers"].as_array().unwrap().len(), 2);
    let row = value["subscribers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == "sub-a")
        .unwrap();
    assert_eq!(row["closed"], true);
    assert_eq!(row["empty_polls"], 301);
    assert_eq!(route(&mut state, "DELETE", "/api/preview/subscribers/sub-a", "").0, 200);
    assert_eq!(route(&mut state, "DELETE", "/api/preview/subscribers/sub-a", "").0, 404);
    let (_, value) = route(&mut state, "POST", &format!("/api/preview/subscribers/{auto_id}/poll"), r#"{"saw_data":true}"#);
    assert_eq!(value["closed"], false);
}

/* ------------------------------------------------------------------------- */
/* 3. SNMPv2c UDP agent via HTTP API                                         */
/* ------------------------------------------------------------------------- */

#[test]
fn snmp_agent_api_starts_loopback_udp_agent_answer_get_getnext_and_stops() {
    use ocstream::snmp_agent::{build_get_next_request, build_get_request, parse_message, PDU_RESPONSE, VarBindValue};

    let mut state = AppState::new();
    // One channel so channel_count is non-zero.
    assert_eq!(
        route(&mut state, "POST", "/api/channels", r#"{"name":"News","source":"sdi://1"}"#).0,
        201
    );

    // Invalid bind address is rejected as 400 and nothing starts.
    let (status, value) = route(
        &mut state,
        "POST",
        "/api/snmp/agent/start",
        r#"{"bind":"not-an-address","community":"public"}"#,
    );
    assert_eq!(status, 400, "{value}");
    assert_eq!(route(&mut state, "GET", "/api/snmp/agent", "").1["running"], false);

    // Start on an ephemeral loopback port with a custom community.
    let (status, value) = route(
        &mut state,
        "POST",
        "/api/snmp/agent/start",
        r#"{"bind":"127.0.0.1:0","community":"lab-view"}"#,
    );
    assert_eq!(status, 200, "{value}");
    assert_eq!(value["running"], true);
    assert_eq!(value["started"], true);
    let bound_text = value["bound"].as_str().expect("bound address").to_string();
    let bound: std::net::SocketAddr = bound_text.parse().unwrap();
    assert_eq!(bound.ip().to_string(), "127.0.0.1");
    assert_ne!(bound.port(), 0);
    assert_eq!(value["config"]["bind"], "127.0.0.1:0");
    assert_eq!(value["config"]["community"], "lab-view");
    assert_eq!(value["scalars"]["product_name"]["value"], "OpenCapture Stream");
    assert_eq!(value["scalars"]["channel_count"]["value"], "1");
    assert_eq!(value["scalar_instances"].as_array().unwrap().len(), 6);

    let client = UdpSocket::bind("127.0.0.1:0").unwrap();
    client.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    let map = ocstream::OidMap::placeholder();
    let name_oid = map.get("product_name").unwrap().to_string();
    let count_oid = ocstream::snmp_agent::instance_oid(map.get("channel_count").unwrap());

    // GET product_name (base OID) and channel_count.0 instance.
    let req = build_get_request("lab-view", 501, &[&name_oid, &count_oid]).unwrap();
    client.send_to(&req, bound).unwrap();
    let mut buf = [0u8; 4096];
    let (n, from) = client.recv_from(&mut buf).expect("GET response over UDP");
    assert_eq!(from, bound);
    let msg = parse_message(&buf[..n]).unwrap();
    assert_eq!(msg.pdu_tag, PDU_RESPONSE);
    assert_eq!(msg.community, "lab-view");
    assert_eq!(msg.request_id, 501);
    assert_eq!(msg.varbinds.len(), 2);
    assert_eq!(msg.varbinds[0].oid, name_oid);
    assert_eq!(msg.varbinds[0].value.as_text().unwrap(), "OpenCapture Stream");
    assert_eq!(msg.varbinds[1].oid, count_oid);
    assert_eq!(msg.varbinds[1].value.as_text().unwrap(), "1");

    // GETNEXT from the enterprise base walks to the first configured scalar.
    let next_req = build_get_next_request("lab-view", 502, &[&map.enterprise_base]).unwrap();
    client.send_to(&next_req, bound).unwrap();
    let (n, _) = client.recv_from(&mut buf).expect("GETNEXT response over UDP");
    let next_msg = parse_message(&buf[..n]).unwrap();
    assert_eq!(next_msg.varbinds[0].oid, ocstream::snmp_agent::instance_oid(&name_oid));
    assert_eq!(next_msg.varbinds[0].value.as_text().unwrap(), "OpenCapture Stream");

    // Full GETNEXT walk yields the six configured scalar instances in order and
    // then endOfMibView.
    let mut oid = map.enterprise_base.clone();
    let mut walked = Vec::new();
    for i in 0..12 {
        let req = build_get_next_request("lab-view", 600 + i, &[&oid]).unwrap();
        client.send_to(&req, bound).unwrap();
        let (n, _) = client.recv_from(&mut buf).unwrap();
        let msg = parse_message(&buf[..n]).unwrap();
        let vb = &msg.varbinds[0];
        if vb.value == VarBindValue::EndOfMibView {
            break;
        }
        walked.push(vb.oid.clone());
        oid = vb.oid.clone();
    }
    assert_eq!(walked.len(), 6, "{walked:?}");
    assert_eq!(walked, ocstream::snmp_agent::AgentView::from_oid_map(&map).scalar_instance_oids());

    // Wrong community is dropped silently.
    let bad = build_get_request("public", 503, &[&name_oid]).unwrap();
    client.send_to(&bad, bound).unwrap();
    client.set_read_timeout(Some(Duration::from_millis(350))).unwrap();
    assert!(client.recv_from(&mut buf).is_err());

    // Adding a channel refreshes the live view served by the running agent.
    assert_eq!(
        route(&mut state, "POST", "/api/channels", r#"{"name":"Sports","source":"sdi://2"}"#).0,
        201
    );
    client.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    let req = build_get_request("lab-view", 504, &[&count_oid]).unwrap();
    client.send_to(&req, bound).unwrap();
    let (n, _) = client.recv_from(&mut buf).unwrap();
    let msg = parse_message(&buf[..n]).unwrap();
    assert_eq!(msg.varbinds[0].value.as_text().unwrap(), "2");

    // Status route reports running state and counters.
    let (status, value) = route(&mut state, "GET", "/api/snmp/agent", "");
    assert_eq!(status, 200);
    assert_eq!(value["running"], true);
    assert_eq!(value["bound"], bound_text);
    let stats = &value["stats"];
    assert!(stats["received"].as_u64().unwrap() >= 10);
    assert!(stats["get_requests"].as_u64().unwrap() >= 2);
    assert!(stats["getnext_requests"].as_u64().unwrap() >= 7);
    assert_eq!(stats["bad_community"], 1);
    assert_eq!(stats["dropped"], 1);
    assert_eq!(stats["malformed"], 0);

    // Stop closes the UDP agent.
    let (status, value) = route(&mut state, "POST", "/api/snmp/agent/stop", "");
    assert_eq!(status, 200, "{value}");
    assert_eq!(value["running"], false);
    assert!(value["bound"].is_null());
    assert_eq!(value["stopped"], true);
    // Restart then drop state entirely: Drop must stop the agent thread too.
    let (status, value) = route(&mut state, "POST", "/api/snmp/agent/start", "");
    assert_eq!(status, 200, "{value}");
    assert_eq!(value["running"], true);
    assert_eq!(value["config"]["community"], "lab-view");
    drop(state);
}

/* ------------------------------------------------------------------------- */
/* 4. REST token auth + user store                                           */
/* ------------------------------------------------------------------------- */

#[test]
fn users_and_require_api_token_enforce_exact_401_body() {
    let mut state = AppState::new();
    // Default: auth disabled, existing behaviour preserved.
    let (status, value) = route(&mut state, "GET", "/api/auth", "");
    assert_eq!(status, 200);
    assert_eq!(value["require_api_token"], false);
    let response = http_with_headers(&mut state, "GET", "/api/channels", "", &[]);
    assert_eq!(response.status, 200);
    // Enabling requires a boolean and persists in the state document.
    assert_eq!(route(&mut state, "POST", "/api/auth", "{}").0, 400);
    assert_eq!(route(&mut state, "POST", "/api/auth", r#"{"require_api_token":"yes"}"#).0, 400);

    // User validation messages match the studied AddUser checks.
    let (status, value) = route(&mut state, "POST", "/api/users", "");
    assert_eq!(status, 400);
    assert_eq!(value["error"], "User details required.");
    let (status, value) = route(&mut state, "POST", "/api/users", r#"{"password":"x"}"#);
    assert_eq!(status, 400);
    assert_eq!(value["error"], "User name required.");
    let (status, value) = route(&mut state, "POST", "/api/users", r#"{"name":"admin"}"#);
    assert_eq!(status, 400);
    assert_eq!(value["error"], "Password required.");

    // Create an Administrator (default role) and a Viewer.
    let (status, value) = route(&mut state, "POST", "/api/users", r#"{"user_name":"admin","password":"live!"}"#);
    assert_eq!(status, 201, "{value}");
    let admin_id = value["identifier"].as_str().unwrap().to_string();
    assert_eq!(value["name"], "admin");
    assert_eq!(value["description"], "Administrator");
    assert!(value["user"]["permissions"].as_array().unwrap().contains(&json!("ApiAccess")));
    assert!(!value.to_string().contains("password_hash"));
    assert!(ocstream::users::parse_guid(&admin_id).is_some());
    let (status, _) = route(&mut state, "POST", "/api/users", r#"{"name":"admin","password":"again"}"#);
    assert_eq!(status, 409);
    let (status, value) = route(
        &mut state,
        "POST",
        "/api/users",
        r#"{"name":"viewer","password":"pw","role":"Viewer"}"#,
    );
    assert_eq!(status, 201, "{value}");
    let viewer_id = value["identifier"].as_str().unwrap().to_string();
    assert!(!value["user"]["permissions"].as_array().unwrap().contains(&json!("ApiAccess")));

    // Enable token auth.
    let (status, value) = route(&mut state, "POST", "/api/auth", r#"{"require_api_token":true}"#);
    assert_eq!(status, 200, "{value}");
    assert_eq!(value["effective_require_api_token"], true);

    let expected_body = "Unauthorized. To get authorization, see <host>:18000/Help";
    // Missing / malformed / unknown / unprivileged tokens all get the exact 401.
    for headers in [
        vec![],
        vec![("token", "not-a-guid")],
        vec![("token", "3f2504e0-4f89-41d3-9a0c-0305e82c3301")],
        vec![("token", viewer_id.as_str())],
    ] {
        let response = http_with_headers(&mut state, "GET", "/api/channels", "", &headers);
        assert_eq!(response.status, 401, "headers {headers:?}");
        assert_eq!(response.body, ResponseBody::Text(expected_body.to_string()));
        // Mutating and command routes are protected too.
        let response = http_with_headers(&mut state, "POST", "/api/channels", r#"{"name":"X","source":"y"}"#, &headers);
        assert_eq!(response.status, 401);
        let response = http_with_headers(&mut state, "POST", "/api/command", r#"{"command":"GetChannels"}"#, &headers);
        assert_eq!(response.status, 401);
    }
    // Public GET /api/auth stays reachable without a token; non-API /health too.
    assert_eq!(http_with_headers(&mut state, "GET", "/api/auth", "", &[]).status, 200);
    assert_eq!(http_with_headers(&mut state, "GET", "/health", "", &[]).status, 200);
    // POST /api/auth is protected once enabled.
    assert_eq!(
        http_with_headers(&mut state, "POST", "/api/auth", r#"{"require_api_token":false}"#, &[]).status,
        401
    );

    // A valid Administrator GUID token (header name case-insensitive) is accepted,
    // including upper-case GUID form.
    let response = http_with_headers(&mut state, "GET", "/api/channels", "", &[("token", admin_id.as_str())]);
    assert_eq!(response.status, 200);
    assert!(matches!(response.body, ResponseBody::Json(ref value) if value["channels"].is_array()));
    let upper = admin_id.to_uppercase();
    let response = http_with_headers(&mut state, "GET", "/api/users", "", &[("Token", upper.as_str())]);
    assert_eq!(response.status, 200);
    // New users can be created with the admin token; the default role has access.
    let response = http_with_headers(
        &mut state,
        "POST",
        "/api/users",
        r#"{"name":"automation","password":"pw","permissions":["ApiAccess"]}"#,
        &[("token", admin_id.as_str())],
    );
    assert_eq!(response.status, 201);
    // Disabling auth with the admin token restores open access.
    let response = http_with_headers(
        &mut state,
        "POST",
        "/api/auth",
        r#"{"require_api_token":false}"#,
        &[("token", admin_id.as_str())],
    );
    assert_eq!(response.status, 200);
    assert_eq!(http_with_headers(&mut state, "GET", "/api/channels", "", &[]).status, 200);
}

#[test]
fn auth_401_is_exact_over_real_tcp_and_state_persists_users() {
    let dir = temp_dir("auth");
    let path = dir.join("state.json");
    let mut state = AppState::new().with_state_path(&path);
    let (status, value) = route(&mut state, "POST", "/api/users", r#"{"name":"admin","password":"live!"}"#);
    assert_eq!(status, 201, "{value}");
    let admin_id = value["identifier"].as_str().unwrap().to_string();
    assert_eq!(route(&mut state, "POST", "/api/auth", r#"{"require_api_token":true}"#).0, 200);

    // 401 over a real HTTP connection: status line + exact body bytes.
    let raw = raw_request(
        state.clone(),
        "GET /api/channels HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
    );
    let (status, head, body) = split_raw_http(&raw);
    assert_eq!(status, 401);
    assert!(head.starts_with("http/1.1 401 unauthorized"), "{head}");
    assert_eq!(body, "Unauthorized. To get authorization, see <host>:18000/Help");
    assert!(head.contains(&format!("content-length: {}", body.len())));

    // Authorized request over real HTTP with the GUID in `token`.
    let raw = raw_request(
        state.clone(),
        &format!(
            "GET /api/channels HTTP/1.1\r\nHost: 127.0.0.1\r\ntoken: {admin_id}\r\nConnection: close\r\n\r\n"
        ),
    );
    let (status, _, body) = split_raw_http(&raw);
    assert_eq!(status, 200);
    let value: Value = serde_json::from_str(&body).unwrap();
    assert!(value["channels"].is_array());

    // Persisted state reloads users and the auth setting.
    let on_disk: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(on_disk["auth"]["require_api_token"], true);
    assert_eq!(on_disk["users"].as_array().unwrap().len(), 1);
    assert!(on_disk["users"][0]["password_hash"].as_str().unwrap().contains(':'));
    let loaded = AppState::load_or_new(&path).unwrap();
    assert_eq!(loaded.auth.require_api_token, true);
    assert_eq!(loaded.users.len(), 1);
    assert!(matches!(
        loaded.users.authorize_token(&admin_id),
        ocstream::TokenAuth::Authorized(user) if user.name == "admin"
    ));
    // Old state documents without users/auth still load with defaults.
    let mut legacy = AppState::new().to_persist_json();
    legacy.as_object_mut().unwrap().remove("users");
    legacy.as_object_mut().unwrap().remove("auth");
    let legacy_state = AppState::from_persist_json(&legacy).unwrap();
    assert!(!legacy_state.auth.require_api_token);
    assert!(legacy_state.users.is_empty());

    let _ = fs::remove_dir_all(&dir);
}

/* ------------------------------------------------------------------------- */
/* 5. Push queue scheduler endpoint                                          */
/* ------------------------------------------------------------------------- */

#[test]
fn push_queue_endpoint_drains_manifest_directory_with_policy_and_gzip() {
    use std::sync::mpsc;

    // Loopback S3 stand-in: accepts the expected PUTs and records them.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, rx) = mpsc::channel::<(String, String, Vec<u8>)>();
    let server = std::thread::spawn(move || {
        for _ in 0..3 {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            let mut buf = Vec::new();
            let mut tmp = [0u8; 4096];
            let mut header_end = None;
            let mut content_length = 0usize;
            loop {
                let n = stream.read(&mut tmp).unwrap_or(0);
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&tmp[..n]);
                if header_end.is_none() {
                    if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        header_end = Some(pos + 4);
                        let head = String::from_utf8_lossy(&buf[..pos]).to_ascii_lowercase();
                        for line in head.lines() {
                            if let Some(value) = line.strip_prefix("content-length:") {
                                content_length = value.trim().parse().unwrap_or(0);
                            }
                        }
                    }
                }
                if let Some(end) = header_end {
                    if buf.len() >= end + content_length {
                        break;
                    }
                }
            }
            let end = header_end.unwrap_or(0);
            let head = String::from_utf8_lossy(&buf[..end]).to_string();
            let path = head
                .lines()
                .next()
                .and_then(|line| line.split_whitespace().nth(1))
                .unwrap_or("")
                .to_string();
            let _ = tx.send((head.to_ascii_lowercase(), path, buf[end..].to_vec()));
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            let _ = stream.flush();
        }
    });

    let mut state = AppState::new();
    let dir = temp_dir("pushq");
    fs::create_dir_all(dir.join("v1")).unwrap();
    fs::write(dir.join("v1/seg000000.ts"), vec![0x47u8; 188 * 2]).unwrap();
    fs::write(dir.join("v1/index.m3u8"), "#EXTM3U\n#EXTINF:2,\nseg000000.ts\n").unwrap();
    fs::write(dir.join("master.m3u8"), "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1\nv1/index.m3u8\n").unwrap();

    // Invalid dir is rejected; output config is validated.
    let (status, _) = route(&mut state, "POST", "/api/push/queue/process", r#"{"dir":"Z:/no/such/dir"}"#);
    assert_eq!(status, 400);
    let saved_outputs = state.outputs.clone();
    state.outputs.bucket = String::new();
    let (status, _) = route(
        &mut state,
        "POST",
        "/api/push/queue/process",
        &json!({"dir": dir.to_string_lossy()}).to_string(),
    );
    assert_eq!(status, 400, "outputs validation failure surfaces as 400");
    state.outputs = saved_outputs;

    let outputs = json!({
        "endpoint": format!("http://127.0.0.1:{port}"),
        "bucket": "stream-bucket",
        "access_key": "ak",
        "secret_key": "sk",
        "mode": "push",
    });
    let (status, value) = route(&mut state, "PUT", "/api/outputs/config", &outputs.to_string());
    assert_eq!(status, 200, "{value}");

    let body = json!({
        "dir": dir.to_string_lossy(),
        "prefix": "live/demo",
        "compress_manifest": true,
        "now_secs": 1000.0,
        "retry_interval_secs": 5.0,
    });
    let (status, value) = route(&mut state, "POST", "/api/push/queue/process", &body.to_string());
    assert_eq!(status, 200, "{value}");
    // Files sorted: master.m3u8 (uploaded), v1/index.m3u8 (held: seg not pushed
    // yet), v1/seg000000.ts (uploaded). The held variant is released next call.
    assert_eq!(value["total_files"], 3, "{value}");
    assert_eq!(value["uploaded"], 2, "{value}");
    assert_eq!(value["master_pushed"], true);

    let (status, value) = route(&mut state, "POST", "/api/push/queue/process", &body.to_string());
    assert_eq!(status, 200, "{value}");
    assert_eq!(value["uploaded"], 1, "variant playlist released after its segment: {value}");
    assert_eq!(value["master_pushed"], true);

    // Third call: everything already pushed, nothing is uploaded again.
    let (status, value) = route(&mut state, "POST", "/api/push/queue/process", &body.to_string());
    assert_eq!(status, 200);
    assert_eq!(value["attempted"], 0);
    assert_eq!(value["uploaded"], 0);

    let mut received = Vec::new();
    for _ in 0..3 {
        received.push(rx.recv_timeout(Duration::from_secs(5)).expect("push request"));
    }
    server.join().unwrap();
    let paths: Vec<&str> = received.iter().map(|(_, path, _)| path.as_str()).collect();
    assert!(paths.contains(&"/stream-bucket/live/demo/master.m3u8"), "{paths:?}");
    assert!(paths.contains(&"/stream-bucket/live/demo/v1/index.m3u8"), "{paths:?}");
    assert!(paths.contains(&"/stream-bucket/live/demo/v1/seg000000.ts"), "{paths:?}");
    for (head, path, payload) in &received {
        assert!(head.contains("authorization: aws4-hmac-sha256"), "{head}");
        if path.ends_with(".m3u8") {
            assert!(head.contains("content-encoding: gzip"), "{head}");
            assert!(head.contains("content-type: application/vnd.apple.mpegurl"), "{head}");
            assert_eq!(&payload[..2], &[0x1f, 0x8b], "stores gzip manifest");
        }
    }

    // GET /api/push/queue exposes the runtime scheduler state.
    let (status, value) = route(&mut state, "GET", "/api/push/queue", "");
    assert_eq!(status, 200);
    assert_eq!(value["queue"]["master_pushed"], true);
    let entries = value["queue"]["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 3);
    assert!(entries.iter().all(|entry| entry["uploaded"] == true));

    // Runtime state is not persisted in the state document.
    let persist = state.to_persist_json();
    assert!(persist.get("push_queue").is_none());
    let _ = fs::remove_dir_all(&dir);
}
