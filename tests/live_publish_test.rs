//! Outbound live publisher API tests.
//!
//! Validation/error-mapping tests cover request parsing, ids and status shapes.
//! The real loopback test starts bounded ffmpeg publish jobs through the REST
//! API (`/api/live/publish`) and receives them with local peers:
//! * RTMP: local `ffmpeg -listen 1` RTMP receiver writes FLV (H.264/AAC);
//! * SRT: local libsrt listener receiver writes MPEG-TS;
//! * UDP and TCP MPEG-TS: local `ffmpeg` receivers write MPEG-TS;
//! * RTP: a local UDP socket verifies RTP v2/PT 33 framing and reconstructs
//!   MPEG-TS from the payloads;
//! * timeout: a watchdog kills and reaps a long-running job at `timeout_secs`.
//!
//! RTMPS and RIST are covered by argument/validation tests in
//! `src/live_publish.rs`; no local TLS-RTMP/RIST listener was verified here.

use std::fs;
use std::io::Read;
use std::net::{TcpListener, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ocstream::http::{route, AppState};
use serde_json::{json, Value};

fn temp_dir(tag: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "ocstream-live-pub-{tag}-{}-{stamp}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn ffmpeg_available() -> bool {
    Command::new("ffmpeg")
        .arg("-version")
        .output()
        .map(|out| out.status.success())
        .unwrap_or(false)
}

fn generate_source(dir: &Path) -> PathBuf {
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
            "testsrc2=size=160x90:rate=15:duration=2",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000:duration=2",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-b:a",
            "64k",
            "-shortest",
        ])
        .arg(&source)
        .output()
        .expect("run ffmpeg to generate source clip");
    assert!(
        output.status.success(),
        "source generation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    source
}

fn free_port() -> u16 {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    listener.local_addr().unwrap().port()
}

fn ffprobe_streams(path: &Path) -> String {
    let output = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "stream=codec_type,codec_name",
            "-of",
            "default=nw=1",
        ])
        .arg(path)
        .output()
        .expect("run ffprobe");
    assert!(
        output.status.success(),
        "ffprobe failed on {}: {}",
        path.display(),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn decodes_cleanly(path: &Path) -> bool {
    Command::new("ffmpeg")
        .args(["-hide_banner", "-v", "error", "-i"])
        .arg(path)
        .args(["-f", "null", "-"])
        .output()
        .map(|out| out.status.success())
        .unwrap_or(false)
}

fn spawn_receiver(args: &[String], err_path: &Path) -> Child {
    let stderr = fs::File::create(err_path).expect("create receiver stderr log");
    Command::new("ffmpeg")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::from(stderr))
        .spawn()
        .expect("spawn local ffmpeg receiver")
}

fn wait_child(child: &mut Child, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return true,
            Ok(None) => {}
            Err(_) => return false,
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return false;
        }
        std::thread::sleep(Duration::from_millis(80));
    }
}

