//! Integration tests for real worker child processes, channel lifecycle
//! cleanup, the hidden `ocstream worker` CLI, and the `serve` / `serve-ws`
//! entry points.

use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ocstream::channel::{ChannelManager, ChannelState};
use ocstream::http::{route, AppState};
use serde_json::Value;

fn ocstream_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_ocstream"))
}

fn temp_dir(tag: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "ocstream-workers-{tag}-{}-{stamp}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// OS-level liveness probe for a PID (independent of the parent's `Child`).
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

fn wait_until_dead(pid: u32, timeout: Duration) -> bool {
    let start = Instant::now();
    loop {
        if !pid_is_alive(pid) {
            return true;
        }
        if start.elapsed() >= timeout {
            return !pid_is_alive(pid);
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

fn wait_child(child: &mut Child, timeout: Duration) -> Option<std::process::ExitStatus> {
    let start = Instant::now();
    loop {
        if let Ok(Some(status)) = child.try_wait() {
            return Some(status);
        }
        if start.elapsed() >= timeout {
            return None;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

fn worker_rows(value: &Value) -> &Vec<Value> {
    value["workers"]
        .as_array()
        .expect("workers field is an array")
}

fn collect_pids(rows: &[Value], channel_id: u64) -> HashMap<String, u32> {
    let mut pids = HashMap::new();
    for row in rows {
        if row["channel_id"].as_u64() != Some(channel_id) {
            continue;
        }
        assert_eq!(row["running"], true, "row {row}");
        let pid = row["pid"].as_u64().expect("running worker row has numeric pid") as u32;
        assert!(pid > 0);
        assert_ne!(pid, std::process::id());
        pids.insert(row["kind"].as_str().unwrap().to_string(), pid);
    }
    pids
}

/* ------------------------------------------------------------------------- */
/* Hidden `ocstream worker` CLI                                              */
/* ------------------------------------------------------------------------- */

#[test]
fn worker_cli_prints_ready_heartbeats_and_exits_on_stdin_eof() {
    for kind in ["program", "encode", "preview"] {
        let mut child = Command::new(ocstream_bin())
            .args(["worker", "--kind", kind, "--channel", "9", "--id", "guid-1234"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("worker child spawns");
        let stdout = child.stdout.take().unwrap();
        let (tx, rx) = mpsc::channel::<String>();
        let reader = std::thread::spawn(move || {
            let reader = BufReader::new(stdout);
            for line in reader.lines() {
                match line {
                    Ok(line) => {
                        if tx.send(line).is_err() {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
        });

        // 1. Ready line with pid + kind.
        let line = rx
            .recv_timeout(Duration::from_secs(5))
            .expect("worker prints ready line");
        let ready: Value = serde_json::from_str(&line).expect("ready line is JSON");
        assert_eq!(ready["event"], "ready", "{ready}");
        assert_eq!(ready["pid"], child.id());
        assert_eq!(ready["kind"], kind);
        assert_eq!(ready["channel"], 9);
        assert_eq!(ready["id"], "guid-1234");

        if kind == "program" {
            // 2. Two heartbeats ~500 ms apart with increasing seq.
            let first = rx
                .recv_timeout(Duration::from_secs(5))
                .expect("first heartbeat arrives");
            let first_at = Instant::now();
            let first: Value = serde_json::from_str(&first).unwrap();
            assert_eq!(first["event"], "heartbeat", "{first}");
            assert_eq!(first["pid"], child.id());
            assert_eq!(first["kind"], kind);
            assert_eq!(first["seq"], 1);

            let second = rx
                .recv_timeout(Duration::from_secs(5))
                .expect("second heartbeat arrives");
            let gap = first_at.elapsed();
            let second: Value = serde_json::from_str(&second).unwrap();
            assert_eq!(second["event"], "heartbeat", "{second}");
            assert_eq!(second["pid"], child.id());
            assert_eq!(second["seq"], 2);
            assert!(
                gap >= Duration::from_millis(350),
                "heartbeats should be ~500ms apart (measured {gap:?})"
            );
        }

        // 3. Closing stdin (EOF) makes the worker exit cleanly with an exit line.
        drop(child.stdin.take());
        let status = wait_child(&mut child, Duration::from_secs(5)).unwrap_or_else(|| {
            let _ = child.kill();
            let _ = child.wait();
            panic!("{kind} worker did not exit after stdin EOF");
        });
        assert!(status.success(), "{kind} worker exit status {status:?}");

        let mut exit_line = None;
        while let Ok(line) = rx.recv_timeout(Duration::from_secs(2)) {
            let value: Value = serde_json::from_str(&line).unwrap();
            if value["event"] == "exit" {
                exit_line = Some(value);
                break;
            }
        }
        let exit_value = exit_line.expect("worker prints an exit line on stdin EOF");
        assert_eq!(exit_value["reason"], "stdin_eof");
        assert_eq!(exit_value["pid"], child.id());
        assert_eq!(exit_value["kind"], kind);
        reader.join().unwrap();
    }
}

#[test]
fn worker_cli_is_hidden_and_rejects_malformed_arguments() {
    let help = Command::new(ocstream_bin()).arg("--help").output().unwrap();
    assert!(help.status.success());
    let help_text = String::from_utf8_lossy(&help.stdout);
    assert!(help_text.contains("usage: ocstream"));
    assert!(
        !help_text.contains("worker"),
        "worker command must stay hidden from help: {help_text}"
    );

    for args in [
        vec!["worker"],
        vec!["worker", "--kind"],
        vec!["worker", "--kind", "bogus", "--channel", "1"],
        vec!["worker", "--kind", "program"],
        vec!["worker", "--kind", "program", "--channel", "0"],
        vec!["worker", "--kind", "program", "--channel", "abc"],
        vec!["worker", "--kind", "program", "--channel", "1", "--id"],
        vec!["worker", "--kind", "program", "--channel", "1", "--bogus"],
    ] {
        let output = Command::new(ocstream_bin())
            .args(&args)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(64), "args {args:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("worker"),
            "args {args:?} should explain the worker argument error"
        );
    }
}

/* ------------------------------------------------------------------------- */
/* ChannelManager real processes                                             */
/* ------------------------------------------------------------------------- */

#[test]
fn manager_spawns_real_worker_processes_and_lifecycle_kills_them() {
    let mut manager = ChannelManager::new().with_worker_exe(ocstream_bin());
    let id = manager.create("Studio A", "sdi://1").unwrap();
    assert!(manager.worker_pid(id, ocstream::WorkerKind::Program).is_none());
    manager.start(id).unwrap();
    assert_eq!(manager.get(id).unwrap().state, ChannelState::Recording);

    let snapshot = manager.workers_json();
    assert_eq!(snapshot["active"], 3);
    let rows = worker_rows(&snapshot);
    assert_eq!(rows.len(), 3);
    let pids = collect_pids(rows, u64::from(id));
    assert_eq!(pids.len(), 3);
    for (kind, pid) in &pids {
        assert!(pid_is_alive(*pid), "{kind} worker pid {pid} must be alive");
        assert_eq!(
            manager.worker_pid(id, ocstream::worker::parse_kind(kind).unwrap()),
            Some(*pid)
        );
    }
    let program = pids["program"];
    let encode = pids["encode"];
    let preview = pids["preview"];
    assert_ne!(program, encode);
    assert_ne!(encode, preview);
    assert_ne!(program, preview);

    // Channel JSON itself is unchanged (boolean worker flags, no PIDs).
    let channel_json = manager.get(id).unwrap().to_json();
    assert_eq!(channel_json["workers"]["program"], true);
    assert_eq!(channel_json["workers"]["encode"], true);
    assert_eq!(channel_json["workers"]["preview"], true);
    assert!(channel_json["workers"].get("pid").is_none());
    assert!(channel_json.get("pid").is_none());

    // stop: Recording -> Pending kills program + preview; encode keeps draining.
    manager.stop(id).unwrap();
    assert_eq!(manager.get(id).unwrap().state, ChannelState::Pending);
    assert!(wait_until_dead(program, Duration::from_secs(5)), "program worker must be killed on stop");
    assert!(wait_until_dead(preview, Duration::from_secs(5)), "preview worker must be killed on stop");
    assert!(pid_is_alive(encode), "encode worker must stay alive while Pending");
    let snapshot = manager.workers_json();
    assert_eq!(snapshot["active"], 1);
    let rows = worker_rows(&snapshot);
    let encode_row = rows.iter().find(|row| row["kind"] == "encode").unwrap();
    assert_eq!(encode_row["running"], true);
    assert_eq!(encode_row["pid"], encode);
    for kind in ["program", "preview"] {
        let row = rows.iter().find(|row| row["kind"] == kind).unwrap();
        assert_eq!(row["running"], false);
        assert!(row["pid"].is_null());
    }

    // complete: Pending -> Complete kills the draining encode worker.
    manager.complete(id).unwrap();
    assert_eq!(manager.get(id).unwrap().state, ChannelState::Complete);
    assert!(wait_until_dead(encode, Duration::from_secs(5)), "encode worker must be killed on complete");
    let snapshot = manager.workers_json();
    assert_eq!(snapshot["active"], 0);
    for row in worker_rows(&snapshot) {
        assert_eq!(row["running"], false);
        assert!(row["pid"].is_null());
    }
}

#[test]
fn http_routes_report_worker_pids_and_drop_kills_all_children() {
    let mut state = AppState::new();
    state.channels = ChannelManager::new().with_worker_exe(ocstream_bin());
    let (status, value) = route(
        &mut state,
        "POST",
        "/api/channels",
        r#"{"name":"HTTP Studio","source":"sdi://1"}"#,
    );
    assert_eq!(status, 201);
    assert_eq!(value["id"], 1);

    let (status, started) = route(&mut state, "POST", "/api/channels/1/start", "");
    assert_eq!(status, 200);
    assert_eq!(started["state"], "Recording");
    // Channel JSON remains unchanged; PIDs are exposed alongside it.
    assert!(started["channel"].get("pid").is_none());
    assert!(started["channel"]["workers"].get("pid").is_none());
    assert_eq!(started["channel"]["workers"]["program"], true);
    let action_rows = started["workers"].as_array().expect("start returns worker rows");
    assert_eq!(action_rows.len(), 3);
    let pids = collect_pids(action_rows, 1);
    assert_eq!(pids.len(), 3);

    // GET /api/workers reports the very same live PIDs.
    let (status, snapshot) = route(&mut state, "GET", "/api/workers", "");
    assert_eq!(status, 200);
    assert_eq!(snapshot["active"], 3);
    let snapshot_rows = worker_rows(&snapshot);
    assert_eq!(snapshot_rows.len(), 3);
    let snapshot_pids = collect_pids(snapshot_rows, 1);
    assert_eq!(snapshot_pids, pids);
    for pid in pids.values() {
        assert!(pid_is_alive(*pid), "worker pid {pid} must be alive");
    }

    // Dropping the state (no explicit stop/complete) kills every live child.
    drop(state);
    for (kind, pid) in pids {
        assert!(
            wait_until_dead(pid, Duration::from_secs(10)),
            "{kind} worker pid {pid} must not survive ChannelManager drop"
        );
    }
}

#[test]
fn spawn_failure_fails_channel_without_leaking_workers() {
    let missing = temp_dir("missing").join("no-such-ocstream-binary.exe");
    let mut state = AppState::new();
    state.channels = ChannelManager::new().with_worker_exe(&missing);
    let (status, _) = route(
        &mut state,
        "POST",
        "/api/channels",
        r#"{"name":"Broken","source":"sdi://1"}"#,
    );
    assert_eq!(status, 201);
    let (status, value) = route(&mut state, "POST", "/api/channels/1/start", "");
    assert_eq!(status, 500, "{value}");
    assert!(value["error"].as_str().unwrap().contains("worker spawn"));
    assert_eq!(state.channels.get(1).unwrap().state, ChannelState::Failed);
    let (_, snapshot) = route(&mut state, "GET", "/api/workers", "");
    assert_eq!(snapshot["active"], 0);
    for row in worker_rows(&snapshot) {
        assert_eq!(row["running"], false);
        assert!(row["pid"].is_null());
    }
    // Failed is terminal: a retry is an illegal transition, not another spawn.
    let (status, _) = route(&mut state, "POST", "/api/channels/1/start", "");
    assert_eq!(status, 409);
}

#[test]
fn removing_a_recording_channel_kills_its_workers() {
    let mut manager = ChannelManager::new().with_worker_exe(ocstream_bin());
    let id = manager.create("Removable", "sdi://1").unwrap();
    manager.start(id).unwrap();
    let pids: Vec<u32> = manager
        .workers_json()["workers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["pid"].as_u64().unwrap() as u32)
        .collect();
    assert_eq!(pids.len(), 3);
    manager.remove(id).unwrap();
    for pid in pids {
        assert!(wait_until_dead(pid, Duration::from_secs(5)), "removed channel worker {pid} must die");
    }
    assert!(manager.workers_json()["workers"].as_array().unwrap().is_empty());
}

/* ------------------------------------------------------------------------- */
/* CLI `serve` / `serve-ws`                                                  */
/* ------------------------------------------------------------------------- */

fn free_port() -> u16 {
    TcpListener::bind(("127.0.0.1", 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn http_call(port: u16, method: &str, path: &str, body: &str) -> std::io::Result<(u16, Value)> {
    let mut stream = TcpStream::connect(("127.0.0.1", port))?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    let request = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(request.as_bytes())?;
    stream.flush()?;
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw)?;
    let text = String::from_utf8_lossy(&raw);
    let (head, body) = text
        .split_once("\r\n\r\n")
        .ok_or_else(|| std::io::Error::other("missing HTTP header terminator"))?;
    let status: u16 = head
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse().ok())
        .ok_or_else(|| std::io::Error::other("missing HTTP status"))?;
    let value: Value = serde_json::from_str(body)
        .map_err(|err| std::io::Error::other(format!("invalid JSON response: {err}")))?;
    Ok((status, value))
}

fn wait_for_health(port: u16, server: &mut Child) -> (u16, Value) {
    let start = Instant::now();
    loop {
        if let Ok(Some(status)) = server.try_wait() {
            panic!("serve exited early with {status:?}");
        }
        if let Ok((status, value)) = http_call(port, "GET", "/health", "") {
            return (status, value);
        }
        if start.elapsed() > Duration::from_secs(15) {
            let _ = server.kill();
            let _ = server.wait();
            panic!("serve did not become healthy on port {port}");
        }
        std::thread::sleep(Duration::from_millis(40));
    }
}

#[test]
fn serve_cli_spawns_real_workers_and_killing_server_leaves_no_orphans() {
    let dir = temp_dir("serve");
    let port = free_port();
    let mut server = Command::new(ocstream_bin())
        .args(["serve", &port.to_string()])
        .current_dir(&dir)
        .env("OCSTREAM_STATE_PATH", dir.join("state.json"))
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("serve child spawns");

    let (status, health) = wait_for_health(port, &mut server);
    assert_eq!(status, 200);
    assert_eq!(health["status"], "ok");

    // The embedded Web GUI is still served.
    let mut gui = TcpStream::connect(("127.0.0.1", port)).unwrap();
    gui.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    gui.write_all(b"GET / HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
        .unwrap();
    let mut gui_raw = Vec::new();
    gui.read_to_end(&mut gui_raw).unwrap();
    let gui_text = String::from_utf8_lossy(&gui_raw);
    assert!(gui_text.starts_with("HTTP/1.1 200 OK"), "GUI response: {}", &gui_text[..gui_text.len().min(120)]);
    assert!(gui_text.to_ascii_lowercase().contains("text/html"));

    let (status, created) = http_call(
        port,
        "POST",
        "/api/channels",
        r#"{"name":"CLI Studio","source":"sdi://1"}"#,
    )
    .unwrap();
    assert_eq!(status, 201);
    let id = created["id"].as_u64().unwrap();

    let (status, started) = http_call(port, "POST", &format!("/api/channels/{id}/start"), "").unwrap();
    assert_eq!(status, 200, "{started}");
    assert_eq!(started["state"], "Recording");
    let pids = collect_pids(started["workers"].as_array().unwrap(), id);
    assert_eq!(pids.len(), 3);
    for (kind, pid) in &pids {
        assert!(pid_is_alive(*pid), "serve-spawned {kind} worker {pid} must be alive");
    }

    // Hard-kill the server (no stop/complete/Drop). Workers share the parent's
    // lifetime through their stdin pipe and must observe EOF and exit.
    let _ = server.kill();
    let _ = server.wait();
    for (kind, pid) in &pids {
        assert!(
            wait_until_dead(*pid, Duration::from_secs(15)),
            "serve-spawned {kind} worker {pid} must not be orphaned when the server is killed"
        );
    }
    let _ = fs::remove_dir_all(&dir);
}

fn write_client_text_frame(stream: &mut TcpStream, text: &str) {
    let payload = text.as_bytes();
    let mask = [0x11u8, 0x22, 0x33, 0x44];
    let mut out = Vec::new();
    out.push(0x81);
    if payload.len() < 126 {
        out.push(0x80 | payload.len() as u8);
    } else {
        out.push(0x80 | 126);
        out.extend_from_slice(&(payload.len() as u16).to_be_bytes());
    }
    out.extend_from_slice(&mask);
    for (index, byte) in payload.iter().enumerate() {
        out.push(byte ^ mask[index & 3]);
    }
    stream.write_all(&out).unwrap();
    stream.flush().unwrap();
}

fn read_server_text_frame(stream: &mut TcpStream) -> Value {
    let mut head = [0u8; 2];
    stream.read_exact(&mut head).unwrap();
    let opcode = head[0] & 0x0f;
    assert_eq!(opcode, 0x1, "expected a text frame");
    let len = match head[1] & 0x7f {
        126 => {
            let mut bytes = [0u8; 2];
            stream.read_exact(&mut bytes).unwrap();
            u16::from_be_bytes(bytes) as usize
        }
        127 => {
            let mut bytes = [0u8; 8];
            stream.read_exact(&mut bytes).unwrap();
            u64::from_be_bytes(bytes) as usize
        }
        other => other as usize,
    };
    let mut payload = vec![0u8; len];
    stream.read_exact(&mut payload).unwrap();
    serde_json::from_slice(&payload).unwrap()
}

#[test]
fn serve_ws_cli_accepts_websocket_commands() {
    let dir = temp_dir("ws");
    let path = dir.join("state.json");
    let port = free_port();
    let mut server = Command::new(ocstream_bin())
        .args(["serve-ws", &port.to_string()])
        .current_dir(&dir)
        .env("OCSTREAM_STATE_PATH", &path)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("serve-ws child spawns");

    let start = Instant::now();
    let mut stream = loop {
        match TcpStream::connect(("127.0.0.1", port)) {
            Ok(stream) => break stream,
            Err(_) if start.elapsed() < Duration::from_secs(15) => {
                std::thread::sleep(Duration::from_millis(40));
            }
            Err(err) => {
                let _ = server.kill();
                let _ = server.wait();
                panic!("serve-ws did not listen on port {port}: {err}");
            }
        }
    };
    stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    stream.set_write_timeout(Some(Duration::from_secs(5))).unwrap();
    stream
        .write_all(
            b"GET /api HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n",
        )
        .unwrap();
    let mut handshake = Vec::new();
    let mut byte = [0u8; 1];
    while !handshake.ends_with(b"\r\n\r\n") {
        stream.read_exact(&mut byte).unwrap();
        handshake.push(byte[0]);
    }
    let handshake_text = String::from_utf8_lossy(&handshake).into_owned();
    assert!(handshake_text.starts_with("HTTP/1.1 101"), "{handshake_text}");
    assert!(handshake_text.contains("s3pPLMBiTxaQ9kYGzzhZRbK+xOo="), "{handshake_text}");

    write_client_text_frame(
        &mut stream,
        r#"{"command":"GetLiveStreamVersion","identifier":"ws-cli-1"}"#,
    );
    let version = read_server_text_frame(&mut stream);
    assert_eq!(version["command"], "GetLiveStreamVersion");
    assert_eq!(version["identifier"], "ws-cli-1");
    assert_eq!(version["data"]["value"], env!("CARGO_PKG_VERSION"));

    // Package commands work over the CLI WebSocket server too.
    write_client_text_frame(
        &mut stream,
        r#"{"command":"AddPackage","identifier":"p1","data":{"Name":"WS HLS","PackageType":"hls"}}"#,
    );
    let added = read_server_text_frame(&mut stream);
    assert_eq!(added["identifier"], "p1");
    assert_eq!(added["data"]["value"], "1");
    write_client_text_frame(&mut stream, r#"{"command":"GetPackages","identifier":"p2"}"#);
    let listed = read_server_text_frame(&mut stream);
    assert_eq!(listed["data"]["Packages"].as_array().unwrap().len(), 1);
    assert_eq!(listed["data"]["Packages"][0]["package_type"], "hls");
    // Persisted through the WS command bridge.
    let on_disk: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(on_disk["packages"]["items"][0]["name"], "WS HLS");

    drop(stream);
    let _ = server.kill();
    let _ = server.wait();
    let _ = fs::remove_dir_all(&dir);
}
