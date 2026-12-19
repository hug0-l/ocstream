//! OpenCapture Stream command-line entry point.
//!
//! Usage: `ocstream version | serve <port> | gen-config <path>`

use std::fs;
use std::net::TcpListener;
use std::process::ExitCode;
use std::sync::{Arc, Mutex};

use ocstream::http::{self, AppState};
use ocstream::{identity, worker, ws, OidMap, S3OutputConfig, SnmpAgentConfig};
use serde_json::{json, Value};

fn usage() -> ExitCode {
    eprintln!("usage: ocstream version | serve <port> | serve-ws <port> | gen-config <path>");
    ExitCode::from(64)
}

/// Hidden internal command run by real per-channel worker child processes:
/// `ocstream worker --kind program|encode|preview --channel <id> [--id <guid>]`.
///
/// Intentionally absent from the public usage text. Exit code 64 signals
/// malformed arguments so the parent sees an immediate failure.
fn cmd_worker(args: &[String]) -> ExitCode {
    let worker_usage = || {
        eprintln!(
            "usage: ocstream worker --kind program|encode|preview --channel <id> [--id <guid>]"
        );
        ExitCode::from(64)
    };
    let mut kind = None;
    let mut channel = None;
    let mut id: Option<String> = None;
    let mut index = 0usize;
    while index < args.len() {
        match args[index].as_str() {
            "--kind" => {
                index += 1;
                match args.get(index).and_then(|value| worker::parse_kind(value)) {
                    Some(parsed) => kind = Some(parsed),
                    None => {
                        eprintln!("ocstream worker: --kind must be program, encode or preview");
                        return ExitCode::from(64);
                    }
                }
            }
            "--channel" => {
                index += 1;
                match args
                    .get(index)
                    .and_then(|value| value.parse::<u32>().ok())
                    .filter(|value| *value > 0)
                {
                    Some(parsed) => channel = Some(parsed),
                    None => {
                        eprintln!("ocstream worker: --channel must be a positive integer");
                        return ExitCode::from(64);
                    }
                }
            }
            "--id" => {
                index += 1;
                match args.get(index) {
                    Some(value) if !value.trim().is_empty() && value.trim().len() <= 128 => {
                        id = Some(value.trim().to_string());
                    }
                    _ => {
                        eprintln!("ocstream worker: --id requires a non-empty value");
                        return ExitCode::from(64);
                    }
                }
            }
            other => {
                eprintln!("ocstream worker: unknown argument '{other}'");
                return worker_usage();
            }
        }
        index += 1;
    }
    let (Some(kind), Some(channel)) = (kind, channel) else {
        return worker_usage();
    };
    worker::run_worker(kind, channel, id)
}

fn cmd_version() -> ExitCode {
    println!("{}", identity::version_string());
    ExitCode::SUCCESS
}

fn cmd_serve(port_text: &str) -> ExitCode {
    let port: u16 = match port_text.parse::<u16>() {
        Ok(port) if port > 0 => port,
        _ => {
            eprintln!("ocstream: port must be an integer in 1..=65535");
            return ExitCode::from(64);
        }
    };

    // Load persisted state before binding. A corrupt/invalid state file is a
    // startup error (exit 1) and is left untouched on disk.
    let state_path = AppState::default_state_path();
    let mut state = match AppState::load_or_new(&state_path) {
        Ok(state) => state,
        Err(err) => {
            eprintln!(
                "ocstream: cannot load state from {}: {err}",
                state_path.display()
            );
            return ExitCode::from(1);
        }
    };

    let listener = match TcpListener::bind(("127.0.0.1", port)) {
        Ok(listener) => listener,
        Err(err) => {
            eprintln!("ocstream: cannot bind 127.0.0.1:{port}: {err}");
            return ExitCode::from(6);
        }
    };

    eprintln!(
        "ocstream: HTTP API listening on http://127.0.0.1:{port} (state file: {}; Ctrl+C to stop)",
        state_path.display()
    );
    if let Err(err) = http::serve(&mut state, listener) {
        eprintln!("ocstream: server stopped with error: {err}");
        return ExitCode::from(1);
    }
    ExitCode::SUCCESS
}

fn cmd_serve_ws(port_text: &str) -> ExitCode {
    let port: u16 = match port_text.parse::<u16>() {
        Ok(port) if port > 0 => port,
        _ => {
            eprintln!("ocstream: port must be an integer in 1..=65535");
            return ExitCode::from(64);
        }
    };
    let state_path = AppState::default_state_path();
    let state = match AppState::load_or_new(&state_path) {
        Ok(state) => state,
        Err(err) => {
            eprintln!(
                "ocstream: cannot load state from {}: {err}",
                state_path.display()
            );
            return ExitCode::from(1);
        }
    };
    let listener = match TcpListener::bind(("127.0.0.1", port)) {
        Ok(listener) => listener,
        Err(err) => {
            eprintln!("ocstream: cannot bind 127.0.0.1:{port}: {err}");
            return ExitCode::from(6);
        }
    };
    eprintln!(
        "ocstream: WebSocket command server listening on ws://127.0.0.1:{port} (state file: {}; Ctrl+C to stop)",
        state_path.display()
    );
    let state = Arc::new(Mutex::new(state));
    if let Err(err) = ws::serve_shared(state, listener) {
        eprintln!("ocstream: server stopped with error: {err}");
        return ExitCode::from(1);
    }
    ExitCode::SUCCESS
}

/// Generated config mirrors `AppState::new()` defaults plus the product identity.
fn generated_config() -> Value {
    json!({
        "product": identity::info().to_json(),
        "outputs": S3OutputConfig::default().to_json(),
        "snmp": SnmpAgentConfig::default().to_json(),
        "snmp_oids": OidMap::placeholder().to_json(),
    })
}

fn cmd_gen_config(path: &str) -> ExitCode {
    let config = generated_config();
    let mut text = match serde_json::to_string_pretty(&config) {
        Ok(text) => text,
        Err(err) => {
            eprintln!("ocstream: cannot serialize config: {err}");
            return ExitCode::from(1);
        }
    };
    text.push('\n');
    match fs::write(path, text) {
        Ok(()) => {
            println!("wrote {path}");
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("ocstream: cannot write {path}: {err}");
            ExitCode::from(74)
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [command] if matches!(command.as_str(), "version" | "--version") => cmd_version(),
        [command, port] if command.as_str() == "serve" => cmd_serve(port),
        [command, port] if command.as_str() == "serve-ws" => cmd_serve_ws(port),
        [command, path] if command.as_str() == "gen-config" => cmd_gen_config(path),
        [command, rest @ ..] if command.as_str() == "worker" => cmd_worker(rest),
        [command] if matches!(command.as_str(), "-h" | "--help") => {
            println!("usage: ocstream version | serve <port> | serve-ws <port> | gen-config <path>");
            ExitCode::SUCCESS
        }
        _ => usage(),
    }
}
