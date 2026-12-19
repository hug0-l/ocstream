//! Push scheduler daemon: a manifest/segment directory queue drained through
//! the SigV4 HTTP push client with the recovered push policy.
//!
//! Policy wiring ([`crate::push_policy`]):
//! * each file's first outer round gets 2 local tries; later rounds get 1 try;
//!   failed files wait `retry_interval_secs` (default 10 s) between rounds and
//!   are dropped after 3 outer rounds;
//! * the master playlist is pushed once; variant/media playlists are released
//!   only once every segment they reference is already pushed;
//! * playlists (`.m3u8`/`.mpd`) are uploaded with `put_manifest`: stored-gzip
//!   `Content-Encoding: gzip`, `Content-Type` and the object-key prefix are all
//!   part of the signed request.
//!
//! The queue tracker lives in `AppState` (runtime only) and is driven by
//! `POST /api/push/queue/process`, or automatically from the `serve` loop when
//! `OCSTREAM_PUSH_QUEUE_DIR` is set.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use crate::outputs::S3OutputConfig;
use crate::push_policy::{self, FileRetryState, ManifestGate, RoundOutcome};
use crate::s3push;

/// Environment variable naming the directory watched by the serve-loop queue.
pub const PUSH_QUEUE_DIR_ENV: &str = "OCSTREAM_PUSH_QUEUE_DIR";
/// Optional object-key prefix for the env-driven queue.
pub const PUSH_QUEUE_PREFIX_ENV: &str = "OCSTREAM_PUSH_QUEUE_PREFIX";
/// Env interval (milliseconds) between serve-loop queue passes; default 1000.
pub const PUSH_QUEUE_INTERVAL_ENV: &str = "OCSTREAM_PUSH_QUEUE_INTERVAL_MS";
/// Default outer retry interval in seconds.
pub const DEFAULT_RETRY_INTERVAL_SECS: f64 = push_policy::RETRY_INTERVAL_SECS;
/// Default serve-loop pass interval.
pub const DEFAULT_ENV_POLL_MS: u64 = 1000;

/// One queue file's scheduler state.
#[derive(Debug, Clone, PartialEq)]
pub struct QueueEntry {
    pub retry: FileRetryState,
    /// Wall-clock seconds before which a scheduled outer retry must wait.
    pub next_attempt_at_secs: f64,
    pub uploaded: bool,
    pub dropped: bool,
    pub local_tries: u32,
    pub last_error: Option<String>,
    /// `(len, modified_nanos)` of the last seen content; changes re-queue.
    pub fingerprint: (u64, u128),
    pub last_action: String,
}

impl QueueEntry {
    fn new(fingerprint: (u64, u128)) -> Self {
        Self {
            retry: FileRetryState::new(),
            next_attempt_at_secs: 0.0,
            uploaded: false,
            dropped: false,
            local_tries: 0,
            last_error: None,
            fingerprint,
            last_action: "pending".into(),
        }
    }

    pub fn to_json(&self, path: &str) -> Value {
        json!({
            "path": path,
            "uploaded": self.uploaded,
            "dropped": self.dropped,
            "outer_attempts": self.retry.outer_attempts,
            "tries_left": self.retry.tries_left,
            "local_tries": self.local_tries,
            "next_attempt_at_secs": self.next_attempt_at_secs,
            "last_error": self.last_error,
            "last_action": self.last_action,
        })
    }
}

/// Runtime queue scheduler state shared by `AppState` clones.
#[derive(Debug, Clone, Default)]
pub struct PushDaemon {
    inner: Arc<Mutex<PushQueueTracker>>,
}

impl PushDaemon {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, PushQueueTracker> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Process one pass over `dir` with `config`, returning the JSON report.
    pub fn process(
        &self,
        config: &S3OutputConfig,
        dir: &Path,
        prefix: &str,
        compress_manifest: bool,
        now_secs: f64,
        retry_interval_secs: f64,
    ) -> Value {
        let mut tracker = self.lock();
        process_dir(
            &mut tracker,
            config,
            dir,
            prefix,
            compress_manifest,
            now_secs,
            retry_interval_secs,
        )
    }

