//! Bounded outbound live publisher: long-running ffmpeg children that push an
//! H.264/AAC program to a remote or local destination protocol.
//!
//! Supported protocols (all built as explicit `argv` vectors — no shell is
//! ever invoked, so target URLs and source paths are never interpolated):
//!
//! | Protocol | Target scheme | Muxer | Notes |
//! |----------|---------------|-------|-------|
//! | `rtmp` | `rtmp://host[:port]/app/stream` | `flv` | H.264 video + AAC audio |
//! | `rtmps` | `rtmps://host[:port]/app/stream` | `flv` | TLS RTMP (`rtmps` protocol); server certificate verification depends on the ffmpeg build |
//! | `srt` | `srt://host:port[?options]` | `mpegts` | libsrt (publish/caller mode by default) |
//! | `rist` | `rist://host:port[?options]` | `mpegts` | librist |
//! | `mpegts` | `tcp://` or `udp://host:port` | `mpegts` | raw MPEG-TS over TCP or UDP |
//! | `udp` | `udp://host:port` | `mpegts` | MPEG-TS over UDP |
//! | `rtp` | `rtp://host:port` | `rtp_mpegts` | MPEG-TS over RTP |
//! | `tcp` | `tcp://host:port` | `mpegts` | MPEG-TS over TCP |
//!
//! Jobs are bounded: at most `OCSTREAM_LIVE_PUBLISH_MAX_JOBS` (default 4,
//! clamp 1..=32) may run concurrently, history is capped at
//! `OCSTREAM_LIVE_PUBLISH_MAX_HISTORY` (default 64), each job has a hard
//! timeout (default 3600 s, 1..=86400 s) enforced by a watchdog that kills and
//! reaps the child, stderr is captured into a bounded tail buffer, encoder
//! choice and capacity permits follow [`crate::hwaccel`], and `stop` (graceful
//! `q` via stdin, then kill), `cancel` (immediate kill) and dropping the last
//! publisher handle all terminate children.

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{json, Map, Value};

use crate::hwaccel::{self, EncodeOptions, JobPermit};

/// Supported outbound protocol names (for API documentation / descriptors).
pub const PROTOCOLS: [&str; 8] = ["rtmp", "rtmps", "srt", "rist", "mpegts", "udp", "rtp", "tcp"];
/// Environment override for the concurrent running-job bound.
pub const MAX_JOBS_ENV: &str = "OCSTREAM_LIVE_PUBLISH_MAX_JOBS";
/// Environment override for the retained job history bound.
pub const MAX_HISTORY_ENV: &str = "OCSTREAM_LIVE_PUBLISH_MAX_HISTORY";
/// Environment override for the ffmpeg executable path.
pub const FFMPEG_ENV: &str = "FFMPEG_BIN";
/// Default concurrent running publish jobs.
pub const DEFAULT_MAX_RUNNING_JOBS: usize = 4;
/// Default retained job records (running + finished).
pub const DEFAULT_MAX_HISTORY: usize = 64;
/// Default per-job timeout in seconds.
pub const DEFAULT_TIMEOUT_SECS: u64 = 3600;
pub const MIN_TIMEOUT_SECS: u64 = 1;
pub const MAX_TIMEOUT_SECS: u64 = 86_400;
/// Maximum stderr tail retained per job.
pub const MAX_STDERR_BYTES: usize = 8 * 1024;
/// Target keys recognised in package/variant config as a publish destination.
pub const TARGET_KEYS: [&str; 4] = ["target", "publish_url", "destination_url", "rtmp_url"];

/// Terminal live publish lifecycle transitions delivered to the optional
/// publisher event sink (wired to outbound webhooks by the HTTP layer).
/// `started` is emitted by the HTTP route when a job is accepted; the
/// publisher emits the terminal transitions from its watchdog/refresh/stop/
/// cancel paths.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PublishEvent {
    Completed,
    Failed,
    Stopped,
}

impl PublishEvent {
    pub fn as_str(&self) -> &'static str {
        match self {
            PublishEvent::Completed => "live.publish.completed",
            PublishEvent::Failed => "live.publish.failed",
            PublishEvent::Stopped => "live.publish.stopped",
        }
    }
}

/// Callback invoked with the terminal event and the job snapshot JSON.
/// It is called while the publisher table lock is held and must not block or
/// call back into [`LivePublisher`]; the webhook sink only enqueues in memory.
pub type PublishEventSink = Arc<dyn Fn(PublishEvent, Value) + Send + Sync>;

fn emit_publish_events(sink: &Option<PublishEventSink>, events: Vec<(PublishEvent, Value)>) {
    if let Some(sink) = sink {
        for (event, snapshot) in events {
            sink(event, snapshot);
        }
    }
}

fn ffmpeg_bin() -> String {
    std::env::var(FFMPEG_ENV)
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "ffmpeg".to_string())
}

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

fn max_running_jobs() -> usize {
    std::env::var(MAX_JOBS_ENV)
        .ok()
        .and_then(|value| value.trim().parse::<usize>().ok())
        .filter(|value| (1..=32).contains(value))
        .unwrap_or(DEFAULT_MAX_RUNNING_JOBS)
}

fn max_history_jobs() -> usize {
    std::env::var(MAX_HISTORY_ENV)
        .ok()
        .and_then(|value| value.trim().parse::<usize>().ok())
        .filter(|value| (1..=512).contains(value))
        .unwrap_or(DEFAULT_MAX_HISTORY)
}

/// First non-empty publish destination among `configs` (`target`,
/// `publish_url`, `destination_url`, `rtmp_url`). Used by package
/// materialization to refuse producing a fake media file when a destination is
/// configured.
pub fn configured_target<'a>(configs: &[&'a Value]) -> Option<&'a str> {
    for config in configs {
        for key in TARGET_KEYS {
            if let Some(Value::String(text)) = config.get(key) {
                let trimmed = text.trim();
                if !trimmed.is_empty() {
                    return Some(trimmed);
                }
            }
        }
    }
    None
}

/// Outbound publish protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PublishProtocol {
    Rtmp,
    Rtmps,
    Srt,
    Rist,
    Mpegts,
    Udp,
    Rtp,
    Tcp,
}

