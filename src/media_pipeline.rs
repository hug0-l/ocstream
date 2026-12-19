//! Per-channel live media pipeline: a real `ffmpeg` HLS segmenter child process.
//!
//! Each active channel whose configuration names a media input (`source_url`,
//! `output_dir`, `segment_secs` on the channel) gets one long-running ffmpeg
//! child that reads the input in real time (lavfi test pattern, looped file or
//! live URL) and maintains a sliding-window live playlist:
//!
//! ```text
//! <output_dir>/index.m3u8   (default output_dir: data/channels/<channel id>)
//! <output_dir>/seg000000.ts, seg000001.ts, ...
//! ```
//!
//! The child processes are tracked in a shared table ([`MediaPipelines`]) owned
//! by `ChannelManager`: starting a configured channel spawns the segmenter,
//! stopping/completing/failing/removing the channel kills and reaps it, and
//! dropping the last manager clone terminates any remaining child.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

/// Default HLS segment duration in seconds when a channel does not set one.
pub const DEFAULT_SEGMENT_SECS: u32 = 2;
/// Minimum/maximum allowed segment duration in seconds.
pub const MIN_SEGMENT_SECS: u32 = 1;
pub const MAX_SEGMENT_SECS: u32 = 60;
/// Number of segments kept in the sliding live playlist.
pub const DEFAULT_HLS_LIST_SIZE: u32 = 6;
/// Environment override for the ffmpeg executable path.
pub const FFMPEG_ENV: &str = "FFMPEG_BIN";
/// Environment override for the default channels output root.
pub const CHANNELS_DIR_ENV: &str = "OCSTREAM_CHANNELS_DIR";
/// Default channels output root (relative to the process working directory).
pub const DEFAULT_CHANNELS_DIR: &str = "data/channels";

fn ffmpeg_bin() -> String {
    std::env::var(FFMPEG_ENV)
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "ffmpeg".to_string())
}

/// Root directory for default per-channel media output (`data/channels`).
pub fn channels_dir() -> PathBuf {
    match std::env::var_os(CHANNELS_DIR_ENV) {
        Some(value) if !value.is_empty() => PathBuf::from(value),
        _ => PathBuf::from(DEFAULT_CHANNELS_DIR),
    }
}

/// Default output directory for one channel: `<channels_dir>/<channel id>`.
pub fn default_output_dir(channel_id: u32) -> PathBuf {
    channels_dir().join(channel_id.to_string())
}

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

/// Resolved media pipeline settings for one channel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaPipelineConfig {
    pub channel_id: u32,
    /// Input specification: `lavfi:<graph>` for a synthetic source, otherwise
    /// a file path or stream URL. Files are looped so the live playlist keeps
    /// growing for the lifetime of the channel.
    pub input: String,
    pub output_dir: PathBuf,
    pub segment_secs: u32,
    pub list_size: u32,
    /// Optional hardware-acceleration / resource options. `None` selects the
    /// default policy (h264 with automatic hardware detection and CPU fallback).
    pub encode: Option<crate::hwaccel::EncodeOptions>,
}

impl MediaPipelineConfig {
    pub fn new(channel_id: u32, input: impl Into<String>, output_dir: impl Into<PathBuf>) -> Self {
        Self {
            channel_id,
            input: input.into(),
            output_dir: output_dir.into(),
            segment_secs: DEFAULT_SEGMENT_SECS,
            list_size: DEFAULT_HLS_LIST_SIZE,
            encode: None,
        }
    }

    pub fn with_segment_secs(mut self, segment_secs: u32) -> Self {
        self.segment_secs = segment_secs;
        self
    }

    pub fn with_list_size(mut self, list_size: u32) -> Self {
        self.list_size = list_size;
        self
    }

    pub fn with_encode(mut self, encode: crate::hwaccel::EncodeOptions) -> Self {
        self.encode = Some(encode);
        self
    }