    pub fn status_json(&self) -> Value {
        let tracker = self.lock();
        let entries: Vec<Value> = tracker
            .entries
            .iter()
            .map(|(path, entry)| entry.to_json(path))
            .collect();
        let mut pushed: Vec<&String> = tracker.gate.pushed_files.iter().collect();
        pushed.sort();
        json!({
            "master_pushed": tracker.gate.master_pushed,
            "pushed_files": pushed,
            "entries": entries,
        })
    }
}

/// Per-directory push scheduler state (survives passes).
#[derive(Debug, Clone, Default)]
pub struct PushQueueTracker {
    pub entries: BTreeMap<String, QueueEntry>,
    pub gate: ManifestGate,
}

fn now_epoch_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs_f64())
        .unwrap_or(0.0)
}

/// Normalize an object-key prefix: empty or ending in `/`.
pub fn normalize_prefix(prefix: &str) -> String {
    let mut value = prefix.trim().trim_start_matches('/').to_string();
    if !value.is_empty() && !value.ends_with('/') {
        value.push('/');
    }
    value
}

/// Recursively list regular files under `dir` as `/`-separated relative paths,
/// sorted; hidden dot-files are ignored.
pub fn scan_queue_files(dir: &Path) -> Vec<String> {
    fn walk(root: &Path, current: &Path, out: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(current) else {
            return;
        };
        let mut names: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
        names.sort();
        for path in names {
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if name.starts_with('.') {
                continue;
            }
            if path.is_dir() {
                walk(root, &path, out);
            } else if path.is_file() {
                if let Ok(rel) = path.strip_prefix(root) {
                    out.push(rel.to_string_lossy().replace('\\', "/"));
                }
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out
}

fn fingerprint(path: &Path) -> (u64, u128) {
    let Ok(meta) = std::fs::metadata(path) else {
        return (0, 0);
    };
    let nanos = meta
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    (meta.len(), nanos)
}

fn file_name_of(rel: &str) -> &str {
    rel.rsplit('/').next().unwrap_or(rel)
}

fn parent_of(rel: &str) -> &str {
    match rel.rsplit_once('/') {
        Some((parent, _)) => parent,
        None => "",
    }
}

pub fn is_manifest(rel: &str) -> bool {
    let lower = rel.to_ascii_lowercase();
    lower.ends_with(".m3u8") || lower.ends_with(".mpd")
}

pub fn is_master_playlist(rel: &str) -> bool {
    matches!(file_name_of(rel), "master.m3u8" | "master.mpd")
}

/// Resolve a manifest reference relative to the manifest's directory.
fn resolve_ref(manifest_rel: &str, reference: &str) -> Option<String> {
    let reference = reference.trim();
    if reference.is_empty()
        || reference.starts_with("http://")
        || reference.starts_with("https://")
        || reference.starts_with("data:")
        || reference.starts_with('/')
    {
        return None;
    }
    let reference = reference.split('?').next().unwrap_or(reference);
    let reference = reference.split('#').next().unwrap_or(reference);
    let mut parts: Vec<String> = parent_of(manifest_rel)
        .split('/')
        .filter(|part| !part.is_empty())
        .map(String::from)
        .collect();
    for part in reference.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other.to_string()),
        }
    }
    Some(parts.join("/"))
}

/// Extract segment/child-playlist references from a playlist body.
pub fn manifest_references(manifest_rel: &str, text: &str) -> Vec<String> {
    let lower = manifest_rel.to_ascii_lowercase();
    let mut refs = Vec::new();
    let mut push = |raw: &str| {
        if let Some(resolved) = resolve_ref(manifest_rel, raw) {
            if !refs.contains(&resolved) {
                refs.push(resolved);
            }
        }
    };
    if lower.ends_with(".m3u8") {
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            push(line);
        }
    } else if lower.ends_with(".mpd") {
        let mut rest = text;
        while let Some(index) = rest.find("media=\"") {
            let after = &rest[index + 7..];
            if let Some(end) = after.find('"') {
                push(&after[..end]);
                rest = &after[end + 1..];
            } else {
                break;
            }
        }
    }
    refs
}