impl PublishProtocol {
    pub fn as_str(&self) -> &'static str {
        match self {
            PublishProtocol::Rtmp => "rtmp",
            PublishProtocol::Rtmps => "rtmps",
            PublishProtocol::Srt => "srt",
            PublishProtocol::Rist => "rist",
            PublishProtocol::Mpegts => "mpegts",
            PublishProtocol::Udp => "udp",
            PublishProtocol::Rtp => "rtp",
            PublishProtocol::Tcp => "tcp",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "rtmp" => Some(PublishProtocol::Rtmp),
            "rtmps" => Some(PublishProtocol::Rtmps),
            "srt" => Some(PublishProtocol::Srt),
            "rist" => Some(PublishProtocol::Rist),
            "mpegts" => Some(PublishProtocol::Mpegts),
            "udp" => Some(PublishProtocol::Udp),
            "rtp" => Some(PublishProtocol::Rtp),
            "tcp" => Some(PublishProtocol::Tcp),
            _ => None,
        }
    }

    /// Infer a protocol from a target URL scheme (returns `None` for unknown
    /// schemes or for the transport-agnostic `mpegts` protocol, which must be
    /// requested explicitly).
    pub fn infer_from_scheme(scheme: &str) -> Option<Self> {
        match scheme {
            "rtmp" => Some(PublishProtocol::Rtmp),
            "rtmps" => Some(PublishProtocol::Rtmps),
            "srt" => Some(PublishProtocol::Srt),
            "rist" => Some(PublishProtocol::Rist),
            "udp" => Some(PublishProtocol::Udp),
            "rtp" => Some(PublishProtocol::Rtp),
            "tcp" => Some(PublishProtocol::Tcp),
            _ => None,
        }
    }

    /// Output muxer passed to ffmpeg.
    pub fn muxer(&self) -> &'static str {
        match self {
            PublishProtocol::Rtmp | PublishProtocol::Rtmps => "flv",
            PublishProtocol::Rtp => "rtp_mpegts",
            _ => "mpegts",
        }
    }

    /// Allowed URL schemes for this protocol's target.
    fn allowed_schemes(&self) -> &'static [&'static str] {
        match self {
            PublishProtocol::Rtmp => &["rtmp"],
            PublishProtocol::Rtmps => &["rtmps"],
            PublishProtocol::Srt => &["srt"],
            PublishProtocol::Rist => &["rist"],
            PublishProtocol::Udp => &["udp"],
            PublishProtocol::Rtp => &["rtp"],
            PublishProtocol::Tcp => &["tcp"],
            PublishProtocol::Mpegts => &["tcp", "udp"],
        }
    }

    fn requires_explicit_port(&self) -> bool {
        !matches!(self, PublishProtocol::Rtmp | PublishProtocol::Rtmps)
    }
}

impl std::fmt::Display for PublishProtocol {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Input description for a publish job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PublishInput {
    /// Local file; looped indefinitely when `loop_file` is true.
    File(String),
    /// Synthetic lavfi graph (`lavfi:<graph>`).
    Lavfi(String),
    /// Live/network input URL.
    Url(String),
}

impl PublishInput {
    pub fn describe(&self) -> &str {
        match self {
            PublishInput::File(path) => path,
            PublishInput::Lavfi(graph) => graph,
            PublishInput::Url(url) => url,
        }
    }
}

/// Validated publish request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublishRequest {
    pub protocol: PublishProtocol,
    pub target: String,
    pub input: PublishInput,
    pub loop_file: bool,
    pub timeout_secs: u64,
    pub video_bitrate: String,
    pub audio_bitrate: String,
    pub keyframe_secs: u32,
    pub encode: EncodeOptions,
    pub package_id: Option<u32>,
    pub name: Option<String>,
    /// Optional PEM CA bundle passed to ffmpeg as `-ca_file` for `rtmps`
    /// targets (added on top of the ffmpeg TLS stack's default trust).
    pub tls_ca_file: Option<String>,
}

fn validate_no_control_whitespace(value: &str, field: &str) -> Result<(), String> {
    if value.chars().any(|ch| ch.is_control() || ch.is_whitespace()) {
        return Err(format!(
            "{field} must not contain whitespace or control characters"
        ));
    }
    Ok(())
}

fn validate_target_url(target: &str, protocol: PublishProtocol) -> Result<(), String> {
    if target.is_empty() || target.len() > 2048 {
        return Err("target must be a URL of 1..=2048 characters".into());
    }
    if !target.is_ascii() {
        return Err("target must contain printable ASCII URL characters only".into());
    }
    validate_no_control_whitespace(target, "target")?;
    let (scheme, rest) = target
        .split_once("://")
        .ok_or_else(|| format!("target must start with one of: {}", protocol.allowed_schemes().iter().map(|s| format!("{s}://")).collect::<Vec<_>>().join(", ")))?;
    if !protocol.allowed_schemes().contains(&scheme) {
        return Err(format!(
            "protocol '{}' requires a target starting with {}",
            protocol,
            protocol
                .allowed_schemes()
                .iter()
                .map(|s| format!("{s}://"))
                .collect::<Vec<_>>()
                .join(" or ")
        ));
    }
    if rest.is_empty() {
        return Err("target must include a host".into());
    }
    let authority_end = rest.find(['/', '?']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    let tail = &rest[authority_end..];
    if authority.is_empty() || authority.starts_with(':') {
        return Err("target must include a host".into());
    }
    if authority.contains('@') {
        return Err("credentials/userinfo in target URLs are not supported".into());
    }
    let (host, port_text) = if authority.starts_with('[') {
        let close = authority
            .find(']')
            .ok_or_else(|| "target has an invalid IPv6 authority".to_string())?;
        let after = &authority[close + 1..];
        if after.is_empty() {
            (&authority[1..close], None)
        } else if let Some(port) = after.strip_prefix(':') {
            (&authority[1..close], Some(port))
        } else {
            return Err("target has an invalid IPv6 authority".into());
        }
    } else if let Some((host, port)) = authority.rsplit_once(':') {
        (host, Some(port))
    } else {
        (authority, None)
    };
    if host.is_empty() {
        return Err("target must include a host".into());
    }
    if let Some(port_text) = port_text {
        if port_text.is_empty() || !port_text.chars().all(|ch| ch.is_ascii_digit()) {
            return Err("target port must be an integer in 1..=65535".into());
        }
        let port: u32 = port_text
            .parse()
            .map_err(|_| "target port must be an integer in 1..=65535".to_string())?;
        if !(1..=65_535).contains(&port) {
            return Err("target port must be an integer in 1..=65535".into());
        }
    } else if protocol.requires_explicit_port() {
        return Err(format!(
            "protocol '{protocol}' requires an explicit host:port in the target URL"
        ));
    }
    if matches!(protocol, PublishProtocol::Rtmp | PublishProtocol::Rtmps) {
        let path = tail.split('?').next().unwrap_or("");
        let segments = path
            .trim_matches('/')
            .split('/')
            .filter(|segment| !segment.is_empty())
            .count();
        if !path.starts_with('/') || segments < 2 {
            return Err(format!(
                "protocol '{protocol}' target must include an application/stream path (for example {scheme}://host/app/stream)"
            ));
        }
    }
    Ok(())
}

fn validate_bitrate(raw: &str, field: &str) -> Result<String, String> {
    let text = raw.trim();
    if text.is_empty() || text.len() > 16 {
        return Err(format!("{field} must be a bitrate such as 2500k or 2M"));
    }
    if text.chars().any(|ch| ch.is_control() || ch.is_whitespace()) {
        return Err(format!("{field} must not contain whitespace or control characters"));
    }
    let lower = text.to_ascii_lowercase();
    let (digits, suffix) = if let Some(rest) = lower.strip_suffix('k') {
        (rest, Some('k'))
    } else if let Some(rest) = lower.strip_suffix('m') {
        (rest, Some('m'))
    } else {
        (lower.as_str(), None)
    };
    if digits.is_empty() || !digits.chars().all(|ch| ch.is_ascii_digit()) {
        return Err(format!("{field} must be digits with an optional k or M suffix"));
    }
    let amount: u64 = digits
        .parse()
        .map_err(|_| format!("{field} must be a positive bitrate"))?;
    if amount == 0 || amount > 1_000_000 {
        return Err(format!("{field} must be a positive bitrate within range"));
    }
    let normalized = match suffix {
        Some('m') => format!("{amount}M"),
        Some('k') => format!("{amount}k"),
        _ => format!("{amount}k"),
    };
    Ok(normalized)
}

fn parse_optional_string(obj: &Map<String, Value>, key: &str) -> Result<Option<String>, String> {
    match obj.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.trim().to_string())),
        Some(_) => Err(format!("field '{key}' must be a string")),
    }
}

