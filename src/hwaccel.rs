//! Hardware-accelerated encode selection, capability reporting and capacity guard.
//!
//! Detection combines `ffmpeg -encoders` with an active one-frame probe so
//! compiled-in but unusable backends (for example `h264_nvenc` without an NVIDIA
//! driver) are not selected. `prefer` accepts a vendor or a comma-separated
//! vendor order (`auto`, `nvidia`, `amd`, `intel`, `microsoft`, `vaapi`, `cpu`),
//! `encoder` pins an explicit encoder and `device` selects an NVENC GPU index.
//! `force_gpu` makes hardware mandatory and fails instead of silently using CPU.
//!
//! Capacity guard: before an encode starts, the requested encoder/threads are
//! checked against system CPU load, free memory, optional NVIDIA GPU utilization
//! (`nvidia-smi`), total job slots, per-encoder session slots and the CPU thread
//! budget derived from `max_cpu_percent`. Requests wait up to the configured
//! queue timeout and then fail with a `capacity:` error instead of overloading
//! the machine. Defaults: CPU limit 70%, GPU limit 85%, free memory headroom
//! 512 MB, total jobs `clamp(cpus/4, 1, 4)`, per-hardware-encoder jobs 2.

use std::collections::HashMap;
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

pub const CODECS: [&str; 3] = ["h264", "hevc", "av1"];

pub fn ffmpeg_bin() -> String {
    for key in ["OPENSIGHT_FFMPEG", "OC_FFMPEG_BIN", "FFMPEG_BIN"] {
        if let Ok(v) = std::env::var(key) {
            if !v.trim().is_empty() {
                return v;
            }
        }
    }
    "ffmpeg".to_string()
}

fn run_ffmpeg(args: &[&str]) -> (bool, String) {
    let mut cmd = Command::new(ffmpeg_bin());
    cmd.args(args).stdin(Stdio::null());
    match cmd.output() {
        Ok(out) => (out.status.success(), String::from_utf8_lossy(&out.stderr).into_owned()),
        Err(e) => (false, e.to_string()),
    }
}

pub fn encoder_candidates(codec: &str) -> Vec<&'static str> {
    match codec {
        "h264" => vec!["h264_nvenc", "h264_amf", "h264_qsv", "h264_vaapi", "h264_mf"],
        "hevc" => vec!["hevc_nvenc", "hevc_amf", "hevc_qsv", "hevc_vaapi", "hevc_mf"],
        "av1" => vec!["av1_nvenc", "av1_amf", "av1_qsv", "av1_vaapi"],
        _ => Vec::new(),
    }
}

pub fn encoder_vendor(enc: &str) -> &'static str {
    if enc.ends_with("_nvenc") {
        "nvidia"
    } else if enc.ends_with("_amf") {
        "amd"
    } else if enc.ends_with("_qsv") {
        "intel"
    } else if enc.ends_with("_mf") {
        "microsoft"
    } else if enc.ends_with("_vaapi") {
        "vaapi"
    } else {
        "cpu"
    }
}

pub fn is_hardware_encoder(enc: &str) -> bool {
    let v = encoder_vendor(enc);
    !matches!(v, "cpu")
}

pub fn cpu_encoder(codec: &str) -> &'static str {
    match codec {
        "h264" => "libx264",
        "hevc" => "libx265",
        "av1" => "libsvtav1",
        _ => "libx264",
    }
}

fn parse_encoders() -> Vec<String> {
    let out = Command::new(ffmpeg_bin()).args(["-hide_banner", "-encoders"]).output();
    let Ok(out) = out else { return Vec::new() };
    if !out.status.success() {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut names = Vec::new();
    for line in text.lines() {
        let t = line.trim_start();
        let b = t.as_bytes();
        if b.len() > 8 && matches!(b[0], b'V' | b'A' | b'S') {
            if let Some(name) = t[7..].trim_start().split_whitespace().next() {
                names.push(name.to_string());
            }
        }
    }
    names
}

fn probe_cache() -> &'static Mutex<HashMap<String, bool>> {
    static CACHE: OnceLock<Mutex<HashMap<String, bool>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Actively test a hardware encoder with a tiny 320x180 testsrc2 encode.
pub fn probe_encoder(name: &str) -> bool {
    if let Some(v) = probe_cache().lock().unwrap_or_else(|e| e.into_inner()).get(name).copied() {
        return v;
    }
    let (ok, _) = run_ffmpeg(&[
        "-hide_banner", "-loglevel", "error", "-nostdin",
        "-f", "lavfi", "-i", "testsrc2=size=320x180:rate=25:duration=0.2",
        "-c:v", name, "-f", "null", "-",
    ]);
    probe_cache().lock().unwrap_or_else(|e| e.into_inner()).insert(name.to_string(), ok);
    ok
}

pub fn default_threads() -> u32 {
    if let Ok(v) = std::env::var("OC_ENCODE_THREADS") {
        if let Ok(n) = v.trim().parse::<u32>() {
            if n >= 1 {
                return n;
            }
        }
    }
    let cpus = logical_cpus();
    (cpus / 2).clamp(1, 4)
}

pub fn logical_cpus() -> u32 {
    std::thread::available_parallelism().map(|n| n.get() as u32).unwrap_or(4).max(1)
}

pub fn default_filter_threads() -> u32 {
    std::env::var("OC_FILTER_THREADS").ok().and_then(|v| v.trim().parse::<u32>().ok()).filter(|n| *n >= 1).unwrap_or(1)
}

pub fn low_priority_default() -> bool {
    match std::env::var("OC_ENCODE_LOW_PRIORITY") {
        Ok(v) => !matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "false" | "off" | "no"),
        Err(_) => true,
    }
}

fn env_u32(name: &str) -> Option<u32> {
    std::env::var(name).ok().and_then(|v| v.trim().parse::<u32>().ok()).filter(|v| *v >= 1)
}

