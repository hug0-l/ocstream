//! Windows named-pipe transport for the recovered process-isolation handshake
//! (`net.pipe://localhost/{Manager}` maps to `\\.\pipe\{Manager}`).
//!
//! The manager creates the pipe, a worker connects within the connect timeout
//! (default 15 s, matching 40 x 250 ms + margin), sends a small UTF-8 handshake
//! line such as its uuid, and the manager replies on the same full-duplex pipe.

#![cfg(windows)]

use std::ffi::c_void;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::windows::io::{FromRawHandle, RawHandle};
use std::sync::mpsc;
use std::time::{Duration, Instant};

pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
pub const HANDLER_TIMEOUT: Duration = Duration::from_secs(30);

const PIPE_ACCESS_DUPLEX: u32 = 0x0000_0003;
const PIPE_TYPE_BYTE_READMODE_BYTE_WAIT: u32 = 0x0000_0000;
const PIPE_UNLIMITED_INSTANCES: u32 = 255;
const INVALID_HANDLE_VALUE: *mut c_void = -1isize as *mut c_void;
const ERROR_PIPE_CONNECTED: u32 = 535;

#[link(name = "kernel32")]
extern "system" {
    fn CreateNamedPipeW(
        name: *const u16,
        open_mode: u32,
        pipe_mode: u32,
        max_instances: u32,
        out_buffer_size: u32,
        in_buffer_size: u32,
        default_timeout: u32,
        security_attributes: *mut c_void,
    ) -> *mut c_void;
    fn ConnectNamedPipe(handle: *mut c_void, overlapped: *mut c_void) -> i32;
    fn WaitNamedPipeW(name: *const u16, timeout_ms: u32) -> i32;
}

/// Convert a logical pipe URL or bare name into `\\.\pipe\<name>`.
pub fn pipe_path(name: &str) -> String {
    let trimmed = name.trim();
    if trimmed.starts_with(r"\\.\pipe\") {
        return trimmed.to_string();
    }
    let bare = name
        .trim()
        .strip_prefix("net.pipe://localhost/")
        .or_else(|| name.trim().strip_prefix("net.pipe://localhost\\"))
        .unwrap_or(trimmed)
        .trim_start_matches(['/', '\\']);
    format!(r"\\.\pipe\{bare}")
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Server side: create the named pipe and wait for one client connection.
pub fn create_server_pipe(name: &str) -> io::Result<File> {
    let path = pipe_path(name);
    let wpath = wide(&path);
    let handle = unsafe {
        CreateNamedPipeW(
            wpath.as_ptr(),
            PIPE_ACCESS_DUPLEX,
            PIPE_TYPE_BYTE_READMODE_BYTE_WAIT,
            PIPE_UNLIMITED_INSTANCES,
            4096,
            4096,
            0,
            std::ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE || handle.is_null() {
        return Err(io::Error::last_os_error());
    }
    let connected = unsafe { ConnectNamedPipe(handle, std::ptr::null_mut()) };
    if connected == 0 {
        let err = io::Error::last_os_error();
        if err.raw_os_error() != Some(ERROR_PIPE_CONNECTED as i32) {
            unsafe {
                // Close the handle on failure.
                let _ = File::from_raw_handle(handle as RawHandle);
            }
            return Err(err);
        }
    }
    Ok(unsafe { File::from_raw_handle(handle as RawHandle) })
}

/// Client side: wait up to `timeout` for the pipe and open it.
pub fn connect_client_pipe(name: &str, timeout: Duration) -> io::Result<File> {
    let path = pipe_path(name);
    let deadline = Instant::now() + timeout;
    loop {
        match OpenOptions::new().read(true).write(true).open(&path) {
            Ok(file) => return Ok(file),
            Err(err) => {
                if Instant::now() >= deadline {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        format!("no connection to {path} within {:?}: {err}", timeout),
                    ));
                }
                let wpath = wide(&path);
                unsafe {
                    WaitNamedPipeW(wpath.as_ptr(), 50);
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }
}

/// Read a single newline-terminated UTF-8 handshake line.
pub fn read_line(pipe: &mut File) -> io::Result<String> {
    let mut out = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        let n = pipe.read(&mut byte)?;
        if n == 0 {
            break;
        }
        if byte[0] == b'\n' {
            break;
        }
        if byte[0] != b'\r' {
            out.push(byte[0]);
        }
        if out.len() > 4096 {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "handshake line too long"));
        }
    }
    String::from_utf8(out).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// Manager side handshake: wait for the worker line, reply with `ack`, keep the
/// pipe open and return it together with the worker's uuid.
pub fn accept_worker(name: &str, ack: &str) -> io::Result<(File, String)> {
    let mut pipe = create_server_pipe(name)?;
    let worker_id = read_line(&mut pipe)?;
    if worker_id.trim().is_empty() {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "empty worker handshake"));
    }
    pipe.write_all(format!("{ack}\n").as_bytes())?;
    pipe.flush()?;
    Ok((pipe, worker_id))
}

/// Worker side handshake: connect, send `uuid\n`, wait for the manager ack.
pub fn connect_and_handshake(name: &str, uuid: &str, timeout: Duration) -> io::Result<File> {
    let mut pipe = connect_client_pipe(name, timeout)?;
    pipe.write_all(format!("{uuid}\n").as_bytes())?;
    pipe.flush()?;
    let reply = read_line(&mut pipe)?;
    if reply.trim().is_empty() {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "empty manager ack"));
    }
    Ok(pipe)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_net_pipe_urls_to_win32_pipe_paths() {
        assert_eq!(pipe_path("net.pipe://localhost/livesource"), r"\\.\pipe\livesource");
        assert_eq!(pipe_path("LiveManager"), r"\\.\pipe\LiveManager");
        assert_eq!(pipe_path(r"\\.\pipe\abc"), r"\\.\pipe\abc");
    }

    #[test]
    fn manager_worker_handshake_roundtrip_over_named_pipe() {
        let name = format!("openstage-test-{}-{}", std::process::id(), line!());
        let (tx, rx) = mpsc::channel();
        let server_name = name.clone();
        let server = std::thread::spawn(move || {
            let (mut pipe, worker) = accept_worker(&server_name, "connected").unwrap();
            tx.send(worker).unwrap();
            let mut buf = [0u8; 5];
            pipe.read_exact(&mut buf).unwrap();
            pipe.write_all(b"pong!").unwrap();
            buf
        });
        let mut client = connect_and_handshake(&name, "uuid-1234", Duration::from_secs(5)).unwrap();
        client.write_all(b"hello").unwrap();
        let mut reply = [0u8; 5];
        client.read_exact(&mut reply).unwrap();
        assert_eq!(&reply, b"pong!");
        assert_eq!(rx.recv().unwrap(), "uuid-1234");
        assert_eq!(&server.join().unwrap(), b"hello");
    }

    #[test]
    fn connect_times_out_when_no_manager_listens() {
        let name = format!("openstage-missing-{}-{}", std::process::id(), line!());
        let err = connect_and_handshake(&name, "uuid", Duration::from_millis(80)).unwrap_err();
        assert!(err.to_string().contains("no connection"), "{err}");
    }
}
