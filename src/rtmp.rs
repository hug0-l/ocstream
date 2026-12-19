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

/// AMF0 value per the Adobe AMF 0 specification (markers 0x00..0x0C subset used
/// by RTMP command/data messages).
#[derive(Debug, Clone, PartialEq)]
pub enum Amf0Value {
    Number(f64),
    Boolean(bool),
    String(String),
    Object(Vec<(String, Amf0Value)>),
    Null,
    Undefined,
    EcmaArray(Vec<(String, Amf0Value)>),
    StrictArray(Vec<Amf0Value>),
    Date(f64),
    LongString(String),
}

impl Amf0Value {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Amf0Value::String(s) | Amf0Value::LongString(s) => Some(s),
            _ => None,
        }
    }

    pub fn get(&self, key: &str) -> Option<&Amf0Value> {
        match self {
            Amf0Value::Object(v) | Amf0Value::EcmaArray(v) => v.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn encode(&self, out: &mut Vec<u8>) {
        match self {
            Amf0Value::Number(n) => {
                out.push(0x00);
                out.extend_from_slice(&n.to_be_bytes());
            }
            Amf0Value::Boolean(b) => {
                out.push(0x01);
                out.push(if *b { 1 } else { 0 });
            }
            Amf0Value::String(s) => {
                out.push(0x02);
                let bytes = s.as_bytes();
                let len = bytes.len().min(u16::MAX as usize);
                out.extend_from_slice(&(len as u16).to_be_bytes());
                out.extend_from_slice(&bytes[..len]);
            }
            Amf0Value::Object(entries) => {
                out.push(0x03);
                encode_amf0_entries(entries, out);
            }
            Amf0Value::Null => out.push(0x05),
            Amf0Value::Undefined => out.push(0x06),
            Amf0Value::EcmaArray(entries) => {
                out.push(0x08);
                out.extend_from_slice(&(entries.len() as u32).to_be_bytes());
                encode_amf0_entries(entries, out);
            }
            Amf0Value::StrictArray(items) => {
                out.push(0x0A);
                out.extend_from_slice(&(items.len() as u32).to_be_bytes());
                for item in items {
                    item.encode(out);
                }
            }
            Amf0Value::Date(ms) => {
                out.push(0x0B);
                out.extend_from_slice(&ms.to_be_bytes());
                out.extend_from_slice(&[0, 0]);
            }
            Amf0Value::LongString(s) => {
                out.push(0x0C);
                let bytes = s.as_bytes();
                out.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
                out.extend_from_slice(bytes);
            }
        }
    }
}

fn encode_amf0_entries(entries: &[(String, Amf0Value)], out: &mut Vec<u8>) {
    for (key, value) in entries {
        let bytes = key.as_bytes();
        let len = bytes.len().min(u16::MAX as usize);
        out.extend_from_slice(&(len as u16).to_be_bytes());
        out.extend_from_slice(&bytes[..len]);
        value.encode(out);
    }
    out.extend_from_slice(&[0x00, 0x00, 0x09]);
}

/// Decode one AMF0 value from `data` starting at `pos`; returns the value and
/// the new offset.
pub fn decode_amf0(data: &[u8], pos: usize) -> Result<(Amf0Value, usize), String> {
    let marker = *data.get(pos).ok_or("unexpected end of AMF0 data")?;
    let mut p = pos + 1;
    let read_u16 = |p: &mut usize| -> Result<usize, String> {
        let b = data.get(*p..*p + 2).ok_or("short AMF0 u16")?;
        *p += 2;
        Ok(u16::from_be_bytes([b[0], b[1]]) as usize)
    };
    let read_u32 = |p: &mut usize| -> Result<u32, String> {
        let b = data.get(*p..*p + 4).ok_or("short AMF0 u32")?;
        *p += 4;
        Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    };
    let read_string = |p: &mut usize| -> Result<String, String> {
        let len = read_u16(p)?;
        let b = data.get(*p..*p + len).ok_or("short AMF0 string")?;
        *p += len;
        Ok(String::from_utf8_lossy(b).into_owned())
    };
    match marker {
        0x00 => {
            let b = data.get(p..p + 8).ok_or("short AMF0 number")?;
            let n = f64::from_be_bytes(b.try_into().unwrap());
            Ok((Amf0Value::Number(n), p + 8))
        }
        0x01 => {
            let b = *data.get(p).ok_or("short AMF0 bool")?;
            Ok((Amf0Value::Boolean(b != 0), p + 1))
        }
        0x02 => {
            let s = read_string(&mut p)?;
            Ok((Amf0Value::String(s), p))
        }
        0x03 | 0x08 => {
            if marker == 0x08 {
                let _ = read_u32(&mut p)?;
            }
            let mut entries = Vec::new();
            loop {
                let key = read_string(&mut p)?;
                if key.is_empty() {
                    let end = *data.get(p).ok_or("missing AMF0 object end marker")?;
                    if end == 0x09 {
                        p += 1;
                        break;
                    }
                }
                let (v, np) = decode_amf0(data, p)?;
                p = np;
                entries.push((key, v));
            }
            if marker == 0x08 {
                Ok((Amf0Value::EcmaArray(entries), p))
            } else {
                Ok((Amf0Value::Object(entries), p))
            }
        }
        0x05 => Ok((Amf0Value::Null, p)),
        0x06 => Ok((Amf0Value::Undefined, p)),
        0x0A => {
            let count = read_u32(&mut p)? as usize;
            let mut items = Vec::with_capacity(count.min(1024));
            for _ in 0..count {
                let (v, np) = decode_amf0(data, p)?;
                p = np;
                items.push(v);
            }
            Ok((Amf0Value::StrictArray(items), p))
        }
        0x0B => {
            let b = data.get(p..p + 8).ok_or("short AMF0 date")?;
            let ms = f64::from_be_bytes(b.try_into().unwrap());
            Ok((Amf0Value::Date(ms), p + 10))
        }
        0x0C => {
            let len = read_u32(&mut p)? as usize;
            let b = data.get(p..p + len).ok_or("short AMF0 long string")?;
            Ok((Amf0Value::LongString(String::from_utf8_lossy(b).into_owned()), p + len))
        }
        other => Err(format!("unsupported AMF0 marker 0x{other:02x}")),
    }
}

/// RTMP command message body: AMF0 string name + AMF0 number transaction id +
/// remaining argument values in wire order.
#[derive(Debug, Clone, PartialEq)]
pub struct RtmpCommand {
    pub name: String,
    pub transaction_id: f64,
    pub arguments: Vec<Amf0Value>,
}

impl RtmpCommand {
    pub fn parse(payload: &[u8]) -> Result<Self, String> {
        let (name_val, p1) = decode_amf0(payload, 0)?;
        let name = name_val.as_str().ok_or("command name is not a string")?.to_string();
        let (tx_val, mut p) = decode_amf0(payload, p1)?;
        let transaction_id = match tx_val {
            Amf0Value::Number(n) => n,
            _ => return Err("command transaction id is not a number".into()),
        };
        let mut arguments = Vec::new();
        while p < payload.len() {
            let (v, np) = decode_amf0(payload, p)?;
            p = np;
            arguments.push(v);
        }
        Ok(Self { name, transaction_id, arguments })
    }

    pub fn to_body(&self) -> Vec<u8> {
        let mut out = Vec::new();
        Amf0Value::String(self.name.clone()).encode(&mut out);
        Amf0Value::Number(self.transaction_id).encode(&mut out);
        for arg in &self.arguments {
            arg.encode(&mut out);
        }
        out
    }
}

/// Write one RTMP message as chunk stream 3 (`fmt0`, plus `fmt3` continuation
/// chunks when larger than `chunk_size`).
pub fn write_chunk_message<W: Write>(w: &mut W, chunk_size: usize, msg: &RtmpMessage) -> io::Result<()> {
    let chunk_size = chunk_size.max(1);
    let csid = 3u8;
    let len = msg.payload.len() as u32;
    // fmt0 basic + message header.
    let mut head = Vec::with_capacity(12);
    head.push(csid); // fmt=0, csid=3
    let ts = if msg.timestamp >= 0xFF_FFFF { 0xFF_FFFF } else { msg.timestamp };
    head.extend_from_slice(&[(ts >> 16) as u8, (ts >> 8) as u8, ts as u8]);
    head.extend_from_slice(&[(len >> 16) as u8, (len >> 8) as u8, len as u8]);
    head.push(msg.type_id);
    head.extend_from_slice(&(msg.stream_id & 0x7FFF_FFFF).to_le_bytes());
    if msg.timestamp >= 0xFF_FFFF {
        head.extend_from_slice(&msg.timestamp.to_be_bytes());
    }
    let first = msg.payload.len().min(chunk_size);
    w.write_all(&head)?;
    w.write_all(&msg.payload[..first])?;
    let mut offset = first;
    while offset < msg.payload.len() {
        // fmt3 continuation, csid 3.
        w.write_all(&[0xC0 | csid])?;
        if msg.timestamp >= 0xFF_FFFF {
            w.write_all(&msg.timestamp.to_be_bytes())?;
        }
        let end = (offset + chunk_size).min(msg.payload.len());
        w.write_all(&msg.payload[offset..end])?;
        offset = end;
    }
    w.flush()
}

/// Minimal RTMP publish-control handler: processes AMF0 command messages and
/// returns the response messages (`connect` → `_result` success, `createStream`
/// → `_result` stream id 1, `publish` → `onStatus` Publish.Start).
pub fn handle_control_message(msg: &RtmpMessage, chunk_size: usize) -> Vec<RtmpMessage> {
    if msg.type_id != 20 {
        return Vec::new();
    }
    let Ok(cmd) = RtmpCommand::parse(&msg.payload) else {
        return Vec::new();
    };
    let mut replies = Vec::new();
    let mut reply = |command: RtmpCommand| {
        let mut out = Vec::new();
        let _ = write_chunk_message(&mut out, chunk_size, &RtmpMessage {
            timestamp: 0,
            type_id: 20,
            stream_id: 0,
            payload: command.to_body(),
        });
        replies.push(RtmpMessage { timestamp: 0, type_id: 20, stream_id: 0, payload: command.to_body() });
    };
    match cmd.name.as_str() {
        "connect" => {
            reply(RtmpCommand {
                name: "_result".into(),
                transaction_id: cmd.transaction_id,
                arguments: vec![
                    Amf0Value::Object(vec![
                        ("fmsVer".into(), Amf0Value::String("FMS/3,0,1,123".into())),
                        ("capabilities".into(), Amf0Value::Number(31.0)),
                    ]),
                    Amf0Value::Object(vec![
                        ("level".into(), Amf0Value::String("status".into())),
                        ("code".into(), Amf0Value::String("NetConnection.Connect.Success".into())),
                        ("description".into(), Amf0Value::String("Connection succeeded.".into())),
                    ]),
                ],
            });
        }
        "createStream" => {
            reply(RtmpCommand {
                name: "_result".into(),
                transaction_id: cmd.transaction_id,
                arguments: vec![Amf0Value::Null, Amf0Value::Number(1.0)],
            });
        }
        "publish" | "publishStream" => {
            reply(RtmpCommand {
                name: "onStatus".into(),
                transaction_id: 0.0,
                arguments: vec![
                    Amf0Value::Null,
                    Amf0Value::Object(vec![
                        ("level".into(), Amf0Value::String("status".into())),
                        ("code".into(), Amf0Value::String("NetStream.Publish.Start".into())),
                        ("description".into(), Amf0Value::String("Start publishing".into())),
                    ]),
                ],
            });
        }
        _ => {}
    }
    replies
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
    fn amf0_roundtrip_and_rtmp_publish_control_flow() {
        let mut buf = Vec::new();
        let obj = Amf0Value::Object(vec![
            ("app".into(), Amf0Value::String("live".into())),
            ("fpad".into(), Amf0Value::Boolean(false)),
            ("capabilities".into(), Amf0Value::Number(239.0)),
            ("nested".into(), Amf0Value::Object(vec![("x".into(), Amf0Value::Null)])),
        ]);
        obj.encode(&mut buf);
        let (decoded, next) = decode_amf0(&buf, 0).unwrap();
        assert_eq!(next, buf.len());
        assert_eq!(decoded, obj);
        assert_eq!(decoded.get("app").and_then(|v| v.as_str()), Some("live"));
        assert_eq!(decoded.get("capabilities"), Some(&Amf0Value::Number(239.0)));
        for value in [
            Amf0Value::EcmaArray(vec![("k".into(), Amf0Value::Number(1.5))]),
            Amf0Value::StrictArray(vec![Amf0Value::Boolean(true), Amf0Value::Undefined]),
            Amf0Value::Date(1_700_000_000_000.0),
            Amf0Value::LongString("long".into()),
        ] {
            let mut b = Vec::new();
            value.encode(&mut b);
            let (d, n) = decode_amf0(&b, 0).unwrap();
            assert_eq!(n, b.len());
            match (&value, &d) {
                (Amf0Value::Date(a), Amf0Value::Date(b)) => assert_eq!(a, b),
                _ => assert_eq!(value, d),
            }
        }
        assert!(decode_amf0(&[0x04], 0).is_err());

        let mk = |cmd: RtmpCommand| RtmpMessage { timestamp: 0, type_id: 20, stream_id: 0, payload: cmd.to_body() };
        let replies = handle_control_message(&mk(RtmpCommand {
            name: "connect".into(), transaction_id: 1.0,
            arguments: vec![obj],
        }), 128);
        assert_eq!(replies.len(), 1);
        let connect_res = RtmpCommand::parse(&replies[0].payload).unwrap();
        assert_eq!(connect_res.name, "_result");
        assert_eq!(connect_res.transaction_id, 1.0);
        assert_eq!(connect_res.arguments[1].get("code").and_then(|v| v.as_str()), Some("NetConnection.Connect.Success"));

        let replies = handle_control_message(&mk(RtmpCommand {
            name: "createStream".into(), transaction_id: 2.0, arguments: vec![Amf0Value::Null],
        }), 128);
        let cs = RtmpCommand::parse(&replies[0].payload).unwrap();
        assert_eq!(cs.arguments[1], Amf0Value::Number(1.0));

        let replies = handle_control_message(&mk(RtmpCommand {
            name: "publish".into(), transaction_id: 3.0,
            arguments: vec![Amf0Value::Null, Amf0Value::String("streamkey".into()), Amf0Value::String("live".into())],
        }), 128);
        let pubres = RtmpCommand::parse(&replies[0].payload).unwrap();
        assert_eq!(pubres.name, "onStatus");
        assert_eq!(pubres.arguments[1].get("code").and_then(|v| v.as_str()), Some("NetStream.Publish.Start"));
        // Non-command messages are ignored.
        assert!(handle_control_message(&RtmpMessage { timestamp: 0, type_id: 8, stream_id: 1, payload: vec![1, 2] }, 128).is_empty());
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