fn env_u64(name: &str) -> Option<u64> {
    std::env::var(name).ok().and_then(|v| v.trim().parse::<u64>().ok())
}

fn env_f32(name: &str) -> Option<f32> {
    std::env::var(name).ok().and_then(|v| v.trim().parse::<f32>().ok()).filter(|v| v.is_finite() && *v > 0.0)
}

fn valid_prefer_token(t: &str) -> bool {
    matches!(t, "auto" | "nvidia" | "amd" | "intel" | "microsoft" | "vaapi" | "cpu")
}

fn normalize_prefer(raw: &str) -> Result<String, String> {
    let mut tokens: Vec<String> = Vec::new();
    for part in raw.split(',') {
        let t = part.trim().to_ascii_lowercase();
        if t.is_empty() {
            continue;
        }
        if !valid_prefer_token(&t) {
            return Err("prefer must be auto, nvidia, amd, intel, microsoft, vaapi or cpu (comma-separated order allowed)".into());
        }
        if !tokens.contains(&t) {
            tokens.push(t);
        }
    }
    if tokens.is_empty() {
        return Err("prefer must not be empty".into());
    }
    Ok(tokens.join(","))
}

fn valid_encoder_name(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn valid_device(s: &str) -> bool {
    !s.is_empty() && s.len() <= 32 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == ':' || c == '/' || c == '\\')
}

/// Parameters supplied on an encode request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncodeOptions {
    /// None keeps the legacy software encode where the caller supports it.
    pub codec: Option<String>,
    /// Vendor preference or comma-separated vendor order.
    pub prefer: String,
    /// Explicit encoder override (`h264_amf`, `h264_nvenc`, `libx264`, ...).
    pub encoder: Option<String>,
    /// Optional encoder device selector (NVENC `-gpu <index>`).
    pub device: Option<String>,
    pub force_gpu: bool,
    pub threads: u32,
    pub filter_threads: u32,
    pub bitrate: Option<String>,
    pub low_priority: bool,
}

impl Default for EncodeOptions {
    fn default() -> Self {
        Self {
            codec: None,
            prefer: "auto".into(),
            encoder: None,
            device: None,
            force_gpu: false,
            threads: default_threads(),
            filter_threads: default_filter_threads(),
            bitrate: None,
            low_priority: low_priority_default(),
        }
    }
}

impl EncodeOptions {
    pub fn from_json(o: &serde_json::Map<String, Value>) -> Result<Self, String> {
        let mut opts = Self::default();
        if let Some(v) = o.get("codec") {
            match v {
                Value::Null => {}
                Value::String(s) if s.eq_ignore_ascii_case("mpeg2") || s.eq_ignore_ascii_case("mpeg2video") || s.eq_ignore_ascii_case("copy") => {
                    opts.codec = None;
                }
                Value::String(s) if CODECS.contains(&s.to_ascii_lowercase().as_str()) => {
                    opts.codec = Some(s.to_ascii_lowercase());
                }
                _ => return Err("codec must be mpeg2, copy, h264, hevc or av1".into()),
            }
        }
        if let Some(v) = o.get("prefer") {
            let raw = match v {
                Value::String(s) => s.clone(),
                Value::Array(items) => {
                    let mut parts = Vec::new();
                    for item in items {
                        let s = item.as_str().ok_or("prefer array must contain strings")?;
                        parts.push(s.to_string());
                    }
                    parts.join(",")
                }
                _ => return Err("prefer must be a string or array of strings".into()),
            };
            opts.prefer = normalize_prefer(&raw)?;
        }
        if let Some(v) = o.get("encoder") {
            match v {
                Value::Null => opts.encoder = None,
                Value::String(s) => {
                    let s = s.trim();
                    if !s.is_empty() {
                        if !valid_encoder_name(s) {
                            return Err("encoder contains invalid characters".into());
                        }
                        opts.encoder = Some(s.to_string());
                    }
                }
                _ => return Err("encoder must be a string".into()),
            }
        }
        if let Some(v) = o.get("device").or_else(|| o.get("gpu")) {
            match v {
                Value::Null => opts.device = None,
                Value::String(s) => {
                    let s = s.trim();
                    if !s.is_empty() {
                        if !valid_device(s) {
                            return Err("device contains invalid characters".into());
                        }
                        opts.device = Some(s.to_string());
                    }
                }
                Value::Number(n) => {
                    opts.device = Some(n.to_string());
                }
                _ => return Err("device must be a string or integer".into()),
            }
        }
        if let Some(v) = o.get("force_gpu") {
            opts.force_gpu = v.as_bool().ok_or("force_gpu must be a boolean")?;
        }
        for (key, slot) in [("threads", &mut opts.threads), ("filter_threads", &mut opts.filter_threads)] {
            if let Some(v) = o.get(key) {
                let n = v.as_u64().filter(|n| (1..=256).contains(n)).ok_or_else(|| format!("{key} must be 1..=256"))?;
                *slot = n as u32;
            }
        }
        if let Some(v) = o.get("bitrate") {
            opts.bitrate = Some(v.as_str().ok_or("bitrate must be a string")?.to_string());
        }
        if let Some(v) = o.get("low_priority") {
            opts.low_priority = v.as_bool().ok_or("low_priority must be a boolean")?;
        }
        Ok(opts)
    }

    /// Global ffmpeg args placed before `-i`.
    pub fn global_args(&self) -> Vec<String> {
        vec![
            "-threads".into(),
            self.threads.max(1).to_string(),
            "-filter_threads".into(),
            self.filter_threads.max(1).to_string(),
        ]
    }