impl PublishRequest {
    /// Parse and validate a JSON request object.
    pub fn from_json(value: &Value) -> Result<Self, String> {
        let obj = value
            .as_object()
            .ok_or_else(|| "request body must be a JSON object".to_string())?;
        let target = match obj.get("target") {
            Some(Value::String(text)) if !text.trim().is_empty() => text.trim().to_string(),
            Some(Value::String(_)) | None => return Err("field 'target' is required".into()),
            Some(_) => return Err("field 'target' must be a string".into()),
        };
        let protocol = match obj.get("protocol") {
            None | Some(Value::Null) => {
                let scheme = target
                    .split_once("://")
                    .map(|(scheme, _)| scheme)
                    .ok_or_else(|| "field 'protocol' is required when target has no URL scheme".to_string())?;
                PublishProtocol::infer_from_scheme(scheme).ok_or_else(|| {
                    format!(
                        "cannot infer protocol from target scheme '{scheme}://'; set protocol to one of: {}",
                        PROTOCOLS.join(", ")
                    )
                })?
            }
            Some(Value::String(text)) => PublishProtocol::parse(text).ok_or_else(|| {
                format!(
                    "field 'protocol' must be one of: {}",
                    PROTOCOLS.join(", ")
                )
            })?,
            Some(_) => return Err("field 'protocol' must be a string".into()),
        };
        validate_target_url(&target, protocol)?;

        let source_file = parse_optional_string(obj, "source_file")?.filter(|text| !text.is_empty());
        let source_url = parse_optional_string(obj, "source_url")?.filter(|text| !text.is_empty());
        let input = match (source_file, source_url) {
            (Some(_), Some(_)) => {
                return Err("provide exactly one of 'source_file' or 'source_url', not both".into())
            }
            (None, None) => {
                return Err("one of 'source_file' or 'source_url' is required".into())
            }
            (Some(path_text), None) => {
                validate_no_control_whitespace(&path_text, "source_file")?;
                if !Path::new(&path_text).is_file() {
                    return Err(format!(
                        "source_file '{path_text}' does not exist or is not a regular file"
                    ));
                }
                PublishInput::File(path_text)
            }
            (None, Some(url_text)) => {
                validate_no_control_whitespace(&url_text, "source_url")?;
                if url_text.len() > 2048 {
                    return Err("source_url must be at most 2048 characters".into());
                }
                if let Some(graph) = url_text.strip_prefix("lavfi:") {
                    if graph.trim().is_empty() {
                        return Err("source_url lavfi: requires a filtergraph".into());
                    }
                    PublishInput::Lavfi(graph.to_string())
                } else if Path::new(&url_text).is_file() {
                    PublishInput::File(url_text)
                } else if let Some((scheme, rest)) = url_text.split_once("://") {
                    if rest.is_empty()
                        || !matches!(
                            scheme,
                            "http" | "https" | "rtmp" | "rtmps" | "srt" | "rist" | "udp" | "rtp" | "tcp"
                        )
                    {
                        return Err(
                            "source_url must be an http(s)/rtmp(s)/srt/rist/udp/rtp/tcp URL, a lavfi:<graph> source, or an existing file"
                                .into(),
                        );
                    }
                    PublishInput::Url(url_text)
                } else {
                    return Err(
                        "source_url must be an http(s)/rtmp(s)/srt/rist/udp/rtp/tcp URL, a lavfi:<graph> source, or an existing file"
                            .into(),
                    );
                }
            }
        };

        let loop_file = match obj.get("loop") {
            None | Some(Value::Null) => false,
            Some(Value::Bool(flag)) => *flag,
            Some(_) => return Err("field 'loop' must be a boolean".into()),
        };
        let timeout_secs = match obj.get("timeout_secs") {
            None | Some(Value::Null) => DEFAULT_TIMEOUT_SECS,
            Some(raw) => raw
                .as_u64()
                .filter(|value| (MIN_TIMEOUT_SECS..=MAX_TIMEOUT_SECS).contains(value))
                .ok_or_else(|| {
                    format!(
                        "field 'timeout_secs' must be an integer in {MIN_TIMEOUT_SECS}..={MAX_TIMEOUT_SECS}"
                    )
                })?,
        };
        let video_bitrate = match obj.get("video_bitrate") {
            None | Some(Value::Null) => match obj.get("video_bitrate_kbps") {
                None | Some(Value::Null) => "2500k".to_string(),
                Some(raw) => {
                    let kbps = raw
                        .as_u64()
                        .filter(|value| (32..=200_000).contains(value))
                        .ok_or_else(|| "field 'video_bitrate_kbps' must be an integer in 32..=200000".to_string())?;
                    format!("{kbps}k")
                }
            },
            Some(Value::String(text)) => validate_bitrate(text, "video_bitrate")?,
            Some(_) => return Err("field 'video_bitrate' must be a string such as \"2500k\"".into()),
        };
        let audio_bitrate = match obj.get("audio_bitrate") {
            None | Some(Value::Null) => "128k".to_string(),
            Some(Value::String(text)) => validate_bitrate(text, "audio_bitrate")?,
            Some(_) => return Err("field 'audio_bitrate' must be a string such as \"128k\"".into()),
        };
        let keyframe_secs = match obj.get("keyframe_secs") {
            None | Some(Value::Null) => 2u32,
            Some(raw) => raw
                .as_u64()
                .filter(|value| (1..=60).contains(value))
                .map(|value| value as u32)
                .ok_or_else(|| "field 'keyframe_secs' must be an integer in 1..=60".to_string())?,
        };

        // Encode options: nested `encode` object with optional top-level
        // convenience overrides (codec, prefer, encoder, device, force_gpu,
        // threads, filter_threads, low_priority).
        let mut encode_map = Map::new();
        if let Some(value) = obj.get("encode") {
            if !value.is_null() {
                let nested = value
                    .as_object()
                    .ok_or_else(|| "field 'encode' must be a JSON object".to_string())?;
                for (key, val) in nested {
                    encode_map.insert(key.clone(), val.clone());
                }
            }
        }
        for key in [
            "codec",
            "prefer",
            "encoder",
            "device",
            "force_gpu",
            "threads",
            "filter_threads",
            "low_priority",
        ] {
            if let Some(value) = obj.get(key) {
                encode_map.insert(key.to_string(), value.clone());
            }
        }
        let mut encode = EncodeOptions::from_json(&encode_map)?;
        if encode.codec.is_none() && encode.encoder.is_none() {
            encode.codec = Some("h264".into());
        }
        let codec = hwaccel::requested_codec(&encode).unwrap_or_else(|| "h264".into());
        if codec != "h264" && matches!(protocol, PublishProtocol::Rtmp | PublishProtocol::Rtmps) {
            return Err(format!(
                "protocol '{protocol}' publishes H.264 video only (codec 'h264'); got codec '{codec}'"
            ));
        }

        let package_id = match obj.get("package_id") {
            None | Some(Value::Null) => None,
            Some(raw) => Some(
                raw.as_u64()
                    .and_then(|value| u32::try_from(value).ok())
                    .filter(|value| *value > 0)
                    .ok_or_else(|| "field 'package_id' must be a positive integer".to_string())?,
            ),
        };
        let name = match obj.get("name") {
            None | Some(Value::Null) => None,
            Some(Value::String(text)) => {
                let trimmed = text.trim();
                if trimmed.is_empty() {
                    None
                } else if trimmed.chars().count() > 120 {
                    return Err("field 'name' must be at most 120 characters".into());
                } else {
                    Some(trimmed.to_string())
                }
            }
            Some(_) => return Err("field 'name' must be a string".into()),
        };
        let tls_ca_file = match obj.get("tls_ca_file") {
            None | Some(Value::Null) => None,
            Some(Value::String(text)) => {
                let trimmed = text.trim().to_string();
                if trimmed.is_empty() {
                    None
                } else {
                    if protocol != PublishProtocol::Rtmps {
                        return Err(
                            "field 'tls_ca_file' is only supported for protocol 'rtmps'".into()
                        );
                    }
                    validate_no_control_whitespace(&trimmed, "tls_ca_file")?;
                    if trimmed.len() > 1024 {
                        return Err("tls_ca_file must be at most 1024 characters".into());
                    }
                    if !Path::new(&trimmed).is_file() {
                        return Err(format!(
                            "tls_ca_file '{trimmed}' does not exist or is not a regular file"
                        ));
                    }
                    Some(trimmed)
                }
            }
            Some(_) => return Err("field 'tls_ca_file' must be a string".into()),
        };

        Ok(Self {
            protocol,
            target,
            input,
            loop_file,
            timeout_secs,
            video_bitrate,
            audio_bitrate,
            keyframe_secs,
            encode,
            package_id,
            name,
            tls_ca_file,
        })
    }