    /// Encode policy with h264 as the default codec when unspecified.
    pub fn encode_options(&self) -> crate::hwaccel::EncodeOptions {
        let mut opts = self.encode.clone().unwrap_or_default();
        if opts.codec.is_none() && opts.encoder.is_none() {
            opts.codec = Some("h264".into());
        }
        opts
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.input.trim().is_empty() {
            return Err("media pipeline input (source_url) is required".into());
        }
        if !(MIN_SEGMENT_SECS..=MAX_SEGMENT_SECS).contains(&self.segment_secs) {
            return Err(format!(
                "segment_secs must be {MIN_SEGMENT_SECS}..={MAX_SEGMENT_SECS}"
            ));
        }
        if self.list_size == 0 || self.list_size > 1000 {
            return Err("hls list size must be 1..=1000".into());
        }
        Ok(())
    }

    pub fn playlist_path(&self) -> PathBuf {
        self.output_dir.join("index.m3u8")
    }

    pub fn segment_pattern(&self) -> PathBuf {
        self.output_dir.join("seg%06d.ts")
    }

    /// Build the legacy CPU libx264 ffmpeg argument vector (without argv[0]).
    pub fn ffmpeg_args(&self) -> Vec<OsString> {
        let opts = crate::hwaccel::EncodeOptions { codec: Some("h264".into()), ..Default::default() };
        self.ffmpeg_args_with_encoder("libx264", false, &opts)
    }

    /// Build ffmpeg args for a resolved encoder, applying thread/filter caps,
    /// optional bitrate limits and low-priority spawn flags at start time.
    pub fn ffmpeg_args_with_encoder(
        &self,
        encoder: &str,
        hardware: bool,
        opts: &crate::hwaccel::EncodeOptions,
    ) -> Vec<OsString> {
        let seg = self.segment_secs.to_string();
        let gop = (self.segment_secs.saturating_mul(25)).max(25).to_string();
        let list = self.list_size.to_string();
        let input = self.input.trim();
        let mut args: Vec<OsString> = vec![
            OsString::from("-hide_banner"),
            OsString::from("-loglevel"),
            OsString::from("error"),
            OsString::from("-y"),
        ];
        args.extend(opts.global_args().into_iter().map(OsString::from));
        args.push(OsString::from("-re"));
        if let Some(spec) = input.strip_prefix("lavfi:") {
            args.push(OsString::from("-f"));
            args.push(OsString::from("lavfi"));
            args.push(OsString::from("-i"));
            args.push(OsString::from(spec));
        } else {
            // Loop a finite file so a live channel keeps producing segments;
            // URLs are passed through directly.
            if Path::new(input).is_file() {
                args.push(OsString::from("-stream_loop"));
                args.push(OsString::from("-1"));
            }
            args.push(OsString::from("-i"));
            args.push(OsString::from(input));
        }
        // Re-encode into H.264/AAC so any input becomes an MPEG-TS HLS rendition.
        let mut out: Vec<String> = vec![
            "-threads".into(),
            opts.threads.max(1).to_string(),
            "-c:v".into(),
            encoder.to_string(),
        ];
        if let Ok(extra) = opts.encoder_args(encoder) {
            out.extend(extra);
        }
        if !hardware && (encoder == "libx264" || encoder == "libx265") {
            out.extend(["-preset".into(), "ultrafast".into(), "-pix_fmt".into(), "yuv420p".into()]);
        }
        out.extend(["-g".into(), gop.clone(), "-keyint_min".into(), gop]);
        if !hardware {
            out.extend(["-sc_threshold".into(), "0".into()]);
        }
        if let Some(bitrate) = &opts.bitrate {
            out.extend([
                "-b:v".into(), bitrate.clone(), "-maxrate".into(), bitrate.clone(), "-bufsize".into(), bitrate.clone(),
            ]);
        }
        out.extend([
            "-c:a".into(), "aac".into(), "-f".into(), "hls".into(), "-hls_time".into(), seg,
            "-hls_list_size".into(), list, "-hls_flags".into(), "delete_segments+omit_endlist".into(),
            "-hls_segment_filename".into(),
        ]);
        args.extend(out.into_iter().map(OsString::from));
        args.push(self.segment_pattern().into_os_string());
        args.push(self.playlist_path().into_os_string());
        args
    }

    pub fn to_json(&self) -> Value {
        json!({
            "channel_id": self.channel_id,
            "source_url": self.input,
            "output_dir": self.output_dir.to_string_lossy().replace('\\', "/"),
            "segment_secs": self.segment_secs,
            "list_size": self.list_size,
            "encode": self.encode.as_ref().map(|e| e.to_json()),
        })
    }
}