    /// Encoder-specific output args for the selected encoder (device selector).
    pub fn encoder_args(&self, encoder: &str) -> Result<Vec<String>, String> {
        let Some(device) = &self.device else {
            return Ok(Vec::new());
        };
        if encoder.ends_with("_nvenc") {
            Ok(vec!["-gpu".into(), device.clone()])
        } else {
            Err(format!(
                "device selection ('{device}') is not supported by encoder '{encoder}' (only NVENC encoders accept -gpu)"
            ))
        }
    }

    pub fn to_json(&self) -> Value {
        json!({
            "codec": self.codec,
            "prefer": self.prefer,
            "encoder": self.encoder,
            "device": self.device,
            "force_gpu": self.force_gpu,
            "threads": self.threads,
            "filter_threads": self.filter_threads,
            "bitrate": self.bitrate,
            "low_priority": self.low_priority,
        })
    }
}

/// Effective codec requested by `opts`: explicit `codec`, else inferred from
/// `encoder`/vendor/GPU policy fields, else `None` for the legacy software path.
pub fn requested_codec(opts: &EncodeOptions) -> Option<String> {
    if let Some(codec) = &opts.codec {
        return Some(codec.clone());
    }
    if let Some(enc) = &opts.encoder {
        let el = enc.to_ascii_lowercase();
        if el == "copy" || el == "mpeg2video" || el == "mpeg2" {
            return None;
        }
        if el.contains("265") || el.contains("hevc") {
            return Some("hevc".into());
        }
        if el.contains("av1") {
            return Some("av1".into());
        }
        return Some("h264".into());
    }
    if opts.force_gpu || opts.device.is_some() || opts.prefer != "auto" {
        return Some("h264".into());
    }
    None
}

fn select_explicit_encoder(codec: &str, name: &str) -> Result<Option<(String, bool, String)>, String> {
    let n = name.trim();
    if !valid_encoder_name(n) {
        return Err("encoder contains invalid characters".into());
    }
    if n == "copy" || n.starts_with("lib") {
        let expected = cpu_encoder(codec);
        if n != "copy" && n != expected {
            return Err(format!("encoder '{n}' does not match codec '{codec}' (expected {expected})"));
        }
        return Ok(Some((n.to_string(), false, "cpu".into())));
    }
    let vendor = encoder_vendor(n);
    if vendor == "cpu" {
        return Err(format!("unknown encoder '{n}'"));
    }
    let listed = parse_encoders();
    if listed.iter().any(|l| l == n) && probe_encoder(n) {
        return Ok(Some((n.to_string(), true, vendor.to_string())));
    }
    Ok(None)
}

/// Resolve the encoder for `codec` under `opts`, actively probing hardware as needed.
/// Returns `(encoder, hardware, vendor)`; errors when `force_gpu` is set and no
/// usable hardware encoder matches (or when an explicit/device choice is invalid).
pub fn resolve_encoder(codec: &str, opts: &EncodeOptions) -> Result<(String, bool, String), String> {
    if !CODECS.contains(&codec) {
        return Err(format!("unsupported codec '{codec}'"));
    }
    if opts.force_gpu && opts.prefer.split(',').any(|t| t.trim() == "cpu") && opts.prefer.split(',').next().map(|t| t.trim()) == Some("cpu") {
        return Err("force_gpu is set but prefer is cpu".into());
    }
    if let Some(explicit) = &opts.encoder {
        if let Some(choice) = select_explicit_encoder(codec, explicit)? {
            if choice.1 && opts.device.is_some() && !choice.0.ends_with("_nvenc") {
                return Err(format!(
                    "device selection is not supported by encoder '{}' (only NVENC encoders accept -gpu)",
                    choice.0
                ));
            }
            if !choice.1 && opts.device.is_some() {
                return Err("device selection requires a hardware NVENC encoder".into());
            }
            if !choice.1 && opts.force_gpu {
                return Err(format!("force_gpu is set but explicit encoder '{}' is CPU", choice.0));
            }
            return Ok(choice);
        }
        if opts.force_gpu {
            return Err(format!("forced encoder '{explicit}' is not usable for {codec} on this machine"));
        }
        // Explicit encoder unavailable and GPU not forced: fall through to the
        // normal preference/cpu fallback chain.
    }
    let tokens: Vec<&str> = opts.prefer.split(',').map(str::trim).filter(|t| !t.is_empty()).collect();
    let listed = parse_encoders();
    let mut order: Vec<&'static str> = Vec::new();
    for token in &tokens {
        if *token == "auto" {
            for c in encoder_candidates(codec) {
                if !order.contains(&c) {
                    order.push(c);
                }
            }
        } else if *token != "cpu" {
            for c in encoder_candidates(codec) {
                if encoder_vendor(c) == *token && !order.contains(&c) {
                    order.push(c);
                }
            }
        }
    }
    let mut chosen: Option<(String, bool, String)> = None;
    for cand in order {
        if !listed.iter().any(|l| l == cand) {
            continue;
        }
        if !probe_encoder(cand) {
            continue;
        }
        chosen = Some((cand.to_string(), true, encoder_vendor(cand).to_string()));
        break;
    }
    if let Some((enc, hw, vendor)) = chosen {
        if opts.device.is_some() && !enc.ends_with("_nvenc") {
            return Err(format!(
                "device selection is not supported by encoder '{enc}' (only NVENC encoders accept -gpu)"
            ));
        }
        return Ok((enc, hw, vendor));
    }
    if opts.force_gpu {
        return Err(format!("forced GPU encode unavailable for {codec} (prefer {})", opts.prefer));
    }
    if opts.device.is_some() {
        return Err("device selection requires a hardware NVENC encoder".into());
    }
    Ok((cpu_encoder(codec).into(), false, "cpu".into()))
}

/// Apply below-normal priority to a child command on Windows.
pub fn apply_low_priority(cmd: &mut Command, low_priority: bool) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;
        cmd.creation_flags(CREATE_NO_WINDOW | if low_priority { BELOW_NORMAL_PRIORITY_CLASS } else { 0 });
    }
    #[cfg(not(windows))]
    let _ = (cmd, low_priority);
}

