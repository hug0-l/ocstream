//! Hidden worker process loop: `ocstream worker --kind <kind> --channel <id> [--id <guid>]`.
//!
//! Each per-channel worker (`program`, `encode`, `preview`) is a real child
//! process running [`run_worker`]. On startup it prints one JSON `ready` line
//! with its `pid` and `kind`, then emits a JSON `heartbeat` line every 500 ms.
//! The process exits cleanly when its stdin reaches EOF (the parent closed the
//! pipe or died), when its stdout can no longer be written (broken pipe), or
//! when it is terminated by SIGTERM / `Child::kill` / any OS kill signal.

use std::io::{self, Read, Write};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use crate::channel::WorkerKind;

/// Heartbeat period: one JSON heartbeat line is written every 500 ms.
pub const HEARTBEAT_INTERVAL: Duration = Duration::from_millis(500);
/// Slice used to wait for a heartbeat deadline while still noticing stdin EOF.
const STDIN_POLL_SLICE: Duration = Duration::from_millis(25);

/// Parse a `--kind` argument (`program`, `encode`, `preview`; ASCII
/// case-insensitive, surrounding whitespace ignored).
pub fn parse_kind(text: &str) -> Option<WorkerKind> {
    match text.trim().to_ascii_lowercase().as_str() {
        "program" => Some(WorkerKind::Program),
        "encode" => Some(WorkerKind::Encode),
        "preview" => Some(WorkerKind::Preview),
        _ => None,
    }
}

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

fn write_json_line(value: &Value) -> io::Result<()> {
    let stdout = io::stdout();
    let mut out = stdout.lock();
    serde_json::to_writer(&mut out, value).map_err(io::Error::other)?;
    out.write_all(b"\n")?;
    out.flush()
}

/// Run the worker loop until stdin EOF, a broken stdout pipe, or an external
/// termination signal. Returns `ExitCode::SUCCESS` on stdin EOF / broken pipe.
pub fn run_worker(kind: WorkerKind, channel_id: u32, worker_id: Option<String>) -> ExitCode {
    let pid = std::process::id();
    let stdin_closed = Arc::new(AtomicBool::new(false));

    // A dedicated reader blocks on stdin; any bytes are ignored, EOF sets the flag.
    let flag = Arc::clone(&stdin_closed);
    let _reader = std::thread::spawn(move || {
        let mut stdin = io::stdin();
        let mut buf = [0u8; 256];
        loop {
            match stdin.read(&mut buf) {
                Ok(0) => break,
                Ok(_) => continue,
                Err(ref err) if err.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
        flag.store(true, Ordering::SeqCst);
    });

    let id_json = match &worker_id {
        Some(id) => json!(id),
        None => Value::Null,
    };
    let ready = json!({
        "event": "ready",
        "pid": pid,
        "kind": kind.as_str(),
        "channel": channel_id,
        "id": id_json,
        "ts_ms": now_epoch_ms(),
    });
    // A closed stdout means the parent is gone: exit immediately.
    if write_json_line(&ready).is_err() {
        return ExitCode::SUCCESS;
    }

    let mut heartbeats: u64 = 0;
    loop {
        let mut elapsed = Duration::ZERO;
        while elapsed < HEARTBEAT_INTERVAL {
            if stdin_closed.load(Ordering::SeqCst) {
                break;
            }
            let slice = (HEARTBEAT_INTERVAL - elapsed).min(STDIN_POLL_SLICE);
            std::thread::sleep(slice);
            elapsed += slice;
        }
        if stdin_closed.load(Ordering::SeqCst) {
            let exit = json!({
                "event": "exit",
                "pid": pid,
                "kind": kind.as_str(),
                "channel": channel_id,
                "reason": "stdin_eof",
                "heartbeats": heartbeats,
                "ts_ms": now_epoch_ms(),
            });
            let _ = write_json_line(&exit);
            return ExitCode::SUCCESS;
        }
        heartbeats = heartbeats.saturating_add(1);
        let heartbeat = json!({
            "event": "heartbeat",
            "pid": pid,
            "kind": kind.as_str(),
            "channel": channel_id,
            "seq": heartbeats,
            "ts_ms": now_epoch_ms(),
        });
        if write_json_line(&heartbeat).is_err() {
            // Parent closed our stdout pipe; do not linger as an orphan.
            return ExitCode::SUCCESS;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_kind_accepts_the_three_worker_kinds() {
        assert_eq!(parse_kind("program"), Some(WorkerKind::Program));
        assert_eq!(parse_kind("encode"), Some(WorkerKind::Encode));
        assert_eq!(parse_kind("preview"), Some(WorkerKind::Preview));
        assert_eq!(parse_kind(" PREVIEW "), Some(WorkerKind::Preview));
        for bad in ["", "worker", "program1", "channel"] {
            assert_eq!(parse_kind(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn heartbeat_interval_is_500ms() {
        assert_eq!(HEARTBEAT_INTERVAL, Duration::from_millis(500));
    }
}
