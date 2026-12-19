//! Hardware-accelerated encode selection + resource guard for ingest workers.
//!
//! Detection combines `ffmpeg -encoders` with an active one-frame probe so
//! compiled-in but unusable backends (for example `h264_nvenc` without an NVIDIA
//! driver) are not selected. `prefer` chooses the vendor (`auto`, `nvidia`,
//! `amd`, `intel`, `microsoft`, `vaapi`, `cpu`); `force_gpu` makes hardware
//! mandatory and fails instead of silently falling back to CPU.
//!
//! Resource guard: worker threads are capped (default half the logical CPUs,
//! clamped 1..=4, overridable with `OC_ENCODE_THREADS`), filter threads default
//! to 1 (`OC_FILTER_THREADS`), and ffmpeg runs at Windows below-normal priority
//! unless `OC_ENCODE_LOW_PRIORITY=0`.

use std::collections::HashMap;
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};

use serde_json::{json, Value};

pub const CODECS: [&str; 3] = ["h264", "hevc", "av1"];

pub fn ffmpeg_bin() -> String {
    std::env::var("OC_FFMPEG_BIN").or_else(|_| std::env::var("FFMPEG_BIN")).unwrap_or_else(|_| "ffmpeg".to_string())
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

pub fn cpu_encoder(codec: &str) -> &'static str {
    match codec {
        "h264" => "libx264",
        "hevc" => "libx265",
        "av1" => "libsvtav1",
        _ => "libx264",
    }
}

fn parse_encoders() -> Vec<String> {
    let (ok, _err) = run_ffmpeg(&["-hide_banner", "-encoders"]);
    // NOTE: need stdout; rerun through Command to capture it.
    if !ok {
        return Vec::new();
    }
    let out = Command::new(ffmpeg_bin()).args(["-hide_banner", "-encoders"]).output();
    let Ok(out) = out else { return Vec::new() };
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
    let cpus = std::thread::available_parallelism().map(|n| n.get() as u32).unwrap_or(4);
    (cpus / 2).clamp(1, 4)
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

/// Parameters supplied on an ingest-worker start request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncodeOptions {
    /// None keeps the legacy MPEG-2/MP2 software encode.
    pub codec: Option<String>,
    pub prefer: String,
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
                Value::String(s) if s.eq_ignore_ascii_case("mpeg2") || s.eq_ignore_ascii_case("mpeg2video") => {
                    opts.codec = None;
                }
                Value::String(s) if s.eq_ignore_ascii_case("copy") => {
                    opts.codec = None;
                }
                Value::String(s) if CODECS.contains(&s.to_ascii_lowercase().as_str()) => {
                    opts.codec = Some(s.to_ascii_lowercase());
                }
                _ => return Err("codec must be mpeg2, copy, h264, hevc or av1".into()),
            }
        }
        if let Some(v) = o.get("prefer") {
            let s = v.as_str().ok_or("prefer must be a string")?.to_ascii_lowercase();
            if !matches!(s.as_str(), "auto" | "nvidia" | "amd" | "intel" | "microsoft" | "vaapi" | "cpu") {
                return Err("prefer must be auto, nvidia, amd, intel, microsoft, vaapi or cpu".into());
            }
            opts.prefer = s;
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

    pub fn to_json(&self) -> Value {
        json!({
            "codec": self.codec,
            "prefer": self.prefer,
            "force_gpu": self.force_gpu,
            "threads": self.threads,
            "filter_threads": self.filter_threads,
            "bitrate": self.bitrate,
            "low_priority": self.low_priority,
        })
    }
}

