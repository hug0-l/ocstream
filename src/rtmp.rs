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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RtmpMessage {
    pub timestamp: u32,
    pub type_id: u8,
    pub stream_id: u32,
    pub payload: Vec<u8>,
}

#[derive(Debug, Clone, Default)]
struct ChunkState {
    timestamp: u32,
    timestamp_delta: u32,
    message_length: u32,
    message_type: u8,
    message_stream_id: u32,
    payload: Vec<u8>,
    in_progress: bool,
    extended: bool,
}

impl ChunkState {
    fn message_complete(&self) -> bool {
        self.in_progress && self.payload.len() >= self.message_length as usize
    }
}

/// Streaming RTMP chunk reader implementing chunk basic/message headers (fmt
/// 0..3, 1/2/3-byte chunk stream ids, extended timestamp) and chunk assembly.
pub struct RtmpChunkReader<R: Read> {
    reader: R,
    chunk_size: usize,
    streams: std::collections::HashMap<u32, ChunkState>,
}

impl<R: Read> RtmpChunkReader<R> {
    pub fn new(reader: R) -> Self {
        Self { reader, chunk_size: 128, streams: std::collections::HashMap::new() }
    }

    /// Negotiated inbound chunk size (default 128; update from SetChunkSize).
    pub fn set_chunk_size(&mut self, size: usize) {
        if (1..=0x7FFF_FFFF).contains(&size) {
            self.chunk_size = size;
        }
    }

    fn read_u8(&mut self) -> io::Result<u8> {
        let mut b = [0u8; 1];
        self.reader.read_exact(&mut b)?;
        Ok(b[0])
    }