fn is_master_done(gate: &ManifestGate, rel: &str) -> bool {
    is_master_playlist(rel) && gate.master_pushed && gate.pushed_files.contains(rel)
}

/// Run one queue pass. Network failures follow the recovered retry policy:
/// first round = 2 local tries, later rounds = 1 try, at most 3 outer rounds.
pub fn process_dir(
    tracker: &mut PushQueueTracker,
    config: &S3OutputConfig,
    dir: &Path,
    prefix: &str,
    compress_manifest: bool,
    now_secs: f64,
    retry_interval_secs: f64,
) -> Value {
    let prefix = normalize_prefix(prefix);
    let files = scan_queue_files(dir);
    let mut report_files: Vec<Value> = Vec::new();
    let mut counts = (0u32, 0u32, 0u32, 0u32, 0u32); // attempted, uploaded, failed, dropped, held/skipped

    for rel in &files {
        let path = dir.join(rel);
        let fp = fingerprint(&path);
        let entry = tracker
            .entries
            .entry(rel.clone())
            .or_insert_with(|| QueueEntry::new(fp));
        if entry.fingerprint != fp {
            // Content changed: queue it again with a fresh retry state.
            *entry = QueueEntry::new(fp);
            tracker.gate.pushed_files.remove(rel);
        }

        if entry.dropped {
            counts.4 += 1;
            report_files.push(entry.to_json(rel));
            continue;
        }
        if entry.uploaded {
            counts.4 += 1;
            report_files.push(entry.to_json(rel));
            continue;
        }
        // Master playlist: pushed once.
        if is_master_done(&tracker.gate, rel) {
            entry.uploaded = true;
            entry.last_action = "skipped".into();
            counts.4 += 1;
            report_files.push(entry.to_json(rel));
            continue;
        }
        // Variant gating: a non-master playlist is released only when every
        // referenced segment is already pushed.
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(err) => {
                entry.last_error = Some(format!("read: {err}"));
                entry.last_action = "failed".into();
                counts.2 += 1;
                report_files.push(entry.to_json(rel));
                continue;
            }
        };
        let manifest = is_manifest(rel);
        if manifest && !is_master_playlist(rel) {
            let text = String::from_utf8_lossy(&bytes);
            let refs = manifest_references(rel, &text);
            // Only gate on references that are part of this queue (existing
            // queued files); external refs are ignored.
            let queued_refs: Vec<String> = refs
                .into_iter()
                .filter(|reference| files.iter().any(|file| file == reference))
                .collect();
            if !tracker.gate.variant_ready(&queued_refs) {
                entry.last_action = "held".into();
                counts.4 += 1;
                report_files.push(entry.to_json(rel));
                continue;
            }
        }
        // Outer retry scheduling: a scheduled retry must wait until due.
        if entry.retry.outer_attempts > 0 && entry.retry.tries_left == 0 {
            if now_secs < entry.next_attempt_at_secs {
                entry.last_action = "retry_scheduled".into();
                counts.4 += 1;
                report_files.push(entry.to_json(rel));
                continue;
            }
        }
        if entry.retry.outer_attempts == 0 || entry.retry.tries_left == 0 {
            entry.retry.begin_round();
        }

        let key = format!("{prefix}{rel}");
        counts.0 += 1;
        // Local retry loop for the current outer round.
        loop {
            entry.local_tries = entry.local_tries.saturating_add(1);
            let result = if manifest {
                s3push::put_manifest(config, &key, &bytes, compress_manifest)
            } else {
                s3push::put_object(config, &key, &bytes)
            };
            match result {
                Ok(http) => {
                    entry.uploaded = true;
                    entry.dropped = false;
                    entry.last_error = None;
                    entry.last_action = "uploaded".into();
                    if is_master_playlist(rel) {
                        tracker.gate.push_master(rel);
                    } else {
                        tracker.gate.mark_pushed(rel);
                    }
                    let mut row = entry.to_json(rel);
                    row["key"] = json!(key);
                    row["status"] = json!(http.status);
                    row["bytes"] = json!(bytes.len());
                    row["compressed"] = json!(manifest && compress_manifest);
                    report_files.push(row);
                    counts.1 += 1;
                    break;
                }
                Err(err) => {
                    let message = err.to_string();
                    entry.last_error = Some(message.clone());
                    let outcome = entry.retry.local_failure();
                    match outcome {
                        RoundOutcome::RetryLocal => {
                            entry.last_action = "retrying".into();
                            continue;
                        }
                        RoundOutcome::ScheduleRetry => {
                            let wait = if retry_interval_secs.is_finite() {
                                retry_interval_secs.max(0.0)
                            } else {
                                DEFAULT_RETRY_INTERVAL_SECS
                            };
                            entry.next_attempt_at_secs = now_secs + wait;
                            entry.last_action = "retry_scheduled".into();
                            let mut row = entry.to_json(rel);
                            row["key"] = json!(key);
                            row["error"] = json!(message);
                            report_files.push(row);
                            counts.2 += 1;
                            break;
                        }
                        RoundOutcome::Drop => {
                            entry.dropped = true;
                            entry.last_action = "dropped".into();
                            let mut row = entry.to_json(rel);
                            row["key"] = json!(key);
                            row["error"] = json!(message);
                            report_files.push(row);
                            counts.3 += 1;
                            counts.2 += 1;
                            break;
                        }
                    }
                }
            }
        }
    }

    // Drop tracker entries for files that disappeared from the directory.
    tracker
        .entries
        .retain(|rel, _| files.iter().any(|file| file == rel));

    let held_or_skipped = counts.4;
    json!({
        "ok": true,
        "dir": dir.to_string_lossy().replace('\\', "/"),
        "prefix": prefix,
        "compress_manifest": compress_manifest,
        "now_secs": now_secs,
        "total_files": files.len(),
        "attempted": counts.0,
        "uploaded": counts.1,
        "failed": counts.2,
        "dropped": counts.3,
        "held_or_skipped": held_or_skipped,
        "master_pushed": tracker.gate.master_pushed,
        "files": report_files,
        "queue": PushDaemon::status_json_from(tracker),
    })
}