    /// ffmpeg output/input argument vector (without argv[0]). `encoder` and
    /// `hardware` come from [`hwaccel::resolve_encoder`]; `encode` supplies
    /// threads/filter caps/device selection/low priority is applied at spawn.
    pub fn build_args(&self, encoder: &str, hardware: bool) -> Result<Vec<String>, String> {
        let opts = &self.encode;
        let mut args: Vec<String> = vec![
            "-hide_banner".into(),
            "-loglevel".into(),
            "error".into(),
            "-y".into(),
        ];
        args.extend(opts.global_args());
        args.push("-re".into());
        match &self.input {
            PublishInput::File(path) => {
                if self.loop_file {
                    args.push("-stream_loop".into());
                    args.push("-1".into());
                }
                args.push("-i".into());
                args.push(path.clone());
            }
            PublishInput::Lavfi(graph) => {
                args.push("-f".into());
                args.push("lavfi".into());
                args.push("-i".into());
                args.push(graph.clone());
            }
            PublishInput::Url(url) => {
                args.push("-i".into());
                args.push(url.clone());
            }
        }
        args.push("-threads".into());
        args.push(opts.threads.max(1).to_string());
        args.push("-c:v".into());
        args.push(encoder.to_string());
        if let Ok(extra) = opts.encoder_args(encoder) {
            args.extend(extra);
        }
        if !hardware && (encoder == "libx264" || encoder == "libx265") {
            args.extend([
                "-preset".into(),
                "ultrafast".into(),
                "-pix_fmt".into(),
                "yuv420p".into(),
            ]);
            if encoder == "libx264" {
                args.extend(["-tune".into(), "zerolatency".into()]);
            }
        }
        let gop = self
            .keyframe_secs
            .max(1)
            .saturating_mul(25)
            .to_string();
        args.extend(["-g".into(), gop.clone(), "-keyint_min".into(), gop]);
        if !hardware {
            args.extend(["-sc_threshold".into(), "0".into()]);
        }
        args.extend([
            "-b:v".into(),
            self.video_bitrate.clone(),
            "-maxrate".into(),
            self.video_bitrate.clone(),
            "-bufsize".into(),
            self.video_bitrate.clone(),
            "-c:a".into(),
            "aac".into(),
            "-b:a".into(),
            self.audio_bitrate.clone(),
            "-ar".into(),
            "44100".into(),
            "-f".into(),
            self.protocol.muxer().into(),
        ]);
        if let Some(ca_file) = &self.tls_ca_file {
            // Output option consumed by ffmpeg's rtmps/tls protocol stack.
            args.push("-ca_file".into());
            args.push(ca_file.clone());
        }
        args.push(self.target.clone());
        Ok(args)
    }
}

/// Lifecycle state of a publish job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobStatus {
    Running,
    Exited,
    Failed,
    Stopped,
    Cancelled,
    TimedOut,
}

impl JobStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            JobStatus::Running => "running",
            JobStatus::Exited => "exited",
            JobStatus::Failed => "failed",
            JobStatus::Stopped => "stopped",
            JobStatus::Cancelled => "cancelled",
            JobStatus::TimedOut => "timed_out",
        }
    }
}

/// Errors returned by the live publisher API.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LivePublishError {
    Validation(String),
    Capacity(String),
    Spawn(String),
    NotFound(u32),
}

impl std::fmt::Display for LivePublishError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LivePublishError::Validation(message) => f.write_str(message),
            LivePublishError::Capacity(message) => f.write_str(message),
            LivePublishError::Spawn(message) => f.write_str(message),
            LivePublishError::NotFound(id) => write!(f, "publish job {id} not found"),
        }
    }
}

impl std::error::Error for LivePublishError {}

#[derive(Debug, Default)]
struct StderrTail {
    bytes: VecDeque<u8>,
    total_bytes: u64,
    truncated: bool,
}

impl StderrTail {
    fn push(&mut self, chunk: &[u8]) {
        self.total_bytes = self.total_bytes.saturating_add(chunk.len() as u64);
        for &byte in chunk {
            self.bytes.push_back(byte);
        }
        while self.bytes.len() > MAX_STDERR_BYTES {
            self.bytes.pop_front();
            self.truncated = true;
        }
    }

    fn text(&self) -> String {
        let bytes: Vec<u8> = self.bytes.iter().copied().collect();
        String::from_utf8_lossy(&bytes).trim().to_string()
    }
}

struct Job {
    id: u32,
    name: Option<String>,
    package_id: Option<u32>,
    protocol: PublishProtocol,
    target: String,
    input: String,
    args: Vec<String>,
    pid: u32,
    started_ms: u64,
    started: Instant,
    timeout_secs: u64,
    encoder: String,
    hardware: bool,
    vendor: String,
    status: JobStatus,
    exit_code: Option<i32>,
    finished_ms: Option<u64>,
    stderr: Arc<Mutex<StderrTail>>,
    child: Option<Child>,
    permit: Option<JobPermit>,
}

impl Job {
    /// Poll the child if still running, updating status on natural exit or
    /// timeout. Also reaps a timed-out child. Returns the terminal lifecycle
    /// event with a job snapshot exactly once, when the job leaves `Running`.
    fn refresh(&mut self) -> Option<(PublishEvent, Value)> {
        if self.status != JobStatus::Running {
            return None;
        }
        let wait_result = self.child.as_mut().map(|child| child.try_wait());
        match wait_result {
            Some(Ok(Some(exit))) => {
                self.exit_code = exit.code();
                self.status = if exit.success() {
                    JobStatus::Exited
                } else {
                    JobStatus::Failed
                };
                self.finished_ms = Some(now_epoch_ms());
                self.child = None;
                self.permit = None;
                let event = if self.status == JobStatus::Exited {
                    PublishEvent::Completed
                } else {
                    PublishEvent::Failed
                };
                return Some((event, self.to_json()));
            }
            Some(Ok(None)) | None => {}
            Some(Err(err)) => {
                self.status = JobStatus::Failed;
                self.finished_ms = Some(now_epoch_ms());
                if let Ok(mut tail) = self.stderr.lock() {
                    tail.push(format!("try_wait failed: {err}").as_bytes());
                }
                self.child = None;
                self.permit = None;
                return Some((PublishEvent::Failed, self.to_json()));
            }
        }
        if self.started.elapsed() >= Duration::from_secs(self.timeout_secs) {
            self.terminate(JobStatus::TimedOut);
            return Some((PublishEvent::Failed, self.to_json()));
        }
        None
    }