// ---------------------------------------------------------------------------
// System metrics
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct SystemResources {
    pub logical_cpus: u32,
    pub cpu_load_percent: f32,
    pub memory_total_mb: u64,
    pub memory_available_mb: u64,
    pub memory_load_percent: f32,
}

#[derive(Debug, Clone)]
pub struct GpuMetric {
    pub name: String,
    pub utilization_percent: Option<f32>,
    pub memory_used_mb: Option<u64>,
    pub memory_total_mb: Option<u64>,
}

#[cfg(windows)]
mod win_metrics {
    use super::GpuMetric;
    use std::sync::{Mutex, OnceLock};
    use std::time::Duration;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct FileTime {
        low: u32,
        high: u32,
    }

    #[repr(C)]
    struct MemoryStatusEx {
        dw_length: u32,
        dw_memory_load: u32,
        ull_total_phys: u64,
        ull_avail_phys: u64,
        ull_total_page_file: u64,
        ull_avail_page_file: u64,
        ull_total_virtual: u64,
        ull_avail_virtual: u64,
        ull_avail_extended_virtual: u64,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GlobalMemoryStatusEx(lpBuffer: *mut MemoryStatusEx) -> i32;
        fn GetSystemTimes(lpIdleTime: *mut FileTime, lpKernelTime: *mut FileTime, lpUserTime: *mut FileTime) -> i32;
    }

    fn ft(v: FileTime) -> u64 {
        ((v.high as u64) << 32) | (v.low as u64)
    }

    fn sample_times() -> Option<(u64, u64, u64)> {
        let (mut idle, mut kernel, mut user) = (FileTime::default(), FileTime::default(), FileTime::default());
        let ok = unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) };
        if ok == 0 {
            None
        } else {
            Some((ft(idle), ft(kernel), ft(user)))
        }
    }

    fn percent(prev: (u64, u64, u64), cur: (u64, u64, u64)) -> f32 {
        let d_idle = cur.0.saturating_sub(prev.0);
        let d_kernel = cur.1.saturating_sub(prev.1);
        let d_user = cur.2.saturating_sub(prev.2);
        let total = d_kernel.saturating_add(d_user);
        if total == 0 {
            return 0.0;
        }
        let busy = total.saturating_sub(d_idle);
        ((busy as f64 / total as f64) * 100.0).clamp(0.0, 100.0) as f32
    }

    static LAST_CPU: OnceLock<Mutex<Option<(u64, u64, u64)>>> = OnceLock::new();

    pub fn cpu_load_percent() -> f32 {
        let lock = LAST_CPU.get_or_init(|| Mutex::new(None));
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        let Some(now) = sample_times() else { return 0.0 };
        if let Some(prev) = *guard {
            *guard = Some(now);
            return percent(prev, now);
        }
        *guard = Some(now);
        drop(guard);
        std::thread::sleep(Duration::from_millis(50));
        let Some(end) = sample_times() else { return 0.0 };
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        *guard = Some(end);
        percent(now, end)
    }

    pub fn memory() -> Option<(u64, u64, f32)> {
        let mut m = MemoryStatusEx {
            dw_length: std::mem::size_of::<MemoryStatusEx>() as u32,
            dw_memory_load: 0,
            ull_total_phys: 0,
            ull_avail_phys: 0,
            ull_total_page_file: 0,
            ull_avail_page_file: 0,
            ull_total_virtual: 0,
            ull_avail_virtual: 0,
            ull_avail_extended_virtual: 0,
        };
        let ok = unsafe { GlobalMemoryStatusEx(&mut m) };
        if ok == 0 {
            return None;
        }
        Some((
            m.ull_total_phys / 1_048_576,
            m.ull_avail_phys / 1_048_576,
            m.dw_memory_load as f32,
        ))
    }

    pub fn detect_gpus() -> Vec<GpuMetric> {
        let mut cmd = std::process::Command::new("nvidia-smi");
        cmd.args(["--query-gpu=name,utilization.gpu,memory.used,memory.total", "--format=csv,noheader,nounits"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let Ok(out) = cmd.output() else { return Vec::new() };
        if !out.status.success() {
            return Vec::new();
        }
        let mut gpus = Vec::new();
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            let parts: Vec<&str> = line.split(',').map(str::trim).collect();
            if parts.len() < 4 {
                continue;
            }
            gpus.push(GpuMetric {
                name: parts[0].to_string(),
                utilization_percent: parts[1].parse::<f32>().ok(),
                memory_used_mb: parts[2].parse::<u64>().ok(),
                memory_total_mb: parts[3].parse::<u64>().ok(),
            });
        }
        gpus
    }
}

#[cfg(not(windows))]
mod win_metrics {
    use super::GpuMetric;

    pub fn cpu_load_percent() -> f32 {
        // Linux /proc/stat delta sample when available.
        fn sample() -> Option<(u64, u64)> {
            let text = std::fs::read_to_string("/proc/stat").ok()?;
            let line = text.lines().next()?;
            let vals: Vec<u64> = line
                .split_whitespace()
                .skip(1)
                .filter_map(|v| v.parse::<u64>().ok())
                .collect();
            if vals.len() < 4 {
                return None;
            }
            let idle = vals[3] + vals.get(4).copied().unwrap_or(0);
            let total: u64 = vals.iter().take(8).sum();
            Some((idle, total))
        }
        let Some(a) = sample() else { return 0.0 };
        std::thread::sleep(std::time::Duration::from_millis(50));
        let Some(b) = sample() else { return 0.0 };
        let dt = b.1.saturating_sub(a.1);
        if dt == 0 {
            return 0.0;
        }
        (((dt.saturating_sub(b.0.saturating_sub(a.0))) as f64 / dt as f64) * 100.0).clamp(0.0, 100.0) as f32
    }