impl PushDaemon {
    fn status_json_from(tracker: &PushQueueTracker) -> Value {
        let entries: Vec<Value> = tracker
            .entries
            .iter()
            .map(|(path, entry)| entry.to_json(path))
            .collect();
        let mut pushed: Vec<&String> = tracker.gate.pushed_files.iter().collect();
        pushed.sort();
        json!({
            "master_pushed": tracker.gate.master_pushed,
            "pushed_files": pushed,
            "entries": entries,
        })
    }
}

/// Parse the env-driven serve-loop queue configuration:
/// `OCSTREAM_PUSH_QUEUE_DIR` (required), `OCSTREAM_PUSH_QUEUE_PREFIX`,
/// `OCSTREAM_PUSH_QUEUE_INTERVAL_MS` (default 1000, minimum 50).
pub fn env_queue_config() -> Option<(PathBuf, String, u64)> {
    let dir = std::env::var(PUSH_QUEUE_DIR_ENV)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())?;
    let prefix = std::env::var(PUSH_QUEUE_PREFIX_ENV).unwrap_or_default();
    let interval_ms = std::env::var(PUSH_QUEUE_INTERVAL_ENV)
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
        .unwrap_or(DEFAULT_ENV_POLL_MS)
        .max(50);
    Some((PathBuf::from(dir), prefix, interval_ms))
}