    /// Kill and reap the child, recording `status` (only if still running).
    fn terminate(&mut self, status: JobStatus) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            if let Ok(exit) = child.wait() {
                self.exit_code = exit.code();
            }
        }
        self.permit = None;
        if self.status == JobStatus::Running {
            self.status = status;
            self.finished_ms = Some(now_epoch_ms());
        }
    }

    fn running(&self) -> bool {
        self.status == JobStatus::Running
    }

    fn to_json(&self) -> Value {
        let stderr = self
            .stderr
            .lock()
            .map(|tail| (tail.text(), tail.truncated, tail.total_bytes))
            .unwrap_or_else(|poisoned| {
                let tail = poisoned.into_inner();
                (tail.text(), tail.truncated, tail.total_bytes)
            });
        let elapsed_ms = match self.finished_ms {
            Some(finished) => finished.saturating_sub(self.started_ms),
            None => self.started.elapsed().as_millis() as u64,
        };
        json!({
            "id": self.id,
            "name": self.name,
            "package_id": self.package_id,
            "protocol": self.protocol.as_str(),
            "muxer": self.protocol.muxer(),
            "target": self.target,
            "input": self.input,
            "status": self.status.as_str(),
            "running": self.running(),
            "pid": self.pid,
            "exit_code": self.exit_code,
            "started_ms": self.started_ms,
            "finished_ms": self.finished_ms,
            "elapsed_ms": elapsed_ms,
            "timeout_secs": self.timeout_secs,
            "encoder": self.encoder,
            "hardware": self.hardware,
            "vendor": self.vendor,
            "args": self.args,
            "stderr": stderr.0,
            "stderr_truncated": stderr.1,
            "stderr_bytes": stderr.2,
        })
    }
}

#[derive(Default)]
struct PublisherTable {
    next_id: u32,
    jobs: Vec<Job>,
    event_sink: Option<PublishEventSink>,
}

impl PublisherTable {
    fn refresh_all(&mut self) {
        let sink = self.event_sink.clone();
        let mut events = Vec::new();
        for job in self.jobs.iter_mut() {
            if let Some(event) = job.refresh() {
                events.push(event);
            }
        }
        emit_publish_events(&sink, events);
    }

    fn running_count(&self) -> usize {
        self.jobs.iter().filter(|job| job.running()).count()
    }

    /// Evict oldest finished jobs until inserting one more keeps the history
    /// within `max_history`. Returns an error when every retained job is still
    /// running (which the concurrency bound should prevent).
    fn make_room(&mut self, max_history: usize) -> Result<(), String> {
        let limit = max_history.max(1);
        while self.jobs.len() >= limit {
            match self.jobs.iter().position(|job| !job.running()) {
                Some(index) => {
                    self.jobs.remove(index);
                }
                None => return Err("publish job history is full of running jobs".into()),
            }
        }
        Ok(())
    }
}

/// Shared table of bounded outbound ffmpeg publish children.
///
/// Clones share the same table. Dropping the last clone kills and reaps every
/// remaining child process.
#[derive(Clone, Default)]
pub struct LivePublisher {
    inner: Arc<Mutex<PublisherTable>>,
}

impl std::fmt::Debug for LivePublisher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LivePublisher").finish()
    }
}

impl LivePublisher {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, PublisherTable> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Install the terminal-event sink (`completed`/`failed`/`stopped`).
    /// The sink is invoked while the publisher table lock is held and must
    /// not block or call back into this publisher.
    pub fn set_event_sink(&self, sink: PublishEventSink) {
        self.lock().event_sink = Some(sink);
    }

    /// Start a validated publish job. Returns the job snapshot JSON.
    pub fn start(&self, request: &PublishRequest) -> Result<Value, LivePublishError> {
        let program = ffmpeg_bin();
        let encode_opts = request.encode.clone();
        let codec = hwaccel::requested_codec(&encode_opts).unwrap_or_else(|| "h264".into());
        let (mut encoder, mut hardware, mut vendor) =
            hwaccel::resolve_encoder(&codec, &encode_opts).map_err(LivePublishError::Validation)?;
        let mut args = request
            .build_args(&encoder, hardware)
            .map_err(LivePublishError::Validation)?;

        let mut table = self.lock();
        table.refresh_all();
        let running = table.running_count();
        let running_limit = max_running_jobs();
        if running >= running_limit {
            return Err(LivePublishError::Capacity(format!(
                "capacity: live publish is limited to {running_limit} concurrent job(s) ({running} running)"
            )));
        }
        let history_limit = max_history_jobs();
        table.make_room(history_limit).map_err(LivePublishError::Capacity)?;

        let permit = hwaccel::acquire_job(&encoder, encode_opts.threads, None).map_err(|err| {
            if err.starts_with("capacity:") {
                LivePublishError::Capacity(err)
            } else {
                LivePublishError::Capacity(format!("capacity: {err}"))
            }
        })?;

        let spawn_once = |args: &[String]| -> Result<Child, String> {
            let mut command = Command::new(&program);
            command
                .args(args)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::piped());
            hwaccel::apply_low_priority(&mut command, encode_opts.low_priority);
            command.spawn().map_err(|err| {
                format!("cannot spawn {program} for live publish: {err}")
            })
        };

        let mut child = spawn_once(&args).map_err(LivePublishError::Spawn)?;
        // Hardware encoders can reject the input at init time; fall back to the
        // CPU encoder unless GPU use was explicitly forced.
        if hardware {
            let deadline = Instant::now() + Duration::from_millis(1200);
            let mut exited = None;
            while Instant::now() < deadline {
                match child.try_wait() {
                    Ok(Some(status)) => {
                        exited = Some(status);
                        break;
                    }
                    Ok(None) => std::thread::sleep(Duration::from_millis(40)),
                    Err(_) => break,
                }
            }
            if exited.is_some() {
                if encode_opts.force_gpu {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(LivePublishError::Spawn(format!(
                        "forced GPU publish encoder {encoder} exited during startup"
                    )));
                }
                encoder = hwaccel::cpu_encoder(&codec).to_string();
                hardware = false;
                vendor = "cpu".into();
                args = request
                    .build_args(&encoder, hardware)
                    .map_err(LivePublishError::Validation)?;
                child = spawn_once(&args).map_err(LivePublishError::Spawn)?;
            }
        }

        let pid = child.id();
        let stderr_tail = Arc::new(Mutex::new(StderrTail::default()));
        if let Some(mut stderr) = child.stderr.take() {
            let tail = stderr_tail.clone();
            std::thread::spawn(move || {
                let mut buf = [0u8; 4096];
                loop {
                    match stderr.read(&mut buf) {
                        Ok(0) => break,
                        Ok(read) => {
                            if let Ok(mut guard) = tail.lock() {
                                guard.push(&buf[..read]);
                            }
                        }
                        Err(_) => break,
                    }
                }
            });
        }
        let id = table
            .next_id
            .checked_add(1)
            .ok_or_else(|| LivePublishError::Spawn("publish job id space is exhausted".into()))?;
        table.next_id = id;
        let started_ms = now_epoch_ms();
        let timeout_secs = request.timeout_secs;
        let job = Job {
            id,
            name: request.name.clone(),
            package_id: request.package_id,
            protocol: request.protocol,
            target: request.target.clone(),
            input: request.input.describe().to_string(),
            args: args.clone(),
            pid,
            started_ms,
            started: Instant::now(),
            timeout_secs,
            encoder: encoder.clone(),
            hardware,
            vendor,
            status: JobStatus::Running,
            exit_code: None,
            finished_ms: None,
            stderr: stderr_tail,
            child: Some(child),
            permit: Some(permit),
        };
        let snapshot = job.to_json();
        table.jobs.push(job);
        drop(table);