    pub fn memory() -> Option<(u64, u64, f32)> {
        let text = std::fs::read_to_string("/proc/meminfo").ok()?;
        let mut total_kb = 0u64;
        let mut avail_kb = 0u64;
        for line in text.lines() {
            let mut it = line.split_whitespace();
            let key = it.next().unwrap_or("");
            let val = it.next().and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
            if key == "MemTotal:" {
                total_kb = val;
            } else if key == "MemAvailable:" {
                avail_kb = val;
            }
        }
        if total_kb == 0 {
            return None;
        }
        let used_pct = ((total_kb.saturating_sub(avail_kb)) as f64 / total_kb as f64 * 100.0) as f32;
        Some((total_kb / 1024, avail_kb / 1024, used_pct))
    }

    pub fn detect_gpus() -> Vec<GpuMetric> {
        let out = std::process::Command::new("nvidia-smi")
            .args(["--query-gpu=name,utilization.gpu,memory.used,memory.total", "--format=csv,noheader,nounits"])
            .output();
        let Ok(out) = out else { return Vec::new() };
        if !out.status.success() {
            return Vec::new();
        }
        let mut gpus = Vec::new();
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            let parts: Vec<&str> = line.split(',').map(str::trim).collect();
            if parts.len() < 4 {
                continue;
            }
            gpus.push(GpuMetric {
                name: parts[0].to_string(),
                utilization_percent: parts[1].parse::<f32>().ok(),
                memory_used_mb: parts[2].parse::<u64>().ok(),
                memory_total_mb: parts[3].parse::<u64>().ok(),
            });
        }
        gpus
    }
}

fn gpu_cache() -> &'static Mutex<Option<(Instant, Vec<GpuMetric>)>> {
    static CACHE: OnceLock<Mutex<Option<(Instant, Vec<GpuMetric>)>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(None))
}

/// Optional GPU utilization snapshot (NVIDIA `nvidia-smi`, cached ~2 s).
pub fn detect_gpus() -> Vec<GpuMetric> {
    {
        let guard = gpu_cache().lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, gpus)) = &*guard {
            if at.elapsed() < Duration::from_secs(2) {
                return gpus.clone();
            }
        }
    }
    let gpus = win_metrics::detect_gpus();
    let mut guard = gpu_cache().lock().unwrap_or_else(|e| e.into_inner());
    *guard = Some((Instant::now(), gpus.clone()));
    gpus
}

/// Current CPU load / memory snapshot.
pub fn system_resources() -> SystemResources {
    let cpus = logical_cpus();
    let cpu_load_percent = win_metrics::cpu_load_percent();
    match win_metrics::memory() {
        Some((total, avail, load)) => SystemResources {
            logical_cpus: cpus,
            cpu_load_percent,
            memory_total_mb: total,
            memory_available_mb: avail,
            memory_load_percent: load,
        },
        None => SystemResources {
            logical_cpus: cpus,
            cpu_load_percent,
            memory_total_mb: 0,
            memory_available_mb: u64::MAX,
            memory_load_percent: 0.0,
        },
    }
}

// ---------------------------------------------------------------------------
// Capacity policy / tracker
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct CapacityPolicy {
    pub max_jobs: u32,
    pub max_jobs_per_encoder: u32,
    pub max_cpu_percent: f32,
    pub max_gpu_percent: f32,
    pub min_free_memory_mb: u64,
    pub queue_wait_ms: u64,
    pub logical_cpus: u32,
    pub thread_budget: u32,
}

pub fn capacity_policy() -> CapacityPolicy {
    let cpus = logical_cpus();
    let max_jobs = env_u32("OC_HWACCEL_MAX_JOBS").unwrap_or_else(|| (cpus / 4).clamp(1, 4));
    let max_jobs_per_encoder = env_u32("OC_HWACCEL_MAX_ENCODER_JOBS").unwrap_or(2);
    let max_cpu_percent = env_f32("OC_HWACCEL_MAX_CPU_PERCENT").unwrap_or(70.0).clamp(1.0, 100.0);
    let max_gpu_percent = env_f32("OC_HWACCEL_MAX_GPU_PERCENT").unwrap_or(85.0).clamp(1.0, 100.0);
    let min_free_memory_mb = env_u64("OC_HWACCEL_MIN_FREE_MEMORY_MB").unwrap_or(512);
    let queue_wait_ms = std::env::var("OC_HWACCEL_QUEUE_WAIT_MS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(30_000);
    let thread_budget = (((cpus as f32) * (max_cpu_percent / 100.0)).floor() as u32).max(1);
    CapacityPolicy {
        max_jobs,
        max_jobs_per_encoder,
        max_cpu_percent,
        max_gpu_percent,
        min_free_memory_mb,
        queue_wait_ms,
        logical_cpus: cpus,
        thread_budget,
    }
}

#[derive(Debug, Clone, Default)]
struct TrackerState {
    active: u32,
    active_threads: u32,
    by_encoder: HashMap<String, u32>,
}

fn tracker() -> &'static Mutex<TrackerState> {
    static TRACKER: OnceLock<Mutex<TrackerState>> = OnceLock::new();
    TRACKER.get_or_init(|| Mutex::new(TrackerState::default()))
}

/// RAII job permit; dropping it releases the capacity slot.
#[derive(Debug)]
pub struct JobPermit {
    encoder: String,
    threads: u32,
}

impl Drop for JobPermit {
    fn drop(&mut self) {
        let mut st = tracker().lock().unwrap_or_else(|e| e.into_inner());
        st.active = st.active.saturating_sub(1);
        st.active_threads = st.active_threads.saturating_sub(self.threads);
        if let Some(n) = st.by_encoder.get_mut(&self.encoder) {
            *n = n.saturating_sub(1);
            if *n == 0 {
                st.by_encoder.remove(&self.encoder);
            }
        }
    }
}