/// One env-driven pass (used by the serve loop): processes the configured
/// directory with the current output configuration and default policy values.
pub fn env_tick(daemon: &PushDaemon, config: &S3OutputConfig, dir: &Path, prefix: &str) -> Value {
    process_dir(
        &mut daemon.lock(),
        config,
        dir,
        prefix,
        true,
        now_epoch_secs(),
        DEFAULT_RETRY_INTERVAL_SECS,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    fn temp_dir(tag: &str) -> PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "ocstream-pushq-{tag}-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn config_for(port: u16) -> S3OutputConfig {
        S3OutputConfig {
            endpoint: format!("http://127.0.0.1:{port}"),
            bucket: "media-bucket".into(),
            access_key: "ak".into(),
            secret_key: "sk".into(),
            mode: crate::outputs::OutputMode::Push,
            region: "us-east-1".into(),
        }
    }

    /// Minimal loopback S3 stand-in answering `fail_first` requests with 500,
    /// then 200; records `(method, path, headers-lowercase, body)` per request.
    fn spawn_mock(
        fail_first: usize,
        expected: usize,
    ) -> (u16, std::sync::mpsc::Receiver<(String, String, String, Vec<u8>)>, std::thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (tx, rx) = std::sync::mpsc::channel();
        let handle = std::thread::spawn(move || {
            for index in 0..expected {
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
                let first = head.lines().next().unwrap_or("").to_string();
                let mut fields = first.split_whitespace();
                let method = fields.next().unwrap_or("").to_string();
                let path = fields.next().unwrap_or("").to_string();
                let body = buf[end..].to_vec();
                let _ = tx.send((method, path, head.to_ascii_lowercase(), body));
                let status = if index < fail_first {
                    "HTTP/1.1 500 Internal Server Error"
                } else {
                    "HTTP/1.1 200 OK"
                };
                let _ = stream.write_all(
                    format!("{status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes(),
                );
                let _ = stream.flush();
            }
        });
        (port, rx, handle)
    }

    #[test]
    fn prefix_normalization_refs_and_master_detection() {
        assert_eq!(normalize_prefix(""), "");
        assert_eq!(normalize_prefix("out/live"), "out/live/");
        assert_eq!(normalize_prefix("/out/live/"), "out/live/");
        assert!(is_manifest("a/index.m3u8"));
        assert!(is_manifest("a/manifest.mpd"));
        assert!(!is_manifest("a/seg0.ts"));
        assert!(is_master_playlist("master.m3u8"));
        assert!(!is_master_playlist("v1/index.m3u8"));

        let playlist = "#EXTM3U\n#EXTINF:2,\nseg000000.ts\n#EXTINF:2,\nsub/seg000001.ts?x=1\nhttps://cdn/x.ts\n";
        assert_eq!(
            manifest_references("v1/index.m3u8", playlist),
            vec!["v1/seg000000.ts".to_string(), "v1/sub/seg000001.ts".to_string()]
        );
        assert_eq!(
            manifest_references("index.m3u8", "#EXTM3U\nseg0.ts\n"),
            vec!["seg0.ts".to_string()]
        );
        let mpd = r#"<MPD><SegmentTemplate media="seg-$Number$.m4s"/><SegmentURL media="extra.m4s"/></MPD>"#;
        assert_eq!(
            manifest_references("dash/manifest.mpd", mpd),
            vec!["dash/seg-$Number$.m4s".to_string(), "dash/extra.m4s".to_string()]
        );
    }

    #[test]
    fn queue_uploads_segments_before_variant_playlist_with_gzip_prefix() {
        let dir = temp_dir("ok");
        std::fs::create_dir_all(dir.join("v1")).unwrap();
        std::fs::write(dir.join("v1/seg000000.ts"), vec![0x47u8; 188 * 3]).unwrap();
        std::fs::write(dir.join("v1/index.m3u8"), "#EXTM3U\n#EXTINF:2,\nseg000000.ts\n").unwrap();
        std::fs::write(dir.join("master.m3u8"), "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1\nv1/index.m3u8\n").unwrap();

        // 3 files -> 3 uploads: seg, v1/index.m3u8, master.m3u8.
        let (port, rx, server) = spawn_mock(0, 3);
        let config = config_for(port);
        let mut tracker = PushQueueTracker::default();
        // Pass 1: files sort as master.m3u8, v1/index.m3u8, v1/seg000000.ts;
        // the variant is held because its segment is not pushed yet.
        let report = process_dir(&mut tracker, &config, &dir, "live/run", true, 100.0, 10.0);
        assert_eq!(report["uploaded"], 2, "{report}");
        assert_eq!(report["failed"], 0);
        assert_eq!(report["dropped"], 0);
        assert_eq!(report["master_pushed"], true);
        // Pass 2: the referenced segment is pushed, so the variant is released.
        let report = process_dir(&mut tracker, &config, &dir, "live/run", true, 101.0, 10.0);
        assert_eq!(report["uploaded"], 1, "{report}");
        assert_eq!(report["attempted"], 1);

        let mut requests = Vec::new();
        for _ in 0..3 {
            requests.push(rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap());
        }
        server.join().unwrap();
        let keys: Vec<&str> = requests.iter().map(|(_, path, _, _)| path.as_str()).collect();
        assert!(keys.contains(&"/media-bucket/live/run/v1/seg000000.ts"), "{keys:?}");
        assert!(keys.contains(&"/media-bucket/live/run/v1/index.m3u8"), "{keys:?}");
        assert!(keys.contains(&"/media-bucket/live/run/master.m3u8"), "{keys:?}");
        for (method, path, head, body) in &requests {
            assert_eq!(method, "PUT");
            assert!(head.contains(&format!("host: 127.0.0.1:{port}")));
            assert!(head.contains("authorization: aws4-hmac-sha256"), "{head}");
            if path.ends_with(".m3u8") {
                // Manifest: stored-gzip body (magic 1f 8b) + content headers.
                assert!(head.contains("content-encoding: gzip"), "{head}");
                assert!(head.contains("content-type: application/vnd.apple.mpegurl"), "{head}");
                assert_eq!(&body[..2], &[0x1f, 0x8b]);
            } else {
                assert!(!head.contains("content-encoding: gzip"));
                assert_eq!(body.len(), 188 * 3);
            }
        }
        // Third pass: everything already uploaded, no network attempts.
        let again = process_dir(&mut tracker, &config, &dir, "live/run", true, 102.0, 10.0);
        assert_eq!(again["attempted"], 0);
        assert_eq!(again["uploaded"], 0);
        assert_eq!(again["held_or_skipped"], 3);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn variant_playlist_is_held_until_referenced_segments_are_pushed() {
        let dir = temp_dir("gate");
        std::fs::write(dir.join("index.m3u8"), "#EXTM3U\n#EXTINF:2,\nseg000000.ts\n").unwrap();
        std::fs::write(dir.join("seg000000.ts"), vec![0x47u8; 188]).unwrap();
        // Only one request expected for seg000000.ts; playlist should be held
        // in the first pass because seg isn't pushed yet when the scan reaches it.
        let (port, rx, server) = spawn_mock(0, 2);
        let config = config_for(port);
        let mut tracker = PushQueueTracker::default();
        let report = process_dir(&mut tracker, &config, &dir, "", false, 10.0, 10.0);
        // Files sorted: index.m3u8 comes first -> held; seg pushed in same pass.
        assert_eq!(report["uploaded"], 1, "{report}");
        let held = report["files"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["path"] == "index.m3u8")
            .unwrap();
        assert_eq!(held["last_action"], "held");
        assert!(tracker.gate.variant_ready(&["seg000000.ts".to_string()]));
        // Second pass releases the variant playlist.
        let report = process_dir(&mut tracker, &config, &dir, "", false, 11.0, 10.0);
        assert_eq!(report["uploaded"], 1, "{report}");
        let mut seen = Vec::new();
        for _ in 0..2 {
            seen.push(rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap().1);
        }
        server.join().unwrap();
        assert!(seen.contains(&"/media-bucket/seg000000.ts".to_string()));
        assert!(seen.contains(&"/media-bucket/index.m3u8".to_string()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn retry_policy_first_round_two_tries_later_one_then_drop_after_three_outer() {
        let dir = temp_dir("retry");
        std::fs::write(dir.join("segment.ts"), b"media-bytes").unwrap();
        // 2 (round 1) + 1 (round 2) + 1 (round 3) = 4 failing requests.
        let (port, rx, server) = spawn_mock(4, 4);
        let config = config_for(port);
        let mut tracker = PushQueueTracker::default();
        // Pass 1 at t=100: first round performs 2 local tries and schedules a retry.
        let r1 = process_dir(&mut tracker, &config, &dir, "p", false, 100.0, 10.0);
        assert_eq!(r1["failed"], 1, "{r1}");
        assert_eq!(r1["dropped"], 0);
        let row = &r1["files"][0];
        assert_eq!(row["outer_attempts"], 1);
        assert_eq!(row["tries_left"], 0);
        assert_eq!(row["local_tries"], 2);
        assert_eq!(row["last_action"], "retry_scheduled");
        assert_eq!(row["next_attempt_at_secs"], 110.0);
        assert!(row["error"].as_str().unwrap().contains("500"));

        // Before the retry interval elapses: no attempt.
        let early = process_dir(&mut tracker, &config, &dir, "p", false, 109.0, 10.0);
        assert_eq!(early["attempted"], 0);
        assert_eq!(early["files"][0]["last_action"], "retry_scheduled");

        // Pass 2 at t=110: later rounds get exactly one local try.
        let r2 = process_dir(&mut tracker, &config, &dir, "p", false, 110.0, 10.0);
        let row = &r2["files"][0];
        assert_eq!(row["outer_attempts"], 2);
        assert_eq!(row["local_tries"], 3);
        assert_eq!(row["last_action"], "retry_scheduled");
        assert_eq!(row["next_attempt_at_secs"], 120.0);

        // Pass 3 at t=120: third failure drops the file.
        let r3 = process_dir(&mut tracker, &config, &dir, "p", false, 120.0, 10.0);
        assert_eq!(r3["dropped"], 1, "{r3}");
        assert_eq!(r3["failed"], 1);
        let row = &r3["files"][0];
        assert_eq!(row["outer_attempts"], 3);
        assert_eq!(row["dropped"], true);
        assert_eq!(row["local_tries"], 4);
        // Dropped files stay dropped on later passes.
        let r4 = process_dir(&mut tracker, &config, &dir, "p", false, 999.0, 10.0);
        assert_eq!(r4["attempted"], 0);
        assert_eq!(r4["files"][0]["dropped"], true);
        drop(rx);
        server.join().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn changed_manifest_content_is_requeued_and_uploaded_again() {
        let dir = temp_dir("changed");
        let manifest = dir.join("index.m3u8");
        std::fs::write(&manifest, "#EXTM3U\n#EXTINF:2,\nseg0.ts\n").unwrap();
        std::fs::write(dir.join("seg0.ts"), vec![1u8; 188]).unwrap();
        let (port, rx, server) = spawn_mock(0, 4);
        let config = config_for(port);
        let mut tracker = PushQueueTracker::default();
        // Pass 1: index is held (seg0 not yet pushed), seg0 is uploaded.
        let r = process_dir(&mut tracker, &config, &dir, "", false, 1.0, 10.0);
        assert_eq!(r["uploaded"], 1, "{r}");
        // Pass 2: seg0 is pushed, so the original playlist is released.
        let r = process_dir(&mut tracker, &config, &dir, "", false, 1.5, 10.0);
        assert_eq!(r["uploaded"], 1, "{r}");
        // Update the playlist content (new mtime/len) and add segment 2.
        std::thread::sleep(std::time::Duration::from_millis(30));
        std::fs::write(&manifest, "#EXTM3U\n#EXTINF:2,\nseg0.ts\n#EXTINF:2,\nseg1.ts\n").unwrap();
        std::fs::write(dir.join("seg1.ts"), vec![2u8; 188]).unwrap();
        // Pass 3: changed index is re-queued but held (seg1 missing); seg0 is
        // skipped unchanged; seg1 is uploaded.
        let r = process_dir(&mut tracker, &config, &dir, "", false, 2.0, 10.0);
        assert_eq!(r["uploaded"], 1, "{r}");
        assert_eq!(r["attempted"], 1, "{r}");
        // Pass 4: the updated playlist is uploaded.
        let r = process_dir(&mut tracker, &config, &dir, "", false, 3.0, 10.0);
        assert_eq!(r["uploaded"], 1, "{r}");
        let mut paths = Vec::new();
        for _ in 0..4 {
            paths.push(rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap().1);
        }
        server.join().unwrap();
        let count = |wanted: &str| paths.iter().filter(|p| p.as_str() == wanted).count();
        assert_eq!(count("/media-bucket/seg0.ts"), 1);
        assert_eq!(count("/media-bucket/seg1.ts"), 1);
        assert_eq!(count("/media-bucket/index.m3u8"), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