        // Watchdog: polls the child so a natural exit is reaped even when no
        // one asks for status, enforces the hard timeout and releases the
        // capacity permit as soon as the job finishes.
        let weak: Weak<Mutex<PublisherTable>> = Arc::downgrade(&self.inner);
        std::thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(timeout_secs);
            loop {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if !remaining.is_zero() {
                    std::thread::sleep(remaining.min(Duration::from_millis(200)));
                }
                let Some(inner) = weak.upgrade() else {
                    return;
                };
                let mut table = inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                let sink = table.event_sink.clone();
                let Some(job) = table.jobs.iter_mut().find(|job| job.id == id) else {
                    return;
                };
                if let Some((event, snapshot)) = job.refresh() {
                    emit_publish_events(&sink, vec![(event, snapshot)]);
                }
                if job.status != JobStatus::Running {
                    return;
                }
                if Instant::now() >= deadline {
                    job.terminate(JobStatus::TimedOut);
                    return;
                }
            }
        });

        Ok(snapshot)
    }

    /// JSON list of all retained jobs (statuses refreshed).
    pub fn list_json(&self) -> Value {
        let mut table = self.lock();
        table.refresh_all();
        let jobs: Vec<Value> = table.jobs.iter().map(Job::to_json).collect();
        let running = table.running_count();
        json!({
            "ok": true,
            "jobs": jobs,
            "running_count": running,
            "max_running": max_running_jobs(),
            "max_history": max_history_jobs(),
            "protocols": PROTOCOLS,
        })
    }

    /// JSON snapshot of one job.
    pub fn status_json(&self, id: u32) -> Result<Value, LivePublishError> {
        let mut table = self.lock();
        let sink = table.event_sink.clone();
        let job = table
            .jobs
            .iter_mut()
            .find(|job| job.id == id)
            .ok_or(LivePublishError::NotFound(id))?;
        if let Some((event, snapshot)) = job.refresh() {
            emit_publish_events(&sink, vec![(event, snapshot)]);
        }
        Ok(json!({ "ok": true, "job": job.to_json() }))
    }

    /// Gracefully stop a running job (`q` on stdin, then kill after a short
    /// grace period). Already-finished jobs are reported unchanged.
    pub fn stop(&self, id: u32) -> Result<Value, LivePublishError> {
        let mut table = self.lock();
        let sink = table.event_sink.clone();
        let job = table
            .jobs
            .iter_mut()
            .find(|job| job.id == id)
            .ok_or(LivePublishError::NotFound(id))?;
        if let Some((event, snapshot)) = job.refresh() {
            emit_publish_events(&sink, vec![(event, snapshot)]);
        }
        if job.status != JobStatus::Running {
            return Ok(json!({
                "ok": true,
                "stopped": false,
                "already_finished": true,
                "job": job.to_json(),
            }));
        }
        if let Some(mut child) = job.child.take() {
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(b"q\n");
                let _ = stdin.flush();
            }
            let deadline = Instant::now() + Duration::from_secs(2);
            let mut exited: Option<std::process::ExitStatus> = None;
            while Instant::now() < deadline {
                match child.try_wait() {
                    Ok(Some(status)) => {
                        exited = Some(status);
                        break;
                    }
                    Ok(None) => std::thread::sleep(Duration::from_millis(40)),
                    Err(_) => break,
                }
            }
            if exited.is_none() {
                let _ = child.kill();
                exited = child.wait().ok();
            }
            job.exit_code = exited.and_then(|status| status.code());
        }
        job.permit = None;
        job.status = JobStatus::Stopped;
        job.finished_ms = Some(now_epoch_ms());
        let snapshot = job.to_json();
        emit_publish_events(
            &sink,
            vec![(PublishEvent::Stopped, snapshot.clone())],
        );
        Ok(json!({
            "ok": true,
            "stopped": true,
            "already_finished": false,
            "job": snapshot,
        }))
    }

    /// Immediately kill and reap a running job. Already-finished jobs are
    /// reported unchanged.
    pub fn cancel(&self, id: u32) -> Result<Value, LivePublishError> {
        let mut table = self.lock();
        let sink = table.event_sink.clone();
        let job = table
            .jobs
            .iter_mut()
            .find(|job| job.id == id)
            .ok_or(LivePublishError::NotFound(id))?;
        if let Some((event, snapshot)) = job.refresh() {
            emit_publish_events(&sink, vec![(event, snapshot)]);
        }
        if job.status != JobStatus::Running {
            return Ok(json!({
                "ok": true,
                "cancelled": false,
                "already_finished": true,
                "job": job.to_json(),
            }));
        }
        job.terminate(JobStatus::Cancelled);
        let snapshot = job.to_json();
        emit_publish_events(
            &sink,
            vec![(PublishEvent::Stopped, snapshot.clone())],
        );
        Ok(json!({
            "ok": true,
            "cancelled": true,
            "already_finished": false,
            "job": snapshot,
        }))
    }

    /// Stop every running job (used by tests/cleanup helpers).
    pub fn stop_all(&self, status: JobStatus) {
        let mut table = self.lock();
        let mut events = Vec::new();
        for job in table.jobs.iter_mut() {
            if let Some(event) = job.refresh() {
                events.push(event);
            }
            if job.status == JobStatus::Running {
                job.terminate(status);
            }
        }
        let sink = table.event_sink.clone();
        emit_publish_events(&sink, events);
    }
}

