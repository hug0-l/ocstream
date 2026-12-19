//! RTMP ingest handshake and accepted-socket handoff.
//!
//! Performs the simple RTMP handshake (C0+C1 → S0+S1+S2(=C1) → C2) on a
//! blocking listener and moves each accepted `TcpStream` to a worker thread
//! through a channel, mirroring the recovered ingest behaviour where the
//! accepted client socket is handed to a per-source worker.

use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;

pub const RTMP_VERSION: u8 = 3;
pub const HANDSHAKE_SIZE: usize = 1536;

/// Complete the server side of the simple RTMP handshake on `stream`.
pub fn server_handshake(stream: &mut TcpStream) -> io::Result<()> {
    let mut c0 = [0u8; 1];
    stream.read_exact(&mut c0)?;
    if c0[0] != RTMP_VERSION {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("unsupported RTMP version {}", c0[0]),
        ));
    }
    let mut c1 = [0u8; HANDSHAKE_SIZE];
    stream.read_exact(&mut c1)?;
    let mut s0 = [0u8; 1];
    s0[0] = RTMP_VERSION;
    let s1 = [0u8; HANDSHAKE_SIZE];
    stream.write_all(&s0)?;
    stream.write_all(&s1)?;
    stream.write_all(&c1)?; // S2 echoes C1
    stream.flush()?;
    let mut c2 = [0u8; HANDSHAKE_SIZE];
    stream.read_exact(&mut c2)?;
    Ok(())
}

/// Complete the client side of the simple RTMP handshake on `stream`.
pub fn client_handshake(stream: &mut TcpStream) -> io::Result<()> {
    let c0 = [RTMP_VERSION];
    let c1 = [0u8; HANDSHAKE_SIZE];
    stream.write_all(&c0)?;
    stream.write_all(&c1)?;
    stream.flush()?;
    let mut s0 = [0u8; 1];
    let mut s1 = [0u8; HANDSHAKE_SIZE];
    let mut s2 = [0u8; HANDSHAKE_SIZE];
    stream.read_exact(&mut s0)?;
    stream.read_exact(&mut s1)?;
    stream.read_exact(&mut s2)?;
    if s0[0] != RTMP_VERSION {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("unsupported server RTMP version {}", s0[0]),
        ));
    }
    if s2 != c1 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "S2 did not echo C1"));
    }
    stream.write_all(&[0u8; HANDSHAKE_SIZE])?;
    stream.flush()?;
    Ok(())
}

/// Ingest server: accept RTMP clients, complete handshakes, and hand each
/// stream to a worker thread. Returns the sender of accepted streams along
/// with the join handle for `connections` accepts.
pub fn start_ingest(
    listener: TcpListener,
    connections: usize,
) -> (Receiver<TcpStream>, thread::JoinHandle<()>) {
    let (tx, rx) = mpsc::channel();
    let handle = thread::spawn(move || {
        for _ in 0..connections {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    if server_handshake(&mut stream).is_ok() {
                        let _ = tx.send(stream);
                    }
                }
                Err(_) => break,
            }
        }
    });
    (rx, handle)
}

/// Shared broadcast sink for accepted streams (convenience wrapper used by
/// per-source worker pools).
#[derive(Clone)]
pub struct StreamFanout {
    senders: Arc<Mutex<Vec<Sender<TcpStream>>>>,
}

impl Default for StreamFanout {
    fn default() -> Self {
        Self::new()
    }
}

impl StreamFanout {
    pub fn new() -> Self {
        Self { senders: Arc::new(Mutex::new(Vec::new())) }
    }

    pub fn subscribe(&self) -> Receiver<TcpStream> {
        let (tx, rx) = mpsc::channel();
        self.senders.lock().unwrap_or_else(|e| e.into_inner()).push(tx);
        rx
    }

    pub fn dispatch(&self, stream: TcpStream) {
        let mut guard = self.senders.lock().unwrap_or_else(|e| e.into_inner());
        guard.retain(|tx| match stream.try_clone() {
            Ok(clone) => tx.send(clone).is_ok(),
            Err(_) => false,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpStream as StdStream;

    #[test]
    fn server_handshake_and_socket_handoff_to_worker() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (rx, server) = start_ingest(listener, 1);
        let worker = thread::spawn(move || {
            let mut stream = rx.recv_timeout(std::time::Duration::from_secs(5)).expect("handoff");
            let mut buf = [0u8; 5];
            stream.read_exact(&mut buf).unwrap();
            // Reply on the same handed-off socket.
            stream.write_all(b"pong!").unwrap();
            buf
        });
        let mut client = StdStream::connect(addr).unwrap();
        client.set_read_timeout(Some(std::time::Duration::from_secs(5))).unwrap();
        client_handshake(&mut client).unwrap();
        client.write_all(b"hello").unwrap();
        let mut reply = [0u8; 5];
        client.read_exact(&mut reply).unwrap();
        assert_eq!(&reply, b"pong!");
        assert_eq!(&worker.join().unwrap(), b"hello");
        server.join().unwrap();
    }

    #[test]
    fn handshake_rejects_bad_version() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            server_handshake(&mut stream)
        });
        let mut client = StdStream::connect(addr).unwrap();
        client.write_all(&[0x06]).unwrap();
        client.write_all(&[0u8; HANDSHAKE_SIZE]).unwrap();
        let err = server.join().unwrap().unwrap_err();
        assert!(err.to_string().contains("unsupported RTMP version"));
    }
}