fn encoder_limit(policy: &CapacityPolicy, encoder: &str) -> u32 {
    if encoder.is_empty() || is_hardware_encoder(encoder) {
        policy.max_jobs_per_encoder.min(policy.max_jobs).max(1)
    } else {
        policy.max_jobs.max(1)
    }
}

fn capacity_reasons(
    encoder: Option<&str>,
    threads: u32,
    policy: &CapacityPolicy,
    st: &TrackerState,
    sys: &SystemResources,
    gpus: &[GpuMetric],
) -> Vec<String> {
    let mut reasons = Vec::new();
    if sys.cpu_load_percent > policy.max_cpu_percent {
        reasons.push(format!(
            "system CPU load {:.0}% exceeds limit {:.0}%",
            sys.cpu_load_percent, policy.max_cpu_percent
        ));
    }
    if sys.memory_total_mb > 0 && sys.memory_available_mb < policy.min_free_memory_mb {
        reasons.push(format!(
            "free memory {} MB below reserve {} MB",
            sys.memory_available_mb, policy.min_free_memory_mb
        ));
    }
    if encoder.map(is_hardware_encoder).unwrap_or(true) {
        for gpu in gpus {
            if let Some(util) = gpu.utilization_percent {
                if util > policy.max_gpu_percent {
                    reasons.push(format!(
                        "GPU '{}' utilization {:.0}% exceeds limit {:.0}%",
                        gpu.name, util, policy.max_gpu_percent
                    ));
                }
            }
        }
    }
    if st.active >= policy.max_jobs {
        reasons.push(format!("job slots busy {}/{}", st.active, policy.max_jobs));
    }
    if threads > policy.thread_budget {
        reasons.push(format!(
            "requested threads {} exceed CPU thread budget {} ({} CPUs at {:.0}%)",
            threads, policy.thread_budget, policy.logical_cpus, policy.max_cpu_percent
        ));
    } else if st.active_threads.saturating_add(threads) > policy.thread_budget {
        reasons.push(format!(
            "thread budget busy {}/{} (+{} requested)",
            st.active_threads, policy.thread_budget, threads
        ));
    }
    if let Some(enc) = encoder {
        if !enc.is_empty() {
            let limit = encoder_limit(policy, enc);
            let active = st.by_encoder.get(enc).copied().unwrap_or(0);
            if active >= limit {
                reasons.push(format!("encoder '{enc}' sessions busy {active}/{limit}"));
            }
        }
    }
    reasons
}

/// Acquire a capacity permit for `encoder` using `policy`, waiting up to
/// `wait_ms` (or `policy.queue_wait_ms` when `None`). Returns a `capacity: ...`
/// error when the machine stays over the configured limits.
pub fn acquire_job_with_policy(
    encoder: &str,
    threads: u32,
    wait_ms: Option<u64>,
    policy: &CapacityPolicy,
) -> Result<JobPermit, String> {
    let threads = threads.max(1);
    if threads > policy.thread_budget {
        return Err(format!(
            "capacity: requested threads {} exceed CPU thread budget {} ({} CPUs at {:.0}%)",
            threads, policy.thread_budget, policy.logical_cpus, policy.max_cpu_percent
        ));
    }
    let wait = wait_ms.unwrap_or(policy.queue_wait_ms);
    let start = Instant::now();
    loop {
        let sys = system_resources();
        let gpus = detect_gpus();
        {
            let mut st = tracker().lock().unwrap_or_else(|e| e.into_inner());
            let reasons = capacity_reasons(Some(encoder), threads, policy, &st, &sys, &gpus);
            if reasons.is_empty() {
                st.active += 1;
                st.active_threads += threads;
                *st.by_encoder.entry(encoder.to_string()).or_insert(0) += 1;
                return Ok(JobPermit { encoder: encoder.to_string(), threads });
            }
            let elapsed = start.elapsed().as_millis() as u64;
            if elapsed >= wait {
                return Err(format!(
                    "capacity: {} (active jobs {}/{}, threads {}/{}, encoder '{}' active {}/{})",
                    reasons.join("; "),
                    st.active,
                    policy.max_jobs,
                    st.active_threads,
                    policy.thread_budget,
                    encoder,
                    st.by_encoder.get(encoder).copied().unwrap_or(0),
                    encoder_limit(policy, encoder)
                ));
            }
            let remain = wait.saturating_sub(elapsed).min(100);
            drop(st);
            std::thread::sleep(Duration::from_millis(remain));
        }
    }
}

/// Acquire a permit with the default capacity policy.
pub fn acquire_job(encoder: &str, threads: u32, wait_ms: Option<u64>) -> Result<JobPermit, String> {
    acquire_job_with_policy(encoder, threads, wait_ms, &capacity_policy())
}

/// Legacy helper: bound active jobs by an explicit limit (used by older code/tests).
pub fn acquire_job_slot(limit: u32) -> JobPermit {
    let limit = limit.max(1);
    loop {
        let mut st = tracker().lock().unwrap_or_else(|e| e.into_inner());
        if st.active < limit {
            st.active += 1;
            st.active_threads += 1;
            *st.by_encoder.entry("__legacy".into()).or_insert(0) += 1;
            return JobPermit { encoder: "__legacy".into(), threads: 1 };
        }
        drop(st);
        std::thread::sleep(Duration::from_millis(20));
    }
}

pub fn max_jobs() -> u32 {
    capacity_policy().max_jobs
}