/// Resolve the encoder for `codec` under `opts`, probing hardware as needed.
pub fn resolve_encoder(codec: &str, opts: &EncodeOptions) -> Result<(String, bool, String), String> {
    if !CODECS.contains(&codec) {
        return Err(format!("unsupported codec '{codec}'"));
    }
    if opts.prefer == "cpu" {
        if opts.force_gpu {
            return Err("force_gpu is set but prefer is cpu".into());
        }
        return Ok((cpu_encoder(codec).into(), false, "cpu".into()));
    }
    let listed = parse_encoders();
    let mut candidates = Vec::new();
    if opts.prefer != "auto" {
        candidates.extend(encoder_candidates(codec).into_iter().filter(|c| encoder_vendor(c) == opts.prefer));
    }
    let rest: Vec<&'static str> = encoder_candidates(codec)
        .into_iter()
        .filter(|c| !candidates.contains(c))
        .collect();
    candidates.extend(rest);
    for cand in candidates {
        if !listed.iter().any(|l| l == cand) {
            continue;
        }
        if !probe_encoder(cand) {
            continue;
        }
        let vendor = encoder_vendor(cand);
        if opts.prefer != "auto" && vendor != opts.prefer {
            continue;
        }
        return Ok((cand.to_string(), true, vendor.to_string()));
    }
    if opts.force_gpu {
        return Err(format!("forced GPU encode unavailable for {codec} (prefer {})", opts.prefer));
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

/// Capability report for `GET /api/hwaccel`.
pub fn capabilities_json(probe: bool) -> Value {
    let listed = parse_encoders();
    let mut encoders = Vec::new();
    for codec in CODECS {
        for cand in encoder_candidates(codec) {
            if listed.iter().any(|l| l == cand) {
                let usable = if probe { Some(probe_encoder(cand)) } else { None };
                encoders.push(json!({"name": cand, "codec": codec, "vendor": encoder_vendor(cand), "listed": true, "usable": usable}));
            }
        }
    }
    let selected: Value = CODECS
        .iter()
        .map(|c| {
            let opts = EncodeOptions { codec: Some((*c).to_string()), force_gpu: false, ..Default::default() };
            let enc = resolve_encoder(c, &opts).map(|(name, hw, _)| json!({"encoder": name, "hardware": hw})).unwrap_or(Value::Null);
            ((*c).to_string(), enc)
        })
        .collect::<serde_json::Map<String, Value>>()
        .into();
    json!({
        "probed": probe,
        "encoders": encoders,
        "selected": selected,
        "policy": {
            "threads": default_threads(),
            "filter_threads": default_filter_threads(),
            "low_priority": low_priority_default(),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_validation_and_global_args() {
        let o = EncodeOptions { codec: Some("h264".into()), prefer: "amd".into(), force_gpu: true, threads: 2, filter_threads: 1, bitrate: Some("2M".into()), low_priority: true };
        assert_eq!(o.global_args(), vec!["-threads", "2", "-filter_threads", "1"]);
        let mut map = serde_json::Map::new();
        map.insert("codec".into(), json!("hevc"));
        map.insert("prefer".into(), json!("intel"));
        map.insert("force_gpu".into(), json!(true));
        map.insert("threads".into(), json!(3));
        let parsed = EncodeOptions::from_json(&map).unwrap();
        assert_eq!(parsed.codec.as_deref(), Some("hevc"));
        assert_eq!(parsed.prefer, "intel");
        assert_eq!(parsed.threads, 3);
        assert!(parsed.force_gpu);
        map.insert("threads".into(), json!(0));
        assert!(EncodeOptions::from_json(&map).is_err());
        map.insert("threads".into(), json!(2));
        map.insert("prefer".into(), json!("bogus"));
        assert!(EncodeOptions::from_json(&map).is_err());
    }

    #[test]
    fn cpu_preference_and_forced_gpu_behavior() {
        let mut opts = EncodeOptions { codec: Some("h264".into()), prefer: "cpu".into(), force_gpu: false, ..Default::default() };
        assert_eq!(resolve_encoder("h264", &opts).unwrap(), ("libx264".into(), false, "cpu".into()));
        opts.force_gpu = true;
        assert!(resolve_encoder("h264", &opts).is_err());
        // Unknown codec always errors.
        assert!(resolve_encoder("vp9", &EncodeOptions::default()).is_err());
    }

    #[test]
    fn capabilities_shape() {
        let v = capabilities_json(false);
        assert!(v["encoders"].is_array());
        assert!(v["policy"]["threads"].as_u64().unwrap() >= 1);
        assert_eq!(v["policy"]["filter_threads"].as_u64().unwrap(), default_filter_threads() as u64);
    }
}