    fn read_u24_be(&mut self) -> io::Result<u32> {
        let mut b = [0u8; 3];
        self.reader.read_exact(&mut b)?;
        Ok(((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32)
    }

    /// Read one complete RTMP message (possibly spanning several chunks).
    pub fn read_message(&mut self) -> io::Result<RtmpMessage> {
        loop {
            let b0 = self.read_u8()?;
            let fmt = (b0 >> 6) & 3;
            let mut csid = (b0 & 0x3F) as u32;
            if csid == 0 {
                csid = self.read_u8()? as u32 + 64;
            } else if csid == 1 {
                let b1 = self.read_u8()? as u32;
                let b2 = self.read_u8()? as u32;
                csid = b1 + b2 * 256 + 64;
            }
            let mut st = self.streams.get(&csid).cloned().unwrap_or_default();
            match fmt {
                0 => {
                    let ts = self.read_u24_be()?;
                    st.message_length = self.read_u24_be()?;
                    st.message_type = self.read_u8()?;
                    let mut sid = [0u8; 4];
                    self.reader.read_exact(&mut sid)?;
                    st.message_stream_id = u32::from_le_bytes(sid) & 0x7FFF_FFFF;
                    st.extended = ts == 0xFF_FFFF;
                    if st.extended {
                        let mut ext = [0u8; 4];
                        self.reader.read_exact(&mut ext)?;
                        st.timestamp = u32::from_be_bytes(ext);
                    } else {
                        st.timestamp = ts;
                    }
                    st.timestamp_delta = 0;
                    st.payload.clear();
                    st.in_progress = true;
                }
                1 => {
                    let delta = self.read_u24_be()?;
                    st.message_length = self.read_u24_be()?;
                    st.message_type = self.read_u8()?;
                    st.extended = delta == 0xFF_FFFF;
                    st.timestamp_delta = if st.extended {
                        let mut ext = [0u8; 4];
                        self.reader.read_exact(&mut ext)?;
                        u32::from_be_bytes(ext)
                    } else {
                        delta
                    };
                    st.timestamp = st.timestamp.wrapping_add(st.timestamp_delta);
                    st.payload.clear();
                    st.in_progress = true;
                }
                2 => {
                    let delta = self.read_u24_be()?;
                    st.extended = delta == 0xFF_FFFF;
                    st.timestamp_delta = if st.extended {
                        let mut ext = [0u8; 4];
                        self.reader.read_exact(&mut ext)?;
                        u32::from_be_bytes(ext)
                    } else {
                        delta
                    };
                    st.timestamp = st.timestamp.wrapping_add(st.timestamp_delta);
                    st.payload.clear();
                    st.in_progress = true;
                }
                _ => {
                    // fmt3: continuation chunk, or a fresh message reusing the last header.
                    let starts_new = !st.in_progress || st.message_complete();
                    if st.extended {
                        let mut ext = [0u8; 4];
                        self.reader.read_exact(&mut ext)?;
                        if starts_new {
                            st.timestamp_delta = u32::from_be_bytes(ext);
                        }
                    }
                    if starts_new {
                        st.timestamp = st.timestamp.wrapping_add(st.timestamp_delta);
                        st.payload.clear();
                        st.in_progress = true;
                    }
                }
            }
            let have = st.payload.len();
            let total = st.message_length as usize;
            if have < total {
                let take = (total - have).min(self.chunk_size);
                let mut chunk = vec![0u8; take];
                self.reader.read_exact(&mut chunk)?;
                st.payload.extend_from_slice(&chunk);
            }
            if st.payload.len() >= st.message_length as usize {
                let payload = std::mem::take(&mut st.payload);
                st.in_progress = false;
                let message = RtmpMessage {
                    timestamp: st.timestamp,
                    type_id: st.message_type,
                    stream_id: st.message_stream_id,
                    payload,
                };
                if message.type_id == 1 && message.payload.len() >= 4 {
                    let size = u32::from_be_bytes([
                        message.payload[0],
                        message.payload[1],
                        message.payload[2],
                        message.payload[3],
                    ]) & 0x7FFF_FFFF;
                    if size > 0 {
                        self.chunk_size = size as usize;
                    }
                }
                self.streams.insert(csid, st);
                return Ok(message);
            }
            self.streams.insert(csid, st);
        }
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
    fn chunk_reader_assembles_fmt0_fmt3_continuation_and_fmt1_delta() {
        let mut bytes: Vec<u8> = Vec::new();
        // fmt0, csid 4, timestamp 1000, length 200, type 8 (audio), stream id 1 LE.
        bytes.push(0x04);
        bytes.extend_from_slice(&[0x00, 0x03, 0xE8]);
        bytes.extend_from_slice(&[0x00, 0x00, 0xC8]);
        bytes.push(8);
        bytes.extend_from_slice(&[1, 0, 0, 0]);
        bytes.extend(std::iter::repeat(b'A').take(128));
        // fmt3 continuation (csid 4 -> 0xC4) with remaining 72 bytes.
        bytes.push(0xC4);
        bytes.extend(std::iter::repeat(b'B').take(72));
        // fmt1 (csid 4 -> 0x44), delta 40, length 4, type 8, payload "abcd".
        bytes.push(0x44);
        bytes.extend_from_slice(&[0x00, 0x00, 40]);
        bytes.extend_from_slice(&[0x00, 0x00, 0x04]);
        bytes.push(8);
        bytes.extend_from_slice(b"abcd");
        // Set Chunk Size control message (type 1) to 64, then fmt3 reuse header for a
        // 100-byte message on the same stream split into 64 + 36 bytes.
        // (After fmt1 message stream 4 holds type 8/length 4; fmt0 resets header.)
        bytes.push(0x04);
        bytes.extend_from_slice(&[0, 0, 0]);
        bytes.extend_from_slice(&[0, 0, 4]);
        bytes.push(1);
        bytes.extend_from_slice(&[1, 0, 0, 0]);
        bytes.extend_from_slice(&64u32.to_be_bytes());
        bytes.push(0x04);
        bytes.extend_from_slice(&[0, 0, 0]);
        bytes.extend_from_slice(&[0, 0, 100]);
        bytes.push(8);
        bytes.extend_from_slice(&[1, 0, 0, 0]);
        bytes.extend(std::iter::repeat(b'C').take(64));
        bytes.push(0xC4);
        bytes.extend(std::iter::repeat(b'D').take(36));

        let mut reader = RtmpChunkReader::new(std::io::Cursor::new(bytes));
        let m1 = reader.read_message().unwrap();
        assert_eq!(m1.timestamp, 1000);
        assert_eq!(m1.type_id, 8);
        assert_eq!(m1.stream_id, 1);
        assert_eq!(m1.payload.len(), 200);
        assert_eq!(&m1.payload[..128], &vec![b'A'; 128][..]);
        assert_eq!(&m1.payload[128..], &vec![b'B'; 72][..]);
        let m2 = reader.read_message().unwrap();
        assert_eq!(m2.timestamp, 1040);
        assert_eq!(m2.payload, b"abcd");
        let m3 = reader.read_message().unwrap();
        assert_eq!(m3.type_id, 1);
        assert_eq!(reader.chunk_size, 64);
        let m4 = reader.read_message().unwrap();
        assert_eq!(m4.payload.len(), 100);
        assert_eq!(m4.payload[..64], vec![b'C'; 64][..]);
        assert_eq!(m4.payload[64..], vec![b'D'; 36][..]);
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