fn wait_job_terminal(state: &mut AppState, id: u64, timeout: Duration) -> Value {
    let deadline = Instant::now() + timeout;
    loop {
        let (status, value) = route(
            state,
            "GET",
            &format!("/api/live/publish/{id}"),
            "",
        );
        assert_eq!(status, 200, "status job {id}: {value}");
        let job = value["job"].clone();
        if job["status"] != "running" {
            return job;
        }
        if Instant::now() >= deadline {
            let _ = route(state, "POST", &format!("/api/live/publish/{id}/cancel"), "");
            panic!("publish job {id} did not finish in {timeout:?}: {job}");
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn start_publish(state: &mut AppState, mut body: Value) -> Value {
    if body.get("prefer").is_none() && body.get("encoder").is_none() && body.get("encode").is_none() {
        body["prefer"] = json!("cpu");
    }
    if body.get("threads").is_none() {
        body["threads"] = json!(1);
    }
    if body.get("low_priority").is_none() {
        body["low_priority"] = json!(true);
    }
    if body.get("timeout_secs").is_none() {
        body["timeout_secs"] = json!(40);
    }
    let (status, reply) = route(state, "POST", "/api/live/publish", &body.to_string());
    assert_eq!(status, 201, "start publish {body}: {reply}");
    assert_eq!(reply["ok"], true, "{reply}");
    reply["job"].clone()
}

fn assert_ts_output(path: &Path, err_path: &Path, label: &str) {
    assert!(path.is_file(), "{label}: receiver output missing; stderr: {}", fs::read_to_string(err_path).unwrap_or_default());
    let bytes = fs::read(path).unwrap();
    assert!(bytes.len() > 188 * 3, "{label}: TS output too small: {}", bytes.len());
    assert_eq!(bytes[0], 0x47, "{label}: first TS sync byte");
    assert_eq!(bytes[188], 0x47, "{label}: second TS sync byte");
    assert_eq!(bytes[376], 0x47, "{label}: third TS sync byte");
    let probe = ffprobe_streams(path);
    assert!(probe.contains("codec_name=h264"), "{label}: {probe}");
    assert!(probe.contains("codec_name=aac"), "{label}: {probe}");
    assert!(decodes_cleanly(path), "{label}: TS decodes cleanly");
}

#[test]
fn live_publish_routes_validate_and_report_job_state() {
    let mut state = AppState::new();

    let (status, listed) = route(&mut state, "GET", "/api/live/publish", "");
    assert_eq!(status, 200, "{listed}");
    assert_eq!(listed["ok"], true);
    assert!(listed["jobs"].as_array().unwrap().is_empty());
    assert_eq!(listed["jobs"].as_array().unwrap().len(), 0);
    let protocols: Vec<&str> = listed["protocols"]
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value.as_str().unwrap())
        .collect();
    for expected in ["rtmp", "rtmps", "srt", "rist", "mpegts", "udp", "rtp", "tcp"] {
        assert!(protocols.contains(&expected), "missing protocol {expected}: {protocols:?}");
    }
    assert!(listed["max_running"].as_u64().unwrap() >= 1);
    assert!(listed["max_history"].as_u64().unwrap() >= listed["max_running"].as_u64().unwrap());

    for bad in [
        "",
        "[]",
        "{}",
        r#"{"protocol":"rtmp"}"#,
        r#"{"target":"rtmp://host/app/stream"}"#,
        r#"{"target":"rtmp://host/app/stream","source_url":"lavfi:testsrc","protocol":"bogus"}"#,
        r#"{"target":"rtmp://host/app/stream","source_url":"lavfi:testsrc","timeout_secs":0}"#,
        r#"{"target":"rtmp://host/app/stream","source_url":"lavfi:testsrc","package_id":0}"#,
        r#"{"target":"rtmp://host/app/stream","source_url":"lavfi:testsrc","package_id":99}"#,
        r#"{"target":"rtmp://host/app","source_url":"lavfi:testsrc"}"#,
        r#"{"target":"srt://host","source_url":"lavfi:testsrc"}"#,
        r#"{"target":"rtmp://host/app/stream","source_file":"Z:\\definitely\\missing.mp4"}"#,
        r#"{"target":"rtmp://host/app/stream","source_url":"ftp://host/x"}"#,
    ] {
        let (status, value) = route(&mut state, "POST", "/api/live/publish", bad);
        assert_eq!(status, 400, "bad publish body {bad:?}: {value}");
        assert_eq!(value["ok"], false, "{value}");
        assert!(value["error"].is_string(), "{value}");
    }

    // Malformed/unknown ids and wrong methods.
    assert_eq!(route(&mut state, "GET", "/api/live/publish/abc", "").0, 400);
    assert_eq!(route(&mut state, "GET", "/api/live/publish/0", "").0, 400);
    assert_eq!(route(&mut state, "GET", "/api/live/publish/999", "").0, 404);
    assert_eq!(route(&mut state, "POST", "/api/live/publish/999/stop", "").0, 404);
    assert_eq!(route(&mut state, "POST", "/api/live/publish/999/cancel", "").0, 404);
    assert_eq!(route(&mut state, "DELETE", "/api/live/publish", "").0, 405);
    assert_eq!(route(&mut state, "GET", "/api/live/publish/1/stop", "").0, 405);
    // Live publish state is runtime-only and never leaks into the persisted doc.
    let persisted = state.to_persist_json();
    assert!(persisted.get("live_publisher").is_none());
    assert!(persisted.get("live_publish").is_none());
}

#[test]
fn live_publish_real_loopback_peers_and_timeout_cleanup() {
    if !ffmpeg_available() {
        eprintln!("skipping real live publish test: ffmpeg not available");
        return;
    }
    let dir = temp_dir("peers");
    let source = generate_source(&dir);
    let src_text = source.to_string_lossy().to_string();
    let mut state = AppState::new();

    // ---------------- RTMP: local ffmpeg RTMP listener writes FLV ----------
    {
        let port = free_port();
        let out = dir.join("received.flv");
        let err_log = dir.join("rtmp-recv.err");
        let target = format!("rtmp://127.0.0.1:{port}/live/key");
        let mut recv = spawn_receiver(
            &[
                "-hide_banner".into(),
                "-loglevel".into(),
                "error".into(),
                "-y".into(),
                "-listen".into(),
                "1".into(),
                "-timeout".into(),
                "15".into(),
                "-i".into(),
                target.clone(),
                "-c".into(),
                "copy".into(),
                "-f".into(),
                "flv".into(),
                out.to_string_lossy().into(),
            ],
            &err_log,
        );
        std::thread::sleep(Duration::from_millis(900));
        let job = start_publish(
            &mut state,
            json!({
                "protocol": "rtmp",
                "target": target,
                "source_file": src_text,
                "video_bitrate": "500k",
                "audio_bitrate": "64k",
                "keyframe_secs": 1,
                "package_id": null,
                "name": "loopback rtmp"
            }),
        );
        assert_eq!(job["protocol"], "rtmp", "{job}");
        assert_eq!(job["muxer"], "flv", "{job}");
        assert_eq!(job["name"], "loopback rtmp");
        assert_eq!(job["status"], "running", "{job}");
        let id = job["id"].as_u64().unwrap();
        assert!(job["pid"].as_u64().unwrap() > 0);
        let args: Vec<String> = job["args"]
            .as_array()
            .unwrap()
            .iter()
            .map(|value| value.as_str().unwrap().to_string())
            .collect();
        assert!(args.contains(&"-f".to_string()) && args.contains(&"flv".to_string()), "{args:?}");
        assert!(args.contains(&"libx264".to_string()), "{args:?}");
        assert_eq!(args.last().map(String::as_str), Some(format!("rtmp://127.0.0.1:{port}/live/key").as_str()));
        let done = wait_job_terminal(&mut state, id, Duration::from_secs(25));
        assert_eq!(done["status"], "exited", "{done}");
        assert_eq!(done["exit_code"], 0, "{done}");
        assert_eq!(done["running"], false, "{done}");
        assert!(done.get("stderr").is_some(), "{done}");
        assert!(wait_child(&mut recv, Duration::from_secs(8)), "rtmp receiver exited");
        let bytes = fs::read(&out).unwrap_or_default();
        assert!(bytes.len() > 1000, "FLV output bytes: {}; receiver stderr: {}", bytes.len(), fs::read_to_string(&err_log).unwrap_or_default());
        assert_eq!(&bytes[..3], b"FLV", "FLV magic header");
        let probe = ffprobe_streams(&out);
        assert!(probe.contains("codec_name=h264"), "{probe}");
        assert!(probe.contains("codec_name=aac"), "{probe}");
        assert!(decodes_cleanly(&out), "FLV output decodes cleanly");
    }

    // ---------------- SRT: local libsrt listener writes MPEG-TS -------------
    {
        let port = free_port();
        let out = dir.join("srt.ts");
        let err_log = dir.join("srt-recv.err");
        let target = format!("srt://127.0.0.1:{port}");
        let mut recv = spawn_receiver(
            &[
                "-hide_banner".into(),
                "-loglevel".into(),
                "error".into(),
                "-y".into(),
                "-i".into(),
                format!("srt://127.0.0.1:{port}?mode=listener&timeout=8000000"),
                "-c".into(),
                "copy".into(),
                "-f".into(),
                "mpegts".into(),
                out.to_string_lossy().into(),
            ],
            &err_log,
        );
        std::thread::sleep(Duration::from_millis(900));
        let job = start_publish(
            &mut state,
            json!({
                "protocol": "srt",
                "target": target,
                "source_file": src_text,
                "video_bitrate": "500k",
                "audio_bitrate": "64k"
            }),
        );
        assert_eq!(job["protocol"], "srt", "{job}");
        assert_eq!(job["muxer"], "mpegts", "{job}");
        let id = job["id"].as_u64().unwrap();
        let done = wait_job_terminal(&mut state, id, Duration::from_secs(25));
        assert_eq!(done["status"], "exited", "{done}");
        assert!(wait_child(&mut recv, Duration::from_secs(8)), "srt receiver exited");
        assert_ts_output(&out, &err_log, "srt");
    }

    // ---------------- UDP MPEG-TS: local ffmpeg receiver ---------------------
    {
        let port = {
            let socket = UdpSocket::bind(("127.0.0.1", 0)).unwrap();
            socket.local_addr().unwrap().port()
        };
        let out = dir.join("udp.ts");
        let err_log = dir.join("udp-recv.err");
        let target = format!("udp://127.0.0.1:{port}");
        let mut recv = spawn_receiver(
            &[
                "-hide_banner".into(),
                "-loglevel".into(),
                "error".into(),
                "-y".into(),
                "-timeout".into(),
                "4000000".into(),
                "-i".into(),
                target.clone(),
                "-c".into(),
                "copy".into(),
                "-f".into(),
                "mpegts".into(),
                out.to_string_lossy().into(),
            ],
            &err_log,
        );
        std::thread::sleep(Duration::from_millis(900));
        let job = start_publish(
            &mut state,
            json!({
                "protocol": "udp",
                "target": target,
                "source_file": src_text,
                "video_bitrate": "500k",
                "audio_bitrate": "64k"
            }),
        );
        assert_eq!(job["protocol"], "udp", "{job}");
        assert_eq!(job["muxer"], "mpegts", "{job}");
        let id = job["id"].as_u64().unwrap();
        let done = wait_job_terminal(&mut state, id, Duration::from_secs(25));
        assert_eq!(done["status"], "exited", "{done}");
        assert!(wait_child(&mut recv, Duration::from_secs(10)), "udp receiver exited");
        assert_ts_output(&out, &err_log, "udp");
    }

    // ---------------- TCP MPEG-TS: local ffmpeg -listen 1 receiver ----------
    {
        let port = free_port();
        let out = dir.join("tcp.ts");
        let err_log = dir.join("tcp-recv.err");
        let target = format!("tcp://127.0.0.1:{port}");
        let mut recv = spawn_receiver(
            &[
                "-hide_banner".into(),
                "-loglevel".into(),
                "error".into(),
                "-y".into(),
                "-listen".into(),
                "1".into(),
                "-i".into(),
                target.clone(),
                "-c".into(),
                "copy".into(),
                "-f".into(),
                "mpegts".into(),
                out.to_string_lossy().into(),
            ],
            &err_log,
        );
        std::thread::sleep(Duration::from_millis(900));
        let job = start_publish(
            &mut state,
            json!({
                "protocol": "tcp",
                "target": target,
                "source_file": src_text,
                "video_bitrate": "500k",
                "audio_bitrate": "64k"
            }),
        );
        assert_eq!(job["protocol"], "tcp", "{job}");
        assert_eq!(job["muxer"], "mpegts", "{job}");
        let id = job["id"].as_u64().unwrap();
        let done = wait_job_terminal(&mut state, id, Duration::from_secs(25));
        assert_eq!(done["status"], "exited", "{done}");
        assert!(wait_child(&mut recv, Duration::from_secs(8)), "tcp receiver exited");
        assert_ts_output(&out, &err_log, "tcp");
    }

    // ---------------- RTP: local UDP socket checks RTP v2/PT 33 framing ----
    {
        let receiver = UdpSocket::bind(("127.0.0.1", 0)).unwrap();
        let port = receiver.local_addr().unwrap().port();
        receiver
            .set_read_timeout(Some(Duration::from_millis(400)))
            .unwrap();
        let target = format!("rtp://127.0.0.1:{port}");
        let job = start_publish(
            &mut state,
            json!({
                "protocol": "rtp",
                "target": target,
                "source_file": src_text,
                "video_bitrate": "500k",
                "audio_bitrate": "64k"
            }),
        );
        assert_eq!(job["protocol"], "rtp", "{job}");
        assert_eq!(job["muxer"], "rtp_mpegts", "{job}");
        let id = job["id"].as_u64().unwrap();
        let mut packets: Vec<Vec<u8>> = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut buf = [0u8; 4096];
        loop {
            match receiver.recv(&mut buf) {
                Ok(len) => packets.push(buf[..len].to_vec()),
                Err(_) => {
                    // Stop once the publisher finished or after a quiet gap
                    // past the send window.
                    let (status, value) = route(&mut state, "GET", &format!("/api/live/publish/{id}"), "");
                    assert_eq!(status, 200, "{value}");
                    if value["job"]["status"] != "running" || Instant::now() >= deadline {
                        break;
                    }
                }
            }
            if packets.len() > 2000 || Instant::now() >= deadline {
                break;
            }
        }
        let done = wait_job_terminal(&mut state, id, Duration::from_secs(10));
        assert_eq!(done["status"], "exited", "{done}");
        assert!(!packets.is_empty(), "RTP receiver captured no packets");
        let mut ts = Vec::new();
        for (index, packet) in packets.iter().enumerate() {
            assert!(packet.len() >= 12, "RTP packet {index} too short");
            assert_eq!(packet[0] >> 6, 2, "RTP version 2, packet {index}");
            let payload_type = packet[1] & 0x7F;
            assert_eq!(payload_type, 33, "RTP payload type MPEG-TS (33), packet {index}");
            let csrc_count = (packet[0] & 0x0F) as usize;
            let mut offset = 12 + csrc_count * 4;
            if packet[0] & 0x10 != 0 {
                // Header extension present.
                assert!(offset + 4 <= packet.len());
                let words = u16::from_be_bytes([packet[offset + 2], packet[offset + 3]]) as usize;
                offset += 4 + words * 4;
            }
            assert!(offset < packet.len(), "RTP packet {index} payload");
            ts.extend_from_slice(&packet[offset..]);
        }
        assert!(ts.len() > 188 * 3, "reconstructed RTP/TS payload {}", ts.len());
        assert_eq!(ts[0], 0x47, "reconstructed TS sync byte");
        assert_eq!(ts[188], 0x47, "reconstructed TS second sync byte");
        let rtp_ts = dir.join("rtp-reconstructed.ts");
        fs::write(&rtp_ts, &ts).unwrap();
        let probe = ffprobe_streams(&rtp_ts);
        assert!(probe.contains("codec_name=h264"), "{probe}");
        assert!(probe.contains("codec_name=aac"), "{probe}");
    }

    // ---------------- Timeout watchdog kills and reaps a running job --------
    {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let holder = std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buf = [0u8; 4096];
                let start = Instant::now();
                loop {
                    match stream.read(&mut buf) {
                        Ok(0) => break,
                        Ok(_) => {}
                        Err(_) => {}
                    }
                    if start.elapsed() > Duration::from_secs(6) {
                        break;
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
                "timeout_secs": 1,
                "threads": 1
            }),
        );
        let id = job["id"].as_u64().unwrap();
        assert_eq!(job["status"], "running", "{job}");
        let done = wait_job_terminal(&mut state, id, Duration::from_secs(8));
        assert_eq!(done["status"], "timed_out", "{done}");
        assert_eq!(done["running"], false, "{done}");
        assert!(done["pid"].as_u64().unwrap() > 0);
        // Status remains terminal and stable on later polls; stop/cancel on a
        // finished job are reported as already_finished.
        let (_, again) = route(&mut state, "GET", &format!("/api/live/publish/{id}"), "");
        assert_eq!(again["job"]["status"], "timed_out", "{again}");
        let (status, stopped) = route(&mut state, "POST", &format!("/api/live/publish/{id}/stop"), "");
        assert_eq!(status, 200, "{stopped}");
        assert_eq!(stopped["already_finished"], true, "{stopped}");
        let (status, cancelled) = route(&mut state, "POST", &format!("/api/live/publish/{id}/cancel"), "");
        assert_eq!(status, 200, "{cancelled}");
        assert_eq!(cancelled["already_finished"], true, "{cancelled}");
        let _ = holder.join();
    }

    let _ = fs::remove_dir_all(&dir);
}