/// Current capacity snapshot (system load, active jobs, limits, GPU metrics).
pub fn capacity_json() -> Value {
    let policy = capacity_policy();
    let sys = system_resources();
    let gpus = detect_gpus();
    let st = tracker().lock().unwrap_or_else(|e| e.into_inner()).clone();
    let reasons = capacity_reasons(None, 0, &policy, &st, &sys, &gpus);
    let mut active_map = serde_json::Map::new();
    let mut ks: Vec<&String> = st.by_encoder.keys().collect();
    ks.sort();
    for k in ks {
        active_map.insert(k.clone(), json!(st.by_encoder[k]));
    }
    let gpu_json: Vec<Value> = gpus
        .iter()
        .map(|g| {
            json!({
                "name": g.name,
                "utilization_percent": g.utilization_percent,
                "memory_used_mb": g.memory_used_mb,
                "memory_total_mb": g.memory_total_mb,
            })
        })
        .collect();
    json!({
        "allowed": reasons.is_empty(),
        "reasons": reasons,
        "active_jobs": st.active,
        "max_jobs": policy.max_jobs,
        "active_threads": st.active_threads,
        "thread_budget": policy.thread_budget,
        "active_by_encoder": active_map,
        "max_jobs_per_encoder": policy.max_jobs_per_encoder,
        "policy": {
            "max_jobs": policy.max_jobs,
            "max_jobs_per_encoder": policy.max_jobs_per_encoder,
            "max_cpu_percent": policy.max_cpu_percent,
            "max_gpu_percent": policy.max_gpu_percent,
            "min_free_memory_mb": policy.min_free_memory_mb,
            "queue_wait_ms": policy.queue_wait_ms,
            "thread_budget": policy.thread_budget,
            "threads": default_threads(),
            "filter_threads": default_filter_threads(),
            "low_priority": low_priority_default(),
        },
        "system": {
            "logical_cpus": sys.logical_cpus,
            "cpu_load_percent": sys.cpu_load_percent,
            "memory_total_mb": sys.memory_total_mb,
            "memory_available_mb": if sys.memory_total_mb == 0 { Value::Null } else { json!(sys.memory_available_mb) },
            "memory_load_percent": sys.memory_load_percent,
        },
        "gpus": gpu_json,
        "gpu_metric_source": if gpus.is_empty() { Value::Null } else { json!("nvidia-smi") },
    })
}