/// List the `seg*.ts` segment files currently present in `dir`, sorted by name.
pub fn scan_segments(dir: &Path) -> Vec<String> {
    let mut segments: Vec<String> = std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .filter_map(|entry| {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if name.starts_with("seg") && name.ends_with(".ts") && entry.path().is_file()
                    {
                        Some(name)
                    } else {
                        None
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    segments.sort();
    segments
}

struct PipelineProc {
    child: Child,
    pid: u32,
    config: MediaPipelineConfig,
    started_ms: u64,
    encoder: String,
    hardware: bool,
    vendor: String,
    _permit: crate::hwaccel::JobPermit,
}

impl PipelineProc {
    fn is_alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    fn terminate(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl std::fmt::Debug for PipelineProc {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PipelineProc")
            .field("pid", &self.pid)
            .field("config", &self.config)
            .finish()
    }
}

/// Point-in-time view of one channel's media pipeline (configured and/or live).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PipelineSnapshot {
    pub channel_id: u32,
    pub running: bool,
    pub pid: Option<u32>,
    pub config: Option<MediaPipelineConfig>,
    pub playlist_exists: bool,
    pub segments: Vec<String>,
    pub started_ms: Option<u64>,
    pub encoder: Option<String>,
    pub hardware: Option<bool>,
    pub vendor: Option<String>,
}

impl PipelineSnapshot {
    pub fn to_json(&self) -> Value {
        let (source_url, output_dir, segment_secs, list_size) = match &self.config {
            Some(cfg) => (
                cfg.input.clone(),
                cfg.output_dir.to_string_lossy().replace('\\', "/"),
                cfg.segment_secs,
                cfg.list_size,
            ),
            None => (String::new(), String::new(), DEFAULT_SEGMENT_SECS, DEFAULT_HLS_LIST_SIZE),
        };
        let playlist = if output_dir.is_empty() {
            String::new()
        } else {
            format!("{output_dir}/index.m3u8")
        };
        json!({
            "channel_id": self.channel_id,
            "running": self.running,
            "pid": self.pid,
            "configured": self.config.is_some(),
            "source_url": source_url,
            "output_dir": output_dir,
            "segment_secs": segment_secs,
            "list_size": list_size,
            "playlist": playlist,
            "playlist_exists": self.playlist_exists,
            "segments": self.segments,
            "started_ms": self.started_ms,
            "encoder": self.encoder,
            "hardware": self.hardware,
            "vendor": self.vendor,
        })
    }
}

/// Shared table of running per-channel ffmpeg HLS segmenter children.
///
/// Clones share the same table so `ChannelManager` snapshots and rollbacks
/// observe the same child processes; dropping the last clone kills any child
/// still running.
#[derive(Debug, Clone, Default)]
pub struct MediaPipelines {
    inner: Arc<Mutex<HashMap<u32, PipelineProc>>>,
}

impl MediaPipelines {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<u32, PipelineProc>> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Spawn the ffmpeg HLS segmenter child for `config.channel_id`.
    ///
    /// Any previous child for the same channel is stopped first. The child's
    /// stdout/stderr are discarded so a long-running pipeline never blocks on a
    /// full pipe, and stdin is null.
    pub fn start(&self, config: &MediaPipelineConfig) -> Result<PipelineSnapshot, String> {
        config.validate()?;
        self.stop(config.channel_id);
        std::fs::create_dir_all(&config.output_dir)
            .map_err(|err| format!("create {}: {err}", config.output_dir.display()))?;
        let program = ffmpeg_bin();
        let encode_opts = config.encode_options();
        let codec = crate::hwaccel::requested_codec(&encode_opts).unwrap_or_else(|| "h264".into());
        let (mut encoder, mut hardware, mut vendor) = crate::hwaccel::resolve_encoder(&codec, &encode_opts)?;
        let permit = crate::hwaccel::acquire_job(&encoder, encode_opts.threads, None)?;
        let spawn_once = |encoder: &str, hardware: bool| -> Result<Child, String> {
            let mut command = Command::new(&program);
            command
                .args(config.ffmpeg_args_with_encoder(encoder, hardware, &encode_opts))
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            crate::hwaccel::apply_low_priority(&mut command, encode_opts.low_priority);
            command.spawn().map_err(|err| {
                format!(
                    "cannot spawn {program} for channel {}: {err}",
                    config.channel_id
                )
            })
        };
        let mut child = spawn_once(&encoder, hardware)?;
        // Hardware encoders can reject inputs at init time (for example some
        // devices refuse very small frame sizes). Detect an early exit and fall
        // back to CPU unless GPU use was explicitly forced.
        if hardware {
            // Poll briefly for an init-time exit (typically well under 500 ms);
            // if the encoder opened successfully keep it running.
            let deadline = std::time::Instant::now() + std::time::Duration::from_millis(1200);
            let mut exited = None;
            while std::time::Instant::now() < deadline {
                match child.try_wait() {
                    Ok(Some(status)) => {
                        exited = Some(status);
                        break;
                    }
                    Ok(None) => std::thread::sleep(std::time::Duration::from_millis(40)),
                    Err(_) => break,
                }
            }
            if let Some(status) = exited {
                if encode_opts.force_gpu {
                    return Err(format!(
                        "forced GPU pipeline encoder {encoder} exited during startup ({status})"
                    ));
                }
                encoder = crate::hwaccel::cpu_encoder(&codec).to_string();
                hardware = false;
                vendor = "cpu".into();
                child = spawn_once(&encoder, hardware)?;
            }
        }
        let pid = child.id();
        let proc = PipelineProc {
            child,
            pid,
            config: config.clone(),
            started_ms: now_epoch_ms(),
            encoder,
            hardware,
            vendor,
            _permit: permit,
        };
        let mut map = self.lock();
        if let Some(mut old) = map.insert(config.channel_id, proc) {
            old.terminate();
        }
        drop(map);
        Ok(self.snapshot(config.channel_id, Some(config)))
    }

    /// Kill and reap the pipeline child for `channel_id`; returns true when a
    /// child was present and terminated.
    pub fn stop(&self, channel_id: u32) -> bool {
        let proc = self.lock().remove(&channel_id);
        match proc {
            Some(mut proc) => {
                proc.terminate();
                true
            }
            None => false,
        }
    }

    /// Stop every running pipeline child.
    pub fn stop_all(&self) {
        let procs: Vec<PipelineProc> = self.lock().drain().map(|(_, proc)| proc).collect();
        for mut proc in procs {
            proc.terminate();
        }
    }

    /// Whether a live ffmpeg child is currently tracked for `channel_id`.
    /// Reaps and forgets children that exited on their own.
    pub fn is_running(&self, channel_id: u32) -> bool {
        let mut map = self.lock();
        let alive = map
            .get_mut(&channel_id)
            .is_some_and(|proc| proc.is_alive());
        if !alive {
            map.remove(&channel_id);
        }
        alive
    }

    /// PID of the live pipeline child for `channel_id`, if any.
    pub fn pid(&self, channel_id: u32) -> Option<u32> {
        let mut map = self.lock();
        let alive = map
            .get_mut(&channel_id)
            .is_some_and(|proc| proc.is_alive());
        if alive {
            map.get(&channel_id).map(|proc| proc.pid)
        } else {
            map.remove(&channel_id);
            None
        }
    }

    /// Ids of every channel currently tracked in the live pipeline table.
    pub fn snapshot_ids(&self) -> Vec<u32> {
        self.lock().keys().copied().collect()
    }

    /// Snapshot of the pipeline for `channel_id`; when no live child exists the
    /// snapshot reports `running: false` and uses `fallback` for configuration.
    pub fn snapshot(
        &self,
        channel_id: u32,
        fallback: Option<&MediaPipelineConfig>,
    ) -> PipelineSnapshot {
        let live: Option<(u32, MediaPipelineConfig, u64, String, bool, String)> = {
            let mut map = self.lock();
            let alive = map.get_mut(&channel_id).is_some_and(|proc| proc.is_alive());
            if alive {
                map.get(&channel_id).map(|proc| {
                    (
                        proc.pid,
                        proc.config.clone(),
                        proc.started_ms,
                        proc.encoder.clone(),
                        proc.hardware,
                        proc.vendor.clone(),
                    )
                })
            } else {
                map.remove(&channel_id);
                None
            }
        };
        let (running, pid, config, started_ms, encoder, hardware, vendor) = match live {
            Some((pid, config, started_ms, encoder, hardware, vendor)) => {
                (true, Some(pid), Some(config), Some(started_ms), Some(encoder), Some(hardware), Some(vendor))
            }
            None => (false, None, fallback.cloned(), None, None, None, None),
        };
        let playlist_exists = config
            .as_ref()
            .map(|cfg| cfg.playlist_path().is_file())
            .unwrap_or(false);
        let segments = config
            .as_ref()
            .map(|cfg| scan_segments(&cfg.output_dir))
            .unwrap_or_default();
        PipelineSnapshot {
            channel_id,
            running,
            pid,
            config,
            playlist_exists,
            segments,
            started_ms,
            encoder,
            hardware,
            vendor,
        }
    }

    /// Snapshot of every configured/running channel pipeline.
    pub fn list_json(&self, configured: &[(u32, MediaPipelineConfig)]) -> Value {
        let mut pipelines: Vec<Value> = Vec::new();
        let mut seen: Vec<u32> = Vec::new();
        for (channel_id, cfg) in configured {
            pipelines.push(self.snapshot(*channel_id, Some(cfg)).to_json());
            seen.push(*channel_id);
        }
        let live_ids: Vec<u32> = self.lock().keys().copied().collect();
        for id in live_ids {
            if !seen.contains(&id) {
                pipelines.push(self.snapshot(id, None).to_json());
            }
        }
        pipelines.sort_by_key(|value| value["channel_id"].as_u64().unwrap_or(0));
        json!({ "pipelines": pipelines })
    }
}

impl Drop for MediaPipelines {
    fn drop(&mut self) {
        // Only the last clone owns the Arc; `Arc::strong_count` is 1 here when
        // the table is going away, so terminate every tracked child.
        if Arc::strong_count(&self.inner) != 1 {
            return;
        }
        if let Some(mutex) = Arc::get_mut(&mut self.inner) {
            let map = mutex.get_mut().unwrap_or_else(|poisoned| poisoned.into_inner());
            for (_, mut proc) in map.drain() {
                proc.terminate();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn temp_dir(tag: &str) -> PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "ocstream-media-{tag}-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn wait_for<F: FnMut() -> bool>(mut probe: F, timeout: Duration) -> bool {
        let start = Instant::now();
        loop {
            if probe() {
                return true;
            }
            if start.elapsed() >= timeout {
                return false;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    fn pid_alive(pid: u32) -> bool {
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

    #[test]
    fn config_validation_and_ffmpeg_args() {
        let cfg = MediaPipelineConfig::new(7, "lavfi:testsrc2=size=320x180:rate=25", "out")
            .with_segment_secs(1);
        assert!(cfg.validate().is_ok());
        let args: Vec<String> = cfg
            .ffmpeg_args()
            .into_iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        let joined = args.join(" ");
        assert!(joined.contains("-f lavfi -i testsrc2=size=320x180:rate=25"), "{joined}");
        assert!(joined.contains("-hls_time 1"), "{joined}");
        assert!(joined.contains("delete_segments+omit_endlist"), "{joined}");
        assert!(args.last().unwrap().replace('\\', "/").ends_with("out/index.m3u8"));
        assert!(joined.contains("out/seg%06d.ts") || joined.contains("out\\seg%06d.ts"), "{joined}");

        assert!(MediaPipelineConfig::new(1, "  ", "out").validate().is_err());
        assert!(MediaPipelineConfig::new(1, "lavfi:x", "out").with_segment_secs(0).validate().is_err());
        assert!(MediaPipelineConfig::new(1, "lavfi:x", "out").with_segment_secs(61).validate().is_err());
        assert!(MediaPipelineConfig::new(1, "lavfi:x", "out").with_list_size(0).validate().is_err());
    }

    #[test]
    fn lavfi_pipeline_writes_live_playlist_and_stops() {
        let dir = temp_dir("lavfi");
        let out = dir.join("channel-1");
        let pipelines = MediaPipelines::new();
        let cfg = MediaPipelineConfig::new(
            1,
            "lavfi:testsrc2=size=160x90:rate=25",
            &out,
        )
        .with_segment_secs(1);
        let snap = pipelines.start(&cfg).expect("ffmpeg available and spawns");
        assert!(snap.running);
        let pid = snap.pid.expect("pid");
        assert!(pipelines.is_running(1));
        assert!(pid_alive(pid));
        let playlist = out.join("index.m3u8");
        assert!(
            wait_for(
                || {
                    playlist.is_file()
                        && std::fs::read_to_string(&playlist)
                            .map(|text| text.contains("#EXTINF") && text.contains("seg"))
                            .unwrap_or(false)
                },
                Duration::from_secs(25)
            ),
            "index.m3u8 with segments did not appear"
        );
        let segs = scan_segments(&out);
        assert!(!segs.is_empty(), "segments: {segs:?}");
        assert!(std::fs::metadata(out.join(&segs[0])).unwrap().len() > 0);
        let status = pipelines.snapshot(1, None);
        assert!(status.running);
        assert!(status.playlist_exists);
        assert!(!status.segments.is_empty());

        assert!(pipelines.stop(1));
        assert!(!pipelines.is_running(1));
        assert!(!pid_alive(pid), "ffmpeg child must be terminated");
        assert!(!pipelines.stop(1));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn looped_generated_ts_file_is_segmented_live() {
        let dir = temp_dir("loop");
        let src = dir.join("src.ts");
        let status = Command::new(ffmpeg_bin())
            .args([
                "-hide_banner", "-loglevel", "error", "-y",
                "-f", "lavfi", "-i", "testsrc2=size=160x90:rate=25:duration=2",
                "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000:duration=2",
                "-c:v", "mpeg2video", "-c:a", "mp2", "-f", "mpegts",
            ])
            .arg(&src)
            .status()
            .expect("ffmpeg available");
        assert!(status.success());
        let out = dir.join("channel-2");
        let pipelines = MediaPipelines::new();
        let cfg = MediaPipelineConfig::new(2, src.to_string_lossy(), &out).with_segment_secs(1);
        let snap = pipelines.start(&cfg).unwrap();
        let pid = snap.pid.unwrap();
        let playlist = out.join("index.m3u8");
        assert!(
            wait_for(
                || playlist.is_file() && !scan_segments(&out).is_empty(),
                Duration::from_secs(25)
            ),
            "looped TS source did not produce playlist/segments"
        );
        // Looping source keeps producing segments past the original 2 s clip.
        let first = scan_segments(&out);
        assert!(wait_for(
            || {
                let now = std::fs::read_to_string(&playlist).unwrap_or_default();
                now.matches("#EXTINF").count() >= 2 || scan_segments(&out).len() > first.len()
            },
            Duration::from_secs(15)
        ));
        pipelines.stop_all();
        assert!(!pid_alive(pid));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn forced_gpu_pipeline_encodes_and_missing_vendor_errors() {
        let dir = temp_dir("gpu");
        let opts = crate::hwaccel::EncodeOptions {
            codec: Some("h264".into()),
            prefer: "amd".into(),
            encoder: None,
            device: None,
            force_gpu: true,
            threads: 2,
            filter_threads: 1,
            bitrate: Some("1M".into()),
            low_priority: true,
        };
        if crate::hwaccel::resolve_encoder("h264", &opts).is_ok() {
            let out = dir.join("amd");
            let cfg = MediaPipelineConfig::new(1, "lavfi:testsrc2=size=320x180:rate=25", &out)
                .with_segment_secs(1)
                .with_encode(opts);
            let pipelines = MediaPipelines::new();
            let snap = pipelines.start(&cfg).expect("forced AMD HLS pipeline starts");
            assert_eq!(snap.encoder.as_deref(), Some("h264_amf"));
            assert_eq!(snap.hardware, Some(true));
            assert_eq!(snap.vendor.as_deref(), Some("amd"));
            let playlist = out.join("index.m3u8");
            assert!(
                wait_for(
                    || playlist.is_file() && !scan_segments(&out).is_empty(),
                    Duration::from_secs(25)
                ),
                "forced GPU pipeline did not emit playlist/segments"
            );
            pipelines.stop_all();
            assert!(!pipelines.is_running(1));
        }
        let bad = MediaPipelineConfig::new(2, "lavfi:testsrc2=size=320x180:rate=25", dir.join("nv"))
            .with_segment_secs(1)
            .with_encode(crate::hwaccel::EncodeOptions {
                codec: Some("h264".into()),
                prefer: "nvidia".into(),
                force_gpu: true,
                ..Default::default()
            });
        let pipes = MediaPipelines::new();
        assert!(pipes.start(&bad).is_err(), "forced missing vendor must error");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