impl Drop for LivePublisher {
    fn drop(&mut self) {
        if Arc::strong_count(&self.inner) != 1 {
            return;
        }
        if let Some(mutex) = Arc::get_mut(&mut self.inner) {
            let table = mutex
                .get_mut()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            for job in table.jobs.iter_mut() {
                if job.running() {
                    job.terminate(JobStatus::Stopped);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex as StdMutex;

    static ENV_LOCK: StdMutex<()> = StdMutex::new(());

    struct EnvGuard {
        key: &'static str,
        previous: Option<std::ffi::OsString>,
    }

    impl EnvGuard {
        fn set(key: &'static str, value: &std::ffi::OsStr) -> Self {
            let previous = std::env::var_os(key);
            std::env::set_var(key, value);
            Self { key, previous }
        }
    }

    impl Drop for EnvGuard {
        fn drop(&mut self) {
            match &self.previous {
                Some(value) => std::env::set_var(self.key, value),
                None => std::env::remove_var(self.key),
            }
        }
    }

    fn parse(value: Value) -> PublishRequest {
        PublishRequest::from_json(&value).expect("valid publish request")
    }

    fn temp_file(tag: &str) -> std::path::PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "ocstream-live-{tag}-{}-{stamp}.mp4",
            std::process::id()
        ));
        std::fs::write(&path, b"placeholder").unwrap();
        path
    }

    #[test]
    fn request_validation_covers_protocols_paths_and_ports() {
        let source = temp_file("validation");
        let src = source.to_string_lossy().to_string();
        let valid_targets = [
            ("rtmp://host/app/stream", None, "rtmp", "flv"),
            ("rtmp://host:1935/live/key?x=1", None, "rtmp", "flv"),
            ("rtmps://host/app/stream", None, "rtmps", "flv"),
            ("srt://host:9000?mode=caller", None, "srt", "mpegts"),
            ("rist://host:5000", None, "rist", "mpegts"),
            ("udp://host:5000", Some("mpegts"), "mpegts", "mpegts"),
            ("tcp://host:5000", Some("mpegts"), "mpegts", "mpegts"),
            ("udp://host:5000", None, "udp", "mpegts"),
            ("tcp://host:5000", None, "tcp", "mpegts"),
            ("rtp://host:5000", None, "rtp", "rtp_mpegts"),
        ];
        for (target, protocol, expected_protocol, expected_muxer) in valid_targets {
            let mut body = json!({"target": target, "source_file": src});
            if let Some(protocol) = protocol {
                body["protocol"] = json!(protocol);
            }
            let request = PublishRequest::from_json(&body).unwrap_or_else(|err| panic!("{target}: {err}"));
            assert_eq!(request.protocol.as_str(), expected_protocol, "{target}");
            assert_eq!(request.protocol.muxer(), expected_muxer, "{target}");
        }

        // Missing path for RTMP, missing port for SRT/UDP, wrong scheme, bad ports.
        for (protocol, target) in [
            (None, "rtmp://host"),
            (None, "rtmp://host/"),
            (None, "rtmp://host/stream"),
            (None, "srt://host"),
            (None, "udp://host"),
            (None, "rtmp://host:notaport/app/stream"),
            (None, "rtmp://host:70000/app/stream"),
            (None, "rtmp://host:0/app/stream"),
            (Some("rtmp"), "rtmps://host/app/stream"),
            (Some("srt"), "rtmp://host/app/stream"),
            (Some("mpegts"), "rtp://host:5000"),
            (Some("bogus"), "rtmp://host/app/stream"),
            (None, "http://host/app/stream"),
            (None, "rtmp://user:pass@host/app/stream"),
            (None, "rtmp://host/app/stream with space"),
            (None, "rtmp://host/app/str\neam"),
        ] {
            let mut body = json!({"target": target, "source_file": src});
            if let Some(protocol) = protocol {
                body["protocol"] = json!(protocol);
            }
            assert!(
                PublishRequest::from_json(&body).is_err(),
                "protocol {protocol:?} target {target:?} should be rejected"
            );
        }
        // Non-ASCII target is rejected.
        let body = json!({"target": "rtmp://host/app/stréam", "source_file": src});
        assert!(PublishRequest::from_json(&body).is_err());

        // Source input validation.
        for body in [
            json!({"target": "rtmp://host/app/stream"}),
            json!({"target": "rtmp://host/app/stream", "source_file": src, "source_url": "lavfi:testsrc"}),
            json!({"target": "rtmp://host/app/stream", "source_file": "Z:\\definitely\\missing\\file.mp4"}),
            json!({"target": "rtmp://host/app/stream", "source_url": "lavfi:"}),
            json!({"target": "rtmp://host/app/stream", "source_url": "ftp://host/file"}),
        ] {
            assert!(PublishRequest::from_json(&body).is_err(), "{body}");
        }
        let lavfi = PublishRequest::from_json(&json!({
            "target": "rtmp://host/app/stream",
            "source_url": "lavfi:testsrc2=size=160x90:rate=25"
        }))
        .unwrap();
        assert_eq!(lavfi.input, PublishInput::Lavfi("testsrc2=size=160x90:rate=25".into()));
        let url = PublishRequest::from_json(&json!({
            "target": "srt://host:9000",
            "source_url": "https://example.test/live.ts"
        }))
        .unwrap();
        assert_eq!(url.input, PublishInput::Url("https://example.test/live.ts".into()));

        // Timeout, bitrate, keyframe, package/name validation.
        for bad in [
            json!({"target": "rtmp://host/app/stream", "source_file": src, "timeout_secs": 0}),
            json!({"target": "rtmp://host/app/stream", "source_file": src, "timeout_secs": 90000}),
            json!({"target": "rtmp://host/app/stream", "source_file": src, "video_bitrate": "fast"}),
            json!({"target": "rtmp://host/app/stream", "source_file": src, "video_bitrate": "0k"}),
            json!({"target": "rtmp://host/app/stream", "source_file": src, "audio_bitrate": "128 k"}),
            json!({"target": "rtmp://host/app/stream", "source_file": src, "keyframe_secs": 0}),
            json!({"target": "rtmp://host/app/stream", "source_file": src, "package_id": 0}),
            json!({"target": "rtmp://host/app/stream", "source_file": src, "loop": "yes"}),
            json!({"target": "rtmp://host/app/stream", "source_file": src, "codec": "hevc"}),
            json!({"target": "rtmp://host/app/stream", "source_file": src, "encode": {"codec": "vp9"}}),
            json!({"target": "rtmp://host/app/stream", "source_file": src, "encode": []}),
            json!({"target": "rtmp://host/app/stream", "source_file": src, "tls_ca_file": src}),
            json!({"protocol": "rtmps", "target": "rtmps://host/app/stream", "source_file": src, "tls_ca_file": "Z:\\missing\\ca.pem"}),
            json!({"protocol": "rtmps", "target": "rtmps://host/app/stream", "source_file": src, "tls_ca_file": 5}),
        ] {
            assert!(PublishRequest::from_json(&bad).is_err(), "{bad}");
        }
        let request = parse(json!({
            "target": "rtmp://host/app/stream",
            "source_file": src,
            "timeout_secs": 30,
            "video_bitrate_kbps": 1500,
            "audio_bitrate": "96k",
            "keyframe_secs": 1,
            "package_id": 7,
            "name": "  Main output  ",
            "threads": 2,
            "low_priority": false
        }));
        assert_eq!(request.timeout_secs, 30);
        assert_eq!(request.video_bitrate, "1500k");
        assert_eq!(request.audio_bitrate, "96k");
        assert_eq!(request.keyframe_secs, 1);
        assert_eq!(request.package_id, Some(7));
        assert_eq!(request.name.as_deref(), Some("Main output"));
        assert_eq!(request.encode.threads, 2);
        assert_eq!(request.encode.codec.as_deref(), Some("h264"));
        let _ = std::fs::remove_file(&source);
    }

    #[test]
    fn build_args_use_protocol_muxers_h264_aac_and_never_shell_interpolate() {
        let source = temp_file("args");
        let src = source.to_string_lossy().to_string();
        let hostile_target = "rtmp://127.0.0.1:1935/live/key;$(touch)_`id`|&";
        let request = parse(json!({
            "protocol": "rtmp",
            "target": hostile_target,
            "source_file": src,
            "loop": true,
            "video_bitrate": "1800k",
            "audio_bitrate": "96k",
            "keyframe_secs": 2,
            "threads": 2
        }));
        let args = request.build_args("libx264", false).unwrap();
        let joined = args.join(" ");
        assert!(joined.contains("-re"), "{joined}");
        assert!(joined.contains("-stream_loop -1"), "{joined}");
        assert!(joined.contains("-c:v libx264"), "{joined}");
        assert!(joined.contains("-tune zerolatency"), "{joined}");
        assert!(joined.contains("-c:a aac"), "{joined}");
        assert!(joined.contains("-b:v 1800k"), "{joined}");
        assert!(joined.contains("-b:a 96k"), "{joined}");
        assert!(joined.contains("-g 50"), "{joined}");
        assert!(joined.contains("-f flv"), "{joined}");
        // The whole target (including shell metacharacters) stays one argv
        // entry; no shell is ever spawned.
        assert_eq!(args.last().map(String::as_str), Some(hostile_target));
        assert_eq!(args.iter().filter(|arg| arg.contains(hostile_target)).count(), 1);
        assert!(!args.iter().any(|arg| arg == "key;$(touch)_`id`|&" || arg == "touch"));

        // Protocol-specific muxers.
        let srt = parse(json!({"target": "srt://127.0.0.1:9000", "source_file": src}));
        assert!(srt.build_args("libx264", false).unwrap().join(" ").contains("-f mpegts srt://127.0.0.1:9000"));
        let rist = parse(json!({"target": "rist://127.0.0.1:5000", "source_file": src}));
        assert!(rist.build_args("libx264", false).unwrap().join(" ").contains("-f mpegts rist://127.0.0.1:5000"));
        let udp = parse(json!({"target": "udp://127.0.0.1:5000", "source_file": src}));
        assert!(udp.build_args("libx264", false).unwrap().join(" ").contains("-f mpegts udp://127.0.0.1:5000"));
        let tcp = parse(json!({"target": "tcp://127.0.0.1:5000", "source_file": src}));
        assert!(tcp.build_args("libx264", false).unwrap().join(" ").contains("-f mpegts tcp://127.0.0.1:5000"));
        let mpegts = parse(json!({"protocol": "mpegts", "target": "udp://127.0.0.1:5000", "source_file": src}));
        assert_eq!(mpegts.protocol, PublishProtocol::Mpegts);
        assert!(mpegts.build_args("libx264", false).unwrap().join(" ").contains("-f mpegts udp://127.0.0.1:5000"));
        let rtp = parse(json!({"target": "rtp://127.0.0.1:5000", "source_file": src}));
        assert!(rtp.build_args("libx264", false).unwrap().join(" ").contains("-f rtp_mpegts rtp://127.0.0.1:5000"));
        let rtmps = parse(json!({"target": "rtmps://127.0.0.1:443/live/key", "source_file": src}));
        assert_eq!(rtmps.protocol, PublishProtocol::Rtmps);
        assert!(rtmps.build_args("libx264", false).unwrap().join(" ").contains("-f flv rtmps://127.0.0.1:443/live/key"));
        // Optional custom CA bundle for RTMPS is passed as a single argv pair.
        let rtmps_ca = parse(json!({
            "target": "rtmps://localhost:443/live/key",
            "source_file": src,
            "tls_ca_file": src
        }));
        let rtmps_ca_args = rtmps_ca.build_args("libx264", false).unwrap();
        let ca_pair = rtmps_ca_args
            .windows(2)
            .filter(|pair| pair[0] == "-ca_file" && pair[1] == src)
            .count();
        assert_eq!(ca_pair, 1, "{rtmps_ca_args:?}");
        let joined_ca = rtmps_ca_args.join(" ");
        assert!(
            joined_ca.contains(&format!("-f flv -ca_file {src} rtmps://localhost:443/live/key")),
            "{joined_ca}"
        );
        // Non-RTMPS requests never carry a CA bundle argument.
        assert!(!rist.build_args("libx264", false).unwrap().iter().any(|arg| arg == "-ca_file"));

        // Hardware encoder arguments omit CPU-only preset/tune switches.
        let hardware_args = request.build_args("h264_nvenc", true).unwrap().join(" ");
        assert!(hardware_args.contains("-c:v h264_nvenc"), "{hardware_args}");
        assert!(!hardware_args.contains("-preset ultrafast"), "{hardware_args}");
        assert!(!hardware_args.contains("-tune zerolatency"), "{hardware_args}");
        let _ = std::fs::remove_file(&source);
    }

    #[test]
    fn configured_target_finds_publish_destination_keys() {
        let empty = json!({"destination": "backup", "target": "  "});
        let with_target = json!({"rtmp_url": "rtmp://host/app/key"});
        assert_eq!(configured_target(&[&empty]), None);
        assert_eq!(
            configured_target(&[&empty, &with_target]),
            Some("rtmp://host/app/key")
        );
        let publish = json!({"publish_url": "srt://host:9000"});
        assert_eq!(configured_target(&[&publish]), Some("srt://host:9000"));
    }

    #[test]
    fn capacity_bound_reports_limited_error_and_stop_all_cleans_up() {
        use std::net::TcpListener;
        let _lock = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _env = EnvGuard::set(MAX_JOBS_ENV, std::ffi::OsStr::new("1"));
        // A local TCP listener keeps the first ffmpeg job alive so the
        // concurrency bound is exercised deterministically.
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let accept = std::thread::spawn(move || {
            if let Ok((stream, _)) = listener.accept() {
                std::thread::sleep(Duration::from_millis(900));
                drop(stream);
            }
        });
        let publisher = LivePublisher::new();
        let request = parse(json!({
            "protocol": "tcp",
            "target": format!("tcp://127.0.0.1:{port}"),
            "source_url": "lavfi:testsrc2=size=64x36:rate=10",
            "timeout_secs": 30,
            "prefer": "cpu",
            "threads": 1,
            "low_priority": true
        }));
        let first = publisher
            .start(&request)
            .unwrap_or_else(|err| panic!("first job should start: {err}"));
        assert_eq!(first["status"], "running");
        let first_id = first["id"].as_u64().unwrap() as u32;
        assert!(first["pid"].as_u64().unwrap() > 0);
        let err = publisher.start(&request).unwrap_err();
        assert!(matches!(err, LivePublishError::Capacity(_)), "{err:?}");
        assert!(err.to_string().contains("capacity"));
        // Status exposes pid/status/stderr and arguments as argv entries.
        let status = publisher.status_json(first_id).unwrap();
        assert_eq!(status["job"]["id"], first_id);
        assert_eq!(status["job"]["protocol"], "tcp");
        assert_eq!(status["job"]["muxer"], "mpegts");
        assert!(status["job"]["args"].as_array().unwrap().len() > 5);
        // cancel/stop are immediate and idempotent.
        let cancelled = publisher.cancel(first_id).unwrap();
        assert_eq!(cancelled["cancelled"], true);
        assert_eq!(cancelled["job"]["status"], "cancelled");
        let again = publisher.cancel(first_id).unwrap();
        assert_eq!(again["already_finished"], true);
        assert_eq!(again["cancelled"], false);
        let stopped = publisher.stop(first_id).unwrap();
        assert_eq!(stopped["already_finished"], true);
        // Unknown id -> NotFound.
        assert!(matches!(
            publisher.status_json(999_999),
            Err(LivePublishError::NotFound(999_999))
        ));
        assert!(matches!(
            publisher.stop(999_999),
            Err(LivePublishError::NotFound(999_999))
        ));
        // A new job starts now that the previous one is finished.
        let second = publisher.start(&request).expect("slot freed after cancel");
        let second_id = second["id"].as_u64().unwrap() as u32;
        let stopped = publisher.stop(second_id).unwrap();
        assert_eq!(stopped["job"]["status"], "stopped");
        assert!(matches!(
            stopped["stopped"].as_bool(),
            Some(true) | Some(false)
        ));
        publisher.stop_all(JobStatus::Stopped);
        let _ = accept.join();
    }
}