/// Capability report for `GET /api/hwaccel`.
pub fn capabilities_json(probe: bool) -> Value {
    let listed = parse_encoders();
    let mut encoders = Vec::new();
    for codec in CODECS {
        for cand in encoder_candidates(codec) {
            if listed.iter().any(|l| l == cand) {
                let usable = if probe { Some(probe_encoder(cand)) } else {
                    // Resolve/selected probing below still caches usability; report
                    // cached/None without extra probes when probe=false.
                    probe_cache().lock().unwrap_or_else(|e| e.into_inner()).get(cand).copied()
                };
                encoders.push(json!({
                    "name": cand,
                    "codec": codec,
                    "vendor": encoder_vendor(cand),
                    "listed": true,
                    "usable": usable,
                    "device_selectable": cand.ends_with("_nvenc"),
                }));
            }
        }
    }
    let mut selected = serde_json::Map::new();
    let mut choices = serde_json::Map::new();
    for codec in CODECS {
        let opts = EncodeOptions { codec: Some((*codec).to_string()), ..Default::default() };
        let choice = resolve_encoder(codec, &opts).ok();
        if let Some((enc, hw, vendor)) = &choice {
            selected.insert((*codec).to_string(), json!({"encoder": enc, "hardware": hw, "vendor": vendor}));
        } else {
            selected.insert((*codec).to_string(), Value::Null);
        }
        // Include all encoders that are usable (from probe/cache) or resolve now.
        let mut hw_list: Vec<Value> = Vec::new();
        for cand in encoder_candidates(codec) {
            if !listed.iter().any(|l| l == cand) {
                continue;
            }
            let usable = if probe { probe_encoder(cand) } else {
                probe_cache().lock().unwrap_or_else(|e| e.into_inner()).get(cand).copied().unwrap_or_else(|| {
                    // If selection already probed this candidate, cache is warm.
                    false
                })
            };
            if usable {
                hw_list.push(json!({
                    "encoder": cand,
                    "vendor": encoder_vendor(cand),
                    "device_selectable": cand.ends_with("_nvenc"),
                }));
            }
        }
        choices.insert(
            (*codec).to_string(),
            json!({
                "cpu": cpu_encoder(codec),
                "hardware": hw_list,
                "default": selected.get(codec).cloned().unwrap_or(Value::Null),
            }),
        );
    }
    let capacity = capacity_json();
    json!({
        "probed": probe,
        "encoders": encoders,
        "choices": choices,
        "selected": selected,
        "capacity": capacity,
        "policy": {
            "threads": default_threads(),
            "filter_threads": default_filter_threads(),
            "low_priority": low_priority_default(),
            "max_jobs": capacity["policy"]["max_jobs"],
            "max_jobs_per_encoder": capacity["policy"]["max_jobs_per_encoder"],
            "max_cpu_percent": capacity["policy"]["max_cpu_percent"],
            "max_gpu_percent": capacity["policy"]["max_gpu_percent"],
            "min_free_memory_mb": capacity["policy"]["min_free_memory_mb"],
            "queue_wait_ms": capacity["policy"]["queue_wait_ms"],
            "thread_budget": capacity["policy"]["thread_budget"],
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_validation_and_global_args() {
        let o = EncodeOptions {
            codec: Some("h264".into()),
            prefer: "amd".into(),
            encoder: None,
            device: None,
            force_gpu: true,
            threads: 2,
            filter_threads: 1,
            bitrate: Some("2M".into()),
            low_priority: true,
        };
        assert_eq!(o.global_args(), vec!["-threads", "2", "-filter_threads", "1"]);
        let mut map = serde_json::Map::new();
        map.insert("codec".into(), json!("hevc"));
        map.insert("prefer".into(), json!(["nvidia", "amd", "cpu"]));
        map.insert("encoder".into(), json!("hevc_amf"));
        map.insert("device".into(), json!(1));
        map.insert("force_gpu".into(), json!(true));
        map.insert("threads".into(), json!(3));
        let parsed = EncodeOptions::from_json(&map).unwrap();
        assert_eq!(parsed.codec.as_deref(), Some("hevc"));
        assert_eq!(parsed.prefer, "nvidia,amd,cpu");
        assert_eq!(parsed.encoder.as_deref(), Some("hevc_amf"));
        assert_eq!(parsed.device.as_deref(), Some("1"));
        assert_eq!(parsed.threads, 3);
        assert!(parsed.force_gpu);
        assert!(parsed.encoder_args("h264_amf").is_err());
        assert_eq!(parsed.encoder_args("hevc_nvenc").unwrap(), vec!["-gpu", "1"]);
        map.insert("threads".into(), json!(0));
        assert!(EncodeOptions::from_json(&map).is_err());
        map.insert("threads".into(), json!(2));
        map.insert("prefer".into(), json!("bogus"));
        assert!(EncodeOptions::from_json(&map).is_err());
        map.insert("prefer".into(), json!("auto"));
        map.insert("encoder".into(), json!("bad encoder!"));
        assert!(EncodeOptions::from_json(&map).is_err());
    }

    #[test]
    fn cpu_preference_and_forced_gpu_behavior() {
        let mut opts = EncodeOptions {
            codec: Some("h264".into()),
            prefer: "cpu".into(),
            force_gpu: false,
            ..Default::default()
        };
        assert_eq!(resolve_encoder("h264", &opts).unwrap(), ("libx264".into(), false, "cpu".into()));
        opts.force_gpu = true;
        assert!(resolve_encoder("h264", &opts).is_err());
        assert!(resolve_encoder("vp9", &EncodeOptions::default()).is_err());
        // Explicit CPU encoder works, mismatched codec is rejected.
        let explicit = EncodeOptions { codec: Some("h264".into()), encoder: Some("libx264".into()), ..Default::default() };
        assert_eq!(resolve_encoder("h264", &explicit).unwrap().0, "libx264");
        let mismatch = EncodeOptions { codec: Some("h264".into()), encoder: Some("libx265".into()), ..Default::default() };
        assert!(resolve_encoder("h264", &mismatch).is_err());
    }

    #[test]
    fn capabilities_shape_includes_choices_and_capacity() {
        let v = capabilities_json(false);
        assert!(v["encoders"].is_array());
        assert!(v["choices"]["h264"]["cpu"] == "libx264");
        assert!(v["choices"]["h264"]["hardware"].is_array());
        assert!(v["capacity"]["policy"]["max_jobs"].as_u64().unwrap() >= 1);
        assert!(v["capacity"]["policy"]["max_cpu_percent"].as_f64().unwrap() > 0.0);
        assert!(v["capacity"]["system"]["logical_cpus"].as_u64().unwrap() >= 1);
        assert_eq!(v["policy"]["threads"].as_u64().unwrap(), default_threads() as u64);
    }

    #[test]
    fn capacity_guard_counts_and_bounds_concurrent_jobs() {
        let mut policy = capacity_policy();
        policy.max_jobs = 1000;
        policy.max_jobs_per_encoder = 1;
        policy.max_cpu_percent = 100.0;
        policy.max_gpu_percent = 100.0;
        policy.min_free_memory_mb = 0;
        policy.thread_budget = 100_000;
        policy.queue_wait_ms = 0;
        let enc = "__unit_test_nvenc";
        let before = tracker().lock().unwrap().by_encoder.get(enc).copied().unwrap_or(0);
        let permit = acquire_job_with_policy(enc, 1, None, &policy).expect("first slot");
        assert_eq!(tracker().lock().unwrap().by_encoder.get(enc).copied().unwrap_or(0), before + 1);
        let blocked = acquire_job_with_policy(enc, 1, Some(0), &policy);
        assert!(blocked.is_err(), "second concurrent job must be rejected");
        assert!(blocked.err().unwrap().starts_with("capacity:"));
        drop(permit);
        assert_eq!(tracker().lock().unwrap().by_encoder.get(enc).copied().unwrap_or(0), before);
        let again = acquire_job_with_policy(enc, 1, Some(0), &policy).expect("slot released");
        drop(again);

        // Deterministic policy reasons on synthetic tracker/system state.
        let mut st = TrackerState::default();
        st.active = 1;
        st.active_threads = 4;
        st.by_encoder.insert("h264_amf".into(), 2);
        let sys = SystemResources {
            logical_cpus: 8,
            cpu_load_percent: 10.0,
            memory_total_mb: 8192,
            memory_available_mb: 4096,
            memory_load_percent: 50.0,
        };
        let mut p = capacity_policy();
        p.max_jobs = 1;
        p.max_jobs_per_encoder = 2;
        p.max_cpu_percent = 70.0;
        p.min_free_memory_mb = 512;
        p.thread_budget = 4;
        let reasons = capacity_reasons(Some("h264_amf"), 2, &p, &st, &sys, &[]);
        let joined = reasons.join("; ");
        assert!(joined.contains("job slots busy"), "{joined}");
        assert!(joined.contains("thread budget busy"), "{joined}");
        assert!(joined.contains("encoder 'h264_amf' sessions busy"), "{joined}");
        let over = SystemResources { cpu_load_percent: 95.0, memory_available_mb: 100, ..sys.clone() };
        let mut p2 = p.clone();
        p2.max_jobs = 10;
        p2.thread_budget = 100;
        let reasons2 = capacity_reasons(Some("libx264"), 2, &p2, &TrackerState::default(), &over, &[]);
        let j2 = reasons2.join("; ");
        assert!(j2.contains("CPU load"), "{j2}");
        assert!(j2.contains("free memory"), "{j2}");
        // Thread budget is enforced explicitly.
        let mut tight = policy.clone();
        tight.thread_budget = 2;
        assert!(acquire_job_with_policy(enc, 8, Some(0), &tight).is_err());
    }
}
