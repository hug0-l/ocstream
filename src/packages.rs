//! Output package model, store and materialization.
//!
//! Clean-room model of the streaming service output package vocabulary
//! (`the original vendor.Soa.Live.Vocabulary.PackageType`, LV-Q-05): eleven package
//! types with lowercase string forms (`hls`, `dash`, `rtmp`, `mp4`,
//! `youtubelive`, `facebooklive`, `transportstream`, `cmaf`, `periscope`,
//! `rtmpazure`, `mp3`) and evidence numeric values 1..=11.
//!
//! [`Package::materialize_in`] writes output files below
//! `<base>/<package id>/`:
//!
//! | Package type | With readable `source_file` (real ffmpeg) | Placeholder fallback |
//! |--------------|--------------------------------------------|----------------------|
//! | `hls` | VOD playlist + MPEG-TS segments (+ per-variant ladder + `master.m3u8`) | `index.m3u8` + 188-byte `seg000000.ts` |
//! | `dash` | real static MPD + template/timeline media segments | minimal static `manifest.mpd` |
//! | `mp4` | real `<name>.mp4` | `descriptor.json` |
//! | `transportstream` | real `<name>.ts` (MPEG-TS) | `descriptor.json` |
//! | `mp3` | real `<name>.mp3` audio (`libmp3lame`, fallback `libshine`/`mp3`) | `descriptor.json` |
//! | `cmaf` | fragmented MP4 HLS (`index.m3u8`, `init.mp4`, `seg*.m4s`) and DASH (`manifest.mpd`, `init-stream*.m4s`, `chunk-stream*.m4s`) | `descriptor.json` |
//! | `rtmp`, `youtubelive`, `facebooklive`, `periscope`, `rtmpazure` | never a fake media file: despatch through [`crate::live_publish`] instead | `descriptor.json` naming the live publish destination (no media produced) |
//!
//! Live/platform package types are publish destinations, not file packages.
//! When no publish `target` is configured their materialization emits an
//! explicit destination descriptor (`"media_produced": false`); when a target
//! is configured materialization refuses and points to the live publish API.

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

/// Directory (relative to the process working directory) holding materialized
/// package outputs: `data/packages/<id>/`.
pub const PACKAGE_DIR: &str = "data/packages";
/// Environment variable overriding [`PACKAGE_DIR`] (used by tests to keep
/// materialized files in a temporary directory).
pub const PACKAGE_DIR_ENV: &str = "OCSTREAM_PACKAGE_DIR";

/// Base directory for materialized packages: `OCSTREAM_PACKAGE_DIR` when set
/// and non-empty, otherwise `./data/packages`.
pub fn packages_dir() -> PathBuf {
    match std::env::var_os(PACKAGE_DIR_ENV) {
        Some(value) if !value.is_empty() => PathBuf::from(value),
        _ => PathBuf::from(PACKAGE_DIR),
    }
}

/// Placeholder byte written as the first byte of the HLS segment file
/// (MPEG-TS packet sync byte).
pub const TS_SYNC_BYTE: u8 = 0x47;
/// Size of one MPEG-TS packet in bytes.
pub const TS_PACKET_BYTES: usize = 188;

/// Output package type (lowercase string form per the evidence XML enum values).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PackageType {
    Hls,
    Dash,
    Rtmp,
    Mp4,
    YouTubeLive,
    FacebookLive,
    TransportStream,
    Cmaf,
    Periscope,
    RtmpAzure,
    Mp3,
}

impl PackageType {
    pub const ALL: [PackageType; 11] = [
        PackageType::Hls,
        PackageType::Dash,
        PackageType::Rtmp,
        PackageType::Mp4,
        PackageType::YouTubeLive,
        PackageType::FacebookLive,
        PackageType::TransportStream,
        PackageType::Cmaf,
        PackageType::Periscope,
        PackageType::RtmpAzure,
        PackageType::Mp3,
    ];

    /// Lowercase string form (`hls`, `dash`, ..., `mp3`).
    pub fn as_str(&self) -> &'static str {
        match self {
            PackageType::Hls => "hls",
            PackageType::Dash => "dash",
            PackageType::Rtmp => "rtmp",
            PackageType::Mp4 => "mp4",
            PackageType::YouTubeLive => "youtubelive",
            PackageType::FacebookLive => "facebooklive",
            PackageType::TransportStream => "transportstream",
            PackageType::Cmaf => "cmaf",
            PackageType::Periscope => "periscope",
            PackageType::RtmpAzure => "rtmpazure",
            PackageType::Mp3 => "mp3",
        }
    }

    /// Evidence numeric value (1..=11) of `PackageType`.
    pub fn numeric(&self) -> u8 {
        match self {
            PackageType::Hls => 1,
            PackageType::Dash => 2,
            PackageType::Rtmp => 3,
            PackageType::Mp4 => 4,
            PackageType::YouTubeLive => 5,
            PackageType::FacebookLive => 6,
            PackageType::TransportStream => 7,
            PackageType::Cmaf => 8,
            PackageType::Periscope => 9,
            PackageType::RtmpAzure => 10,
            PackageType::Mp3 => 11,
        }
    }

    /// Parse a package type string. Surrounding whitespace is ignored and
    /// matching is ASCII case-insensitive over the lowercase enum strings.
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "hls" => Some(PackageType::Hls),
            "dash" => Some(PackageType::Dash),
            "rtmp" => Some(PackageType::Rtmp),
            "mp4" => Some(PackageType::Mp4),
            "youtubelive" => Some(PackageType::YouTubeLive),
            "facebooklive" => Some(PackageType::FacebookLive),
            "transportstream" => Some(PackageType::TransportStream),
            "cmaf" => Some(PackageType::Cmaf),
            "periscope" => Some(PackageType::Periscope),
            "rtmpazure" => Some(PackageType::RtmpAzure),
            "mp3" => Some(PackageType::Mp3),
            _ => None,
        }
    }

    /// Map the evidence numeric value (1..=11) back to a package type.
    pub fn from_numeric(value: u8) -> Option<Self> {
        Self::ALL.iter().copied().find(|kind| kind.numeric() == value)
    }
}

impl fmt::Display for PackageType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PackageError {
    NotFound(u32),
    InvalidInput(String),
}

impl fmt::Display for PackageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PackageError::NotFound(id) => write!(f, "package {id} not found"),
            PackageError::InvalidInput(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for PackageError {}

/// One variant of an output package (for example a rendition/stream pairing).
#[derive(Debug, Clone, PartialEq)]
pub struct PackageVariant {
    pub id: u32,
    pub name: String,
    pub rendition: String,
    pub video_stream: String,
    pub audio_stream: String,
    pub config: Value,
}

impl PackageVariant {
    pub fn to_json(&self) -> Value {
        json!({
            "id": self.id,
            "name": self.name,
            "rendition": self.rendition,
            "video_stream": self.video_stream,
            "audio_stream": self.audio_stream,
            "config": self.config,
        })
    }

    pub fn from_json(value: &Value) -> Result<Self, String> {
        let obj = value
            .as_object()
            .ok_or_else(|| "variant must be a JSON object".to_string())?;
        let id = obj
            .get("id")
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
            .filter(|n| *n > 0)
            .ok_or_else(|| "variant.id must be a positive integer".to_string())?;
        let name = match obj.get("name") {
            Some(Value::String(text)) => text.trim().to_string(),
            Some(_) => return Err("variant.name must be a string".into()),
            None => return Err("variant.name is required".into()),
        };
        if name.is_empty() {
            return Err("variant.name must not be empty".into());
        }
        let text_field = |key: &str| -> Result<String, String> {
            match obj.get(key) {
                None | Some(Value::Null) => Ok(String::new()),
                Some(Value::String(text)) => Ok(text.trim().to_string()),
                Some(_) => Err(format!("variant.{key} must be a string")),
            }
        };
        let rendition = text_field("rendition")?;
        let video_stream = text_field("video_stream")?;
        let audio_stream = text_field("audio_stream")?;
        let config = match obj.get("config") {
            None | Some(Value::Null) => json!({}),
            Some(Value::Object(_)) => obj.get("config").cloned().unwrap_or_else(|| json!({})),
            Some(_) => return Err("variant.config must be a JSON object".into()),
        };
        Ok(Self {
            id,
            name,
            rendition,
            video_stream,
            audio_stream,
            config,
        })
    }
}

/// Partial update of a package variant; `None` leaves a field unchanged.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct VariantUpdate {
    pub name: Option<String>,
    pub rendition: Option<String>,
    pub video_stream: Option<String>,
    pub audio_stream: Option<String>,
    pub config: Option<Value>,
}

/// One configured output package.
#[derive(Debug, Clone, PartialEq)]
pub struct Package {
    pub id: u32,
    pub name: String,
    pub package_type: PackageType,
    pub channel_id: Option<u32>,
    pub config: Value,
    pub variants: Vec<PackageVariant>,
}

impl Package {
    /// JSON view: `{id, name, package_type, channel_id, config, variants}`.
    pub fn to_json(&self) -> Value {
        json!({
            "id": self.id,
            "name": self.name,
            "package_type": self.package_type.as_str(),
            "channel_id": self.channel_id,
            "config": self.config,
            "variants": self.variants.iter().map(PackageVariant::to_json).collect::<Vec<_>>(),
        })
    }

    /// Parse the JSON shape produced by [`Self::to_json`].
    pub fn from_json(value: &Value) -> Result<Self, String> {
        let obj = value
            .as_object()
            .ok_or_else(|| "package must be a JSON object".to_string())?;
        let id = match obj.get("id") {
            Some(raw) => raw
                .as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .filter(|n| *n > 0)
                .ok_or_else(|| "package.id must be a positive integer".to_string())?,
            None => return Err("package.id is required".into()),
        };
        let name = match obj.get("name") {
            Some(Value::String(text)) => text.trim().to_string(),
            Some(_) => return Err("package.name must be a string".into()),
            None => return Err("package.name is required".into()),
        };
        if name.is_empty() {
            return Err("package.name must not be empty".into());
        }
        let type_text = match obj.get("package_type") {
            Some(Value::String(text)) => text.clone(),
            Some(_) => return Err("package.package_type must be a string".into()),
            None => return Err("package.package_type is required".into()),
        };
        let package_type = PackageType::parse(&type_text)
            .ok_or_else(|| format!("package.package_type is not recognized: '{type_text}'"))?;
        let channel_id = match obj.get("channel_id") {
            None | Some(Value::Null) => None,
            Some(raw) => Some(
                raw.as_u64()
                    .and_then(|n| u32::try_from(n).ok())
                    .filter(|n| *n > 0)
                    .ok_or_else(|| "package.channel_id must be a positive integer or null".to_string())?,
            ),
        };
        let config = match obj.get("config") {
            None | Some(Value::Null) => json!({}),
            Some(Value::Object(_)) => obj.get("config").cloned().unwrap_or_else(|| json!({})),
            Some(_) => return Err("package.config must be a JSON object".into()),
        };
        let mut variants = Vec::new();
        match obj.get("variants") {
            None | Some(Value::Null) => {}
            Some(Value::Array(items)) => {
                for (index, item) in items.iter().enumerate() {
                    let variant = PackageVariant::from_json(item)
                        .map_err(|err| format!("package.variants[{index}]: {err}"))?;
                    if variants
                        .iter()
                        .any(|existing: &PackageVariant| existing.id == variant.id)
                    {
                        return Err(format!(
                            "package.variants[{index}]: duplicate variant id {}",
                            variant.id
                        ));
                    }
                    variants.push(variant);
                }
            }
            Some(_) => return Err("package.variants must be an array".into()),
        }
        Ok(Self {
            id,
            name,
            package_type,
            channel_id,
            config,
            variants,
        })
    }

    /// Materialize this package below the default `data/packages/<id>/` directory
    /// (or `OCSTREAM_PACKAGE_DIR/<id>/` when that environment override is set).
    pub fn materialize(&self) -> Result<Vec<PathBuf>, String> {
        self.materialize_in(&packages_dir())
    }

    /// Materialize this package below `<base_dir>/<id>/`, returning the paths
    /// of every file written (in write order). When `config.source_file` names a
    /// readable media file and `ffmpeg` is installed, HLS/DASH/MP4 packages are
    /// produced for real with ffmpeg; otherwise the minimal placeholder files are
    /// written.
    pub fn materialize_in(&self, base_dir: &Path) -> Result<Vec<PathBuf>, String> {
        let dir = base_dir.join(self.id.to_string());
        fs::create_dir_all(&dir)
            .map_err(|err| format!("cannot create {}: {err}", dir.display()))?;
        // Top-level package output (unchanged layout for packages without variants).
        let mut written = self.materialize_into(&dir, None)?;
        // Per-variant outputs below `<id>/variants/<variant id>/`.
        let mut probed: Vec<Option<EncodedVariantInfo>> = vec![None; self.variants.len()];
        for (index, variant) in self.variants.iter().enumerate() {
            let variant_dir = dir.join("variants").join(variant.id.to_string());
            fs::create_dir_all(&variant_dir)
                .map_err(|err| format!("cannot create {}: {err}", variant_dir.display()))?;
            let files = self.materialize_into(&variant_dir, Some(variant))?;
            written.extend(files);
            if self.package_type == PackageType::Hls {
                probed[index] = probe_variant_media(&variant_dir);
            }
        }
        // Master playlist for HLS packages with variants (references the
        // per-variant playlists; the top-level index.m3u8 stays available).
        // Attributes come from ffprobe of the generated variant when possible,
        // otherwise from the configured variant targets.
        if self.package_type == PackageType::Hls && !self.variants.is_empty() {
            let master = dir.join("master.m3u8");
            fs::write(&master, self.hls_master_playlist_for(&probed).as_bytes())
                .map_err(|err| format!("cannot write {}: {err}", master.display()))?;
            written.push(master);
        }
        Ok(written)
    }

    /// Materialize one target directory: either the package itself (`variant`
    /// is `None`) or one variant. Uses ffmpeg when a readable `source_file` is
    /// configured, otherwise writes minimal valid placeholder files.
    fn materialize_into(
        &self,
        dir: &Path,
        variant: Option<&PackageVariant>,
    ) -> Result<Vec<PathBuf>, String> {
        if is_live_platform_type(self.package_type) {
            return self.materialize_live_platform(dir, variant);
        }
        if let Some(result) = self.materialize_with_ffmpeg(dir, variant) {
            return result;
        }
        let mut written = Vec::new();
        match self.package_type {
            PackageType::Hls => {
                let playlist = dir.join("index.m3u8");
                fs::write(&playlist, hls_playlist().as_bytes())
                    .map_err(|err| format!("cannot write {}: {err}", playlist.display()))?;
                written.push(playlist);
                let segment = dir.join("seg000000.ts");
                fs::write(&segment, hls_placeholder_segment())
                    .map_err(|err| format!("cannot write {}: {err}", segment.display()))?;
                written.push(segment);
            }
            PackageType::Dash => {
                let manifest = dir.join("manifest.mpd");
                let text = match variant {
                    Some(variant) => dash_manifest_for_variant(variant),
                    None => dash_manifest().to_string(),
                };
                fs::write(&manifest, text.as_bytes())
                    .map_err(|err| format!("cannot write {}: {err}", manifest.display()))?;
                written.push(manifest);
            }
            _ => {
                let descriptor = dir.join("descriptor.json");
                let payload = match variant {
                    Some(variant) => self.variant_descriptor_json(variant),
                    None => self.descriptor_json(),
                };
                let mut text = serde_json::to_string_pretty(&payload)
                    .map_err(|err| format!("cannot serialize descriptor: {err}"))?;
                text.push('\n');
                fs::write(&descriptor, text.as_bytes())
                    .map_err(|err| format!("cannot write {}: {err}", descriptor.display()))?;
                written.push(descriptor);
            }
        }
        Ok(written)
    }

    /// Master HLS playlist referencing every variant playlist in order using
    /// the configured/target attributes.
    pub fn hls_master_playlist(&self) -> String {
        self.hls_master_playlist_for(&[])
    }

    /// Master playlist builder with optional post-encode ffprobe measurements
    /// per variant (`probed[i]` corresponds to `variants[i]`). When present,
    /// the measured width/height, codec tag and measured media bandwidth are
    /// advertised instead of the configured target values.
    pub fn hls_master_playlist_for(&self, probed: &[Option<EncodedVariantInfo>]) -> String {
        let mut out = String::from("#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-INDEPENDENT-SEGMENTS\n");
        for (index, variant) in self.variants.iter().enumerate() {
            let measured = probed.get(index).and_then(|entry| entry.as_ref());
            let (width, height) = measured
                .map(|info| (info.width, info.height))
                .unwrap_or_else(|| variant_resolution(variant));
            let bandwidth = measured
                .map(|info| info.bandwidth_bps)
                .filter(|value| *value > 0)
                .unwrap_or_else(|| variant_bandwidth_bps(variant));
            let codecs = measured
                .map(|info| info.codec_string())
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| variant_codecs(variant).to_string());
            let name = variant
                .name
                .replace(['"', '\r', '\n', ','], " ")
                .trim()
                .to_string();
            out.push_str(&format!(
                "#EXT-X-STREAM-INF:BANDWIDTH={bandwidth},RESOLUTION={width}x{height},NAME=\"{name}\",CODECS=\"{codecs}\"\nvariants/{}/index.m3u8\n",
                variant.id
            ));
        }
        out
    }

    /// Live/platform package types are outbound publish destinations rather
    /// than file packages. Without a configured target the materialization is
    /// an explicit `descriptor.json` documented as producing no media; with a
    /// target configured it refuses and points at the live publish API.
    fn materialize_live_platform(
        &self,
        dir: &Path,
        variant: Option<&PackageVariant>,
    ) -> Result<Vec<PathBuf>, String> {
        let mut configs: Vec<&Value> = Vec::new();
        if let Some(variant) = variant {
            configs.push(&variant.config);
        }
        configs.push(&self.config);
        if let Some(target) = crate::live_publish::configured_target(&configs) {
            return Err(format!(
                "package type '{}' is a live publish destination (target '{}'); no media file is materialized — start an outbound publish with POST /api/live/publish",
                self.package_type, target
            ));
        }
        let descriptor = dir.join("descriptor.json");
        let mut payload = match variant {
            Some(variant) => self.variant_descriptor_json(variant),
            None => self.descriptor_json(),
        };
        if let Some(obj) = payload.as_object_mut() {
            obj.insert("kind".into(), json!("live_publish_destination"));
            obj.insert("media_produced".into(), json!(false));
            obj.insert("requires_live_publish".into(), json!(true));
            obj.insert("publish_endpoint".into(), json!("/api/live/publish"));
            obj.insert(
                "supported_protocols".into(),
                json!(crate::live_publish::PROTOCOLS),
            );
            obj.insert(
                "descriptor".into(),
                json!(format!(
                    "{} live publish destination descriptor (no media file materialized; configure a publish target and use POST /api/live/publish)",
                    self.package_type
                )),
            );
        }
        let mut text = serde_json::to_string_pretty(&payload)
            .map_err(|err| format!("cannot serialize descriptor: {err}"))?;
        text.push('\n');
        fs::write(&descriptor, text.as_bytes())
            .map_err(|err| format!("cannot write {}: {err}", descriptor.display()))?;
        Ok(vec![descriptor])
    }

    /// Configured audio bitrate (kbps) for MP3 output: variant config first,
    /// then package config, clamped to 16..=320, default 192.
    fn audio_bitrate_kbps(&self, variant: Option<&PackageVariant>) -> u32 {
        let read = |value: &Value| {
            value
                .get("audio_bitrate_kbps")
                .and_then(Value::as_u64)
                .filter(|kbps| (16..=320).contains(kbps))
                .map(|kbps| kbps as u32)
        };
        variant
            .and_then(|variant| read(&variant.config))
            .or_else(|| read(&self.config))
            .unwrap_or(192)
    }

    /// Ordered MP3 encoder candidates: optional configured `mp3_encoder`
    /// first (variant config then package config), followed by the working
    /// defaults `libmp3lame`, `libshine` and ffmpeg's native `mp3` encoder.
    fn mp3_encoder_candidates(&self, variant: Option<&PackageVariant>) -> Vec<String> {
        let configured = variant
            .and_then(|variant| variant.config.get("mp3_encoder"))
            .and_then(Value::as_str)
            .or_else(|| self.config.get("mp3_encoder").and_then(Value::as_str))
            .map(str::trim)
            .filter(|name| !name.is_empty());
        let mut out: Vec<String> = Vec::new();
        if let Some(name) = configured {
            out.push(name.to_string());
        }
        for fallback in ["libmp3lame", "libshine", "mp3"] {
            if !out.iter().any(|existing| existing == fallback) {
                out.push(fallback.to_string());
            }
        }
        out
    }

    /// Run ffmpeg to build a real package output when a readable `source_file`
    /// (variant config first, then package config) is set. Supports HLS, DASH,
    /// MP4, MPEG-TS, MP3 and CMAF (fragmented MP4 init + media segments and
    /// HLS/DASH manifests). Returns `None` when no usable source is configured,
    /// so the caller falls back to placeholder files.
    fn materialize_with_ffmpeg(
        &self,
        dir: &Path,
        variant: Option<&PackageVariant>,
    ) -> Option<Result<Vec<PathBuf>, String>> {
        let variant_source = variant
            .and_then(|variant| variant.config.get("source_file"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|src| !src.is_empty());
        let package_source = self
            .config
            .get("source_file")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|src| !src.is_empty());
        let src = variant_source
            .filter(|src| Path::new(src).is_file())
            .or_else(|| package_source.filter(|src| Path::new(src).is_file()))?;
        let ffmpeg = std::env::var("FFMPEG_BIN").unwrap_or_else(|_| "ffmpeg".to_string());

        // Variants specify their resolution / bitrate / codec in config (or
        // rendition name); when a readable source exists the variant output is
        // transcoded to that ladder rung instead of being remuxed. MP3 is
        // audio-only, so video ladder targets do not apply to it.
        let target: Option<(String, &'static str, u32)> = match (self.package_type, variant) {
            (PackageType::Mp3, _) => None,
            (_, Some(variant)) if !variant_remux_only(variant) => {
                let (width, height) = variant_resolution(variant);
                Some((
                    format!("scale={width}:{height}"),
                    variant_video_codec(variant),
                    variant_video_bitrate_kbps(variant),
                ))
            }
            _ => None,
        };
        let label = match variant {
            Some(variant) => format!("variant '{}'", variant.name),
            None => "package".to_string(),
        };
        let base_name = variant.map(|v| v.name.as_str()).unwrap_or(self.name.as_str());
        let safe_stem = safe_output_stem(base_name);

        let base_command = || {
            let mut command = std::process::Command::new(&ffmpeg);
            command.args(["-hide_banner", "-loglevel", "error", "-y", "-i", src]);
            if let Some((scale, codec, kbps)) = &target {
                let bitrate = format!("{kbps}k");
                command.args([
                    "-vf",
                    scale.as_str(),
                    "-c:v",
                    variant_ffmpeg_video_encoder(codec),
                    "-b:v",
                    bitrate.as_str(),
                    "-pix_fmt",
                    "yuv420p",
                    "-c:a",
                    "aac",
                    "-b:a",
                    "128k",
                ]);
            }
            command
        };

        match self.package_type {
            PackageType::Mp3 => {
                let kbps = self.audio_bitrate_kbps(variant);
                let bitrate = format!("{kbps}k");
                let candidates = self.mp3_encoder_candidates(variant);
                let out_path = dir.join(format!("{safe_stem}.mp3"));
                let mut produced = false;
                let mut last_error = String::new();
                for (index, encoder) in candidates.iter().enumerate() {
                    let mut command = base_command();
                    command.args([
                        "-vn",
                        "-c:a",
                        encoder.as_str(),
                        "-b:a",
                        bitrate.as_str(),
                        "-f",
                        "mp3",
                    ]);
                    command.arg(&out_path);
                    let output = match command.output() {
                        Ok(output) => output,
                        Err(err) => return Some(Err(format!("failed to run ffmpeg: {err}"))),
                    };
                    if output.status.success() {
                        produced = true;
                        break;
                    }
                    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
                    last_error = stderr.clone();
                    // Fall back to the next real MP3 encoder only when the
                    // selected encoder is unavailable in this ffmpeg build.
                    if is_unknown_encoder_error(&stderr) && index + 1 < candidates.len() {
                        continue;
                    }
                    return Some(Err(format!(
                        "ffmpeg {label} failed (MP3 encoder '{encoder}'): {stderr}"
                    )));
                }
                if !produced {
                    return Some(Err(format!("ffmpeg {label} failed: {last_error}")));
                }
            }
            PackageType::Hls => {
                let mut command = base_command();
                if target.is_none() {
                    command.args(["-c", "copy"]);
                }
                let seg_pattern = dir.join("seg%06d.ts");
                command
                    .args([
                        "-hls_time",
                        "2",
                        "-hls_playlist_type",
                        "vod",
                        "-hls_segment_filename",
                    ])
                    .arg(&seg_pattern)
                    .arg(dir.join("index.m3u8"));
                if let Err(err) = run_ffmpeg_command(command, &label, "") {
                    return Some(Err(err));
                }
            }
            PackageType::Dash => {
                let mut command = base_command();
                if target.is_none() {
                    command.args(["-c", "copy"]);
                }
                // Run inside the package directory so the DASH muxer writes
                // its init-stream/chunk-stream template files beside the MPD.
                command
                    .current_dir(dir)
                    .args([
                        "-f",
                        "dash",
                        "-seg_duration",
                        "2",
                        "-use_template",
                        "1",
                        "-use_timeline",
                        "1",
                        "manifest.mpd",
                    ]);
                if let Err(err) = run_ffmpeg_command(command, &label, "") {
                    return Some(Err(err));
                }
            }
            PackageType::Mp4 => {
                let mut command = base_command();
                if target.is_none() {
                    command.args(["-c", "copy"]);
                }
                command.arg(dir.join(format!("{safe_stem}.mp4")));
                if let Err(err) = run_ffmpeg_command(command, &label, "") {
                    return Some(Err(err));
                }
            }
            PackageType::TransportStream => {
                let mut command = base_command();
                if target.is_none() {
                    command.args(["-c", "copy"]);
                }
                command
                    .args(["-f", "mpegts"])
                    .arg(dir.join(format!("{safe_stem}.ts")));
                if let Err(err) = run_ffmpeg_command(command, &label, "") {
                    return Some(Err(err));
                }
            }
            PackageType::Cmaf => {
                let copy = target.is_none();
                // 1) CMAF HLS: fragmented MP4 init (ftyp+moov) and media
                // segments (styp+moof+mdat) with an fMP4 VOD playlist.
                let mut hls = base_command();
                if copy {
                    hls.args(["-c", "copy"]);
                }
                hls.current_dir(dir).args([
                    "-f",
                    "hls",
                    "-hls_time",
                    "2",
                    "-hls_playlist_type",
                    "vod",
                    "-hls_segment_type",
                    "fmp4",
                    "-hls_fmp4_init_filename",
                    "init.mp4",
                    "-hls_segment_filename",
                    "seg%06d.m4s",
                    "index.m3u8",
                ]);
                if let Err(err) = run_ffmpeg_command(hls, &label, "CMAF HLS") {
                    return Some(Err(err));
                }
                // 2) CMAF DASH: fragmented MP4 init/chunks + static MPD.
                let mut dash = base_command();
                if copy {
                    dash.args(["-c", "copy"]);
                }
                dash.current_dir(dir).args([
                    "-f",
                    "dash",
                    "-seg_duration",
                    "2",
                    "-use_template",
                    "1",
                    "-use_timeline",
                    "1",
                    "manifest.mpd",
                ]);
                if let Err(err) = run_ffmpeg_command(dash, &label, "CMAF DASH") {
                    return Some(Err(err));
                }
            }
            _ => return None,
        }
        let mut files = Vec::new();
        collect_files(dir, &mut files);
        files.sort();
        if files.is_empty() {
            return Some(Err(format!("ffmpeg {label} produced no output files")));
        }
        Some(Ok(files))
    }

    fn descriptor_json(&self) -> Value {
        json!({
            "id": self.id,
            "name": self.name,
            "package_type": self.package_type.as_str(),
            "channel_id": self.channel_id,
            "config": self.config,
            "variants": self.variants.iter().map(PackageVariant::to_json).collect::<Vec<_>>(),
            "descriptor": format!("{} package descriptor (clean-room placeholder)", self.package_type),
        })
    }

    fn variant_descriptor_json(&self, variant: &PackageVariant) -> Value {
        json!({
            "id": self.id,
            "variant_id": variant.id,
            "name": self.name,
            "variant_name": variant.name,
            "package_type": self.package_type.as_str(),
            "channel_id": self.channel_id,
            "rendition": variant.rendition,
            "video_stream": variant.video_stream,
            "audio_stream": variant.audio_stream,
            "config": variant.config,
            "package_config": self.config,
            "variant": variant.to_json(),
            "descriptor": format!(
                "{} variant '{}' descriptor (clean-room placeholder)",
                self.package_type, variant.name
            ),
        })
    }
}

/// Whether a package type is a live/platform publish destination (RTMP-family
/// outputs) rather than a file package.
pub fn is_live_platform_type(package_type: PackageType) -> bool {
    matches!(
        package_type,
        PackageType::Rtmp
            | PackageType::YouTubeLive
            | PackageType::FacebookLive
            | PackageType::Periscope
            | PackageType::RtmpAzure
    )
}

/// Sanitized file stem used for single-file package outputs (`<stem>.mp4`,
/// `<stem>.ts`, `<stem>.mp3`). Non `[A-Za-z0-9_-]` characters become `_`; an
/// empty result falls back to `output`.
pub fn safe_output_stem(name: &str) -> String {
    let safe: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if safe.is_empty() {
        "output".to_string()
    } else {
        safe
    }
}

/// True when ffmpeg's stderr indicates the requested encoder is not compiled
/// into this build (the condition that triggers the MP3 encoder fallback).
pub fn is_unknown_encoder_error(stderr: &str) -> bool {
    let lower = stderr.to_ascii_lowercase();
    lower.contains("unknown encoder")
        || (lower.contains("encoder")
            && (lower.contains("not found") || lower.contains("not compiled")))
}

fn run_ffmpeg_command(
    mut command: std::process::Command,
    label: &str,
    phase: &str,
) -> Result<(), String> {
    let output = command
        .output()
        .map_err(|err| format!("failed to run ffmpeg: {err}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr.trim();
        return Err(if phase.is_empty() {
            format!("ffmpeg {label} failed: {detail}")
        } else {
            format!("ffmpeg {label} ({phase}) failed: {detail}")
        });
    }
    Ok(())
}

fn collect_files(dir: &Path, out: &mut Vec<PathBuf>) {
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                collect_files(&path, out);
            } else if path.is_file() {
                out.push(path);
            }
        }
    }
}

/// Minimal complete HLS media playlist: one 2-second segment and `#EXT-X-ENDLIST`.
pub fn hls_playlist() -> &'static str {
    "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:2\n#EXTINF:2.0,\nseg000000.ts\n#EXT-X-ENDLIST\n"
}

/// Placeholder MPEG-TS segment bytes: one 188-byte packet starting with the
/// TS sync byte `0x47`, zero-filled afterwards.
pub fn hls_placeholder_segment() -> Vec<u8> {
    let mut packet = vec![0u8; TS_PACKET_BYTES];
    packet[0] = TS_SYNC_BYTE;
    packet
}

/// Minimal valid static DASH MPD XML (one empty Period).
pub fn dash_manifest() -> &'static str {
    "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
     <MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\" type=\"static\" mediaPresentationDuration=\"PT0S\" minBufferTime=\"PT2S\" profiles=\"urn:mpeg:dash:profile:isoff-live:2011\">\n\
       <Period id=\"1\" start=\"PT0S\"/>\n\
     </MPD>\n"
}

fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Minimal valid static MPD for one package variant (identifies the variant in
/// the Period id and ProgramInformation title).
pub fn dash_manifest_for_variant(variant: &PackageVariant) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\" type=\"static\" mediaPresentationDuration=\"PT0S\" minBufferTime=\"PT2S\" profiles=\"urn:mpeg:dash:profile:isoff-live:2011\">\n\
           <ProgramInformation><Title>{}</Title></ProgramInformation>\n\
           <Period id=\"variant-{}\" start=\"PT0S\"/>\n\
         </MPD>\n",
        xml_escape(&variant.name),
        variant.id
    )
}

/// Post-encode measurements of one materialized variant directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncodedVariantInfo {
    pub width: u32,
    pub height: u32,
    pub codec_name: String,
    /// ffprobe video profile name (for example `High`) when reported.
    pub profile: String,
    /// ffprobe video level idc (for example `31` for H.264 level 3.1), `0` when unknown.
    pub level: u32,
    /// ffprobe audio codec name when the variant carries audio.
    pub audio_codec_name: String,
    pub bandwidth_bps: u64,
    pub duration_ms: u64,
    pub media_bytes: u64,
}

impl EncodedVariantInfo {
    /// Measured RFC 6381 `CODECS` attribute (video codec + optional audio codec).
    pub fn codec_string(&self) -> String {
        let video = rfc6381_measured_video_tag(&self.codec_name, &self.profile, self.level);
        let audio = rfc6381_audio_tag(&self.audio_codec_name);
        if audio.is_empty() {
            video
        } else {
            format!("{video},{audio}")
        }
    }
}

/// Map an ffprobe `codec_name` to an RFC 6381 codec tag for HLS `CODECS`.
pub fn rfc6381_codec_tag(codec_name: &str) -> &'static str {
    match codec_name.trim().to_ascii_lowercase().as_str() {
        "hevc" | "h265" => "hvc1.1.6.L93.B0",
        "av1" => "av01.0.04M.08",
        "vp9" => "vp09.00.10.08",
        _ => "avc1.640028",
    }
}

/// Build the measured RFC 6381 video codec tag from ffprobe `codec_name`,
/// `profile` and `level` (H.264 `avc1.PPCCLL` where PP is the profile_idc,
/// CC the constraint flags and LL the hex level_idc).
pub fn rfc6381_measured_video_tag(codec_name: &str, profile: &str, level: u32) -> String {
    let lower = codec_name.trim().to_ascii_lowercase();
    if lower != "h264" && lower != "avc" && lower != "avc1" {
        return rfc6381_codec_tag(&lower).to_string();
    }
    let profile_hex: u8 = match profile.trim().to_ascii_lowercase().as_str() {
        "baseline" => 0x42,
        "constrained baseline" | "constrained_baseline" => 0x42,
        "main" => 0x4D,
        "extended" => 0x58,
        "high" => 0x64,
        "high 10" | "high_10" => 0x6E,
        "high 4:2:2" | "high_422" => 0x7A,
        "high 4:4:4 predictive" | "high_444_predictive" => 0xF4,
        _ => 0x64,
    };
    let level_byte = u8::try_from(level).unwrap_or(0);
    if level_byte == 0 {
        return format!("avc1.{profile_hex:02x}0028");
    }
    format!("avc1.{profile_hex:02x}00{level_byte:02x}")
}

/// Map an ffprobe audio codec name to the RFC 6381 audio codec tag.
pub fn rfc6381_audio_tag(codec_name: &str) -> String {
    match codec_name.trim().to_ascii_lowercase().as_str() {
        "aac" => "mp4a.40.2".to_string(),
        "mp3" => "mp4a.40.34".to_string(),
        "opus" => "opus".to_string(),
        "ac3" => "ac-3".to_string(),
        "eac3" => "ec-3".to_string(),
        "" => String::new(),
        other => other.to_string(),
    }
}

fn parse_ffprobe_streams(output: &str) -> Vec<std::collections::HashMap<String, String>> {
    let mut streams: Vec<std::collections::HashMap<String, String>> = Vec::new();
    for line in output.lines() {
        let Some((key, value)) = line.trim().split_once('=') else {
            continue;
        };
        let key = key.trim();
        let value = value.trim().to_string();
        if key == "index" {
            streams.push(std::collections::HashMap::new());
        }
        if let Some(last) = streams.last_mut() {
            last.insert(key.to_string(), value);
        }
    }
    streams
}

/// Probe a materialized HLS variant directory with `ffprobe`: actual video
/// width/height/codec/profile/level and audio codec of the variant playlist,
/// its duration and the total media bytes of its segments, from which an
/// actual media bandwidth is derived. Returns `None` when ffprobe is
/// unavailable or the output is not probeable (for example a placeholder).
pub fn probe_variant_media(variant_dir: &Path) -> Option<EncodedVariantInfo> {
    let playlist = variant_dir.join("index.m3u8");
    if !playlist.is_file() {
        return None;
    }
    let ffprobe = std::env::var("FFPROBE_BIN").unwrap_or_else(|_| "ffprobe".to_string());
    let stream_output = std::process::Command::new(&ffprobe)
        .args([
            "-v",
            "error",
            "-show_entries",
            "stream=index,codec_type,codec_name,profile,level,width,height",
            "-of",
            "default=nw=1",
        ])
        .arg(&playlist)
        .output()
        .ok()?;
    if !stream_output.status.success() {
        return None;
    }
    let stream_text = String::from_utf8_lossy(&stream_output.stdout);
    let streams = parse_ffprobe_streams(&stream_text);
    let video = streams
        .iter()
        .find(|stream| stream.get("codec_type").map(String::as_str) == Some("video"))?;
    let width: u32 = video.get("width")?.parse().ok()?;
    let height: u32 = video.get("height")?.parse().ok()?;
    let codec_name = video.get("codec_name")?.clone();
    if width == 0 || height == 0 || codec_name.is_empty() {
        return None;
    }
    let profile = video.get("profile").cloned().unwrap_or_default();
    let level: u32 = video
        .get("level")
        .and_then(|value| value.parse::<i64>().ok())
        .and_then(|value| u32::try_from(value).ok())
        .unwrap_or(0);
    let audio_codec_name = streams
        .iter()
        .find(|stream| stream.get("codec_type").map(String::as_str) == Some("audio"))
        .and_then(|stream| stream.get("codec_name").cloned())
        .unwrap_or_default();
    let duration_output = std::process::Command::new(&ffprobe)
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "default=nw=1:nk=1",
        ])
        .arg(&playlist)
        .output()
        .ok()?;
    let duration_secs: f64 = if duration_output.status.success() {
        String::from_utf8_lossy(&duration_output.stdout)
            .trim()
            .parse()
            .ok()?
    } else {
        return None;
    };
    if !(duration_secs.is_finite() && duration_secs > 0.0) {
        return None;
    }
    let mut media_bytes = 0u64;
    for entry in fs::read_dir(variant_dir).ok()?.flatten() {
        let path = entry.path();
        let extension = path
            .extension()
            .and_then(|value| value.to_str())
            .map(|value| value.to_ascii_lowercase());
        if matches!(extension.as_deref(), Some("ts" | "m4s" | "mp4" | "aac" | "m4a")) {
            if let Ok(metadata) = entry.metadata() {
                if metadata.is_file() {
                    media_bytes = media_bytes.saturating_add(metadata.len());
                }
            }
        }
    }
    if media_bytes == 0 {
        return None;
    }
    let bandwidth_bps = ((media_bytes as f64 * 8.0) / duration_secs).round() as u64;
    Some(EncodedVariantInfo {
        width,
        height,
        codec_name,
        profile,
        level,
        audio_codec_name,
        bandwidth_bps: bandwidth_bps.max(1),
        duration_ms: (duration_secs * 1000.0).round() as u64,
        media_bytes,
    })
}

/// Target video codec name for a variant (`h264` default, `hevc`, `av1`).
pub fn variant_video_codec(variant: &PackageVariant) -> &'static str {
    match variant
        .config
        .get("video_codec")
        .and_then(Value::as_str)
        .map(|text| text.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("hevc") | Some("h265") | Some("h.265") => "hevc",
        Some("av1") => "av1",
        _ => "h264",
    }
}

/// Target video bitrate in kbps for a variant (explicit `video_bitrate_kbps`,
/// else `bandwidth_bps / 1000`, else 3000 kbps).
pub fn variant_video_bitrate_kbps(variant: &PackageVariant) -> u32 {
    if let Some(kbps) = variant
        .config
        .get("video_bitrate_kbps")
        .and_then(Value::as_u64)
        .filter(|v| *v >= 16)
    {
        return u32::try_from(kbps).unwrap_or(200_000).min(200_000);
    }
    if let Some(bps) = variant
        .config
        .get("bandwidth_bps")
        .and_then(Value::as_u64)
        .filter(|v| *v > 0)
    {
        return u32::try_from((bps / 1000).max(16)).unwrap_or(200_000).min(200_000);
    }
    3000
}

/// Advertised `BANDWIDTH` (bits per second) for the HLS master playlist.
pub fn variant_bandwidth_bps(variant: &PackageVariant) -> u64 {
    if let Some(bps) = variant
        .config
        .get("bandwidth_bps")
        .and_then(Value::as_u64)
        .filter(|v| *v > 0)
    {
        return bps;
    }
    if variant
        .config
        .get("video_bitrate_kbps")
        .and_then(Value::as_u64)
        .filter(|v| *v >= 16)
        .is_some()
    {
        return u64::from(variant_video_bitrate_kbps(variant)) * 1000;
    }
    3_000_000
}

/// RFC 6381 codec string advertised in the master playlist for a variant.
pub fn variant_codecs(variant: &PackageVariant) -> &'static str {
    match variant_video_codec(variant) {
        "hevc" => "hvc1.1.6.L93.B0",
        "av1" => "av01.0.04M.08",
        _ => "avc1.640028",
    }
}

/// ffmpeg video encoder name for a variant codec.
fn variant_ffmpeg_video_encoder(codec: &str) -> &'static str {
    match codec {
        "hevc" => "libx265",
        "av1" => "libsvtav1",
        _ => "libx264",
    }
}

/// Whether a variant opts out of transcoding and is remuxed (`copy: true` or
/// `transcode: false`).
fn variant_remux_only(variant: &PackageVariant) -> bool {
    variant
        .config
        .get("copy")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        || variant
            .config
            .get("transcode")
            .and_then(Value::as_bool)
            .map(|flag| !flag)
            .unwrap_or(false)
}

/// Best-effort resolution for a variant from explicit config `width`/`height`
/// or a rendition/name like `1080p`, `720p`, `2160p` or `4K` (default 1920x1080).
pub fn variant_resolution(variant: &PackageVariant) -> (u32, u32) {
    let width = variant.config.get("width").and_then(Value::as_u64).and_then(|v| u32::try_from(v).ok()).filter(|v| *v >= 16);
    let height = variant.config.get("height").and_then(Value::as_u64).and_then(|v| u32::try_from(v).ok()).filter(|v| *v >= 16);
    if let (Some(w), Some(h)) = (width, height) {
        return (w, h);
    }
    let infer = |text: &str| -> Option<(u32, u32)> {
        let lower = text.to_ascii_lowercase();
        if lower.contains("4k") || lower.contains("2160p") {
            return Some((3840, 2160));
        }
        if lower.contains("8k") || lower.contains("4320p") {
            return Some((7680, 4320));
        }
        for token in lower.split(|c: char| !c.is_ascii_alphanumeric()) {
            if let Some(digits) = token.strip_suffix('p') {
                if let Ok(h) = digits.parse::<u32>() {
                    if (144..=4320).contains(&h) {
                        let w = (((h as f64 * 16.0 / 9.0) / 2.0).round() as u32) * 2;
                        return Some((w.max(16), (h + 1) & !1));
                    }
                }
            }
        }
        None
    };
    infer(&variant.rendition)
        .or_else(|| infer(&variant.name))
        .unwrap_or((width.unwrap_or(1920), height.unwrap_or(1080)))
}

/// Partial update for an existing package. `None` leaves a field unchanged;
/// `channel_id: Some(None)` clears the channel association.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PackageUpdate {
    pub name: Option<String>,
    pub package_type: Option<PackageType>,
    pub channel_id: Option<Option<u32>>,
    pub config: Option<Value>,
}

/// In-memory ordered collection of packages with monotonically increasing
/// numeric ids (starting at 1) and JSON snapshot support.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PackageStore {
    items: Vec<Package>,
    next_id: u32,
    next_variant_id: u32,
}

impl PackageStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn list(&self) -> &[Package] {
        &self.items
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn get(&self, id: u32) -> Option<&Package> {
        self.items.iter().find(|package| package.id == id)
    }

    fn get_mut(&mut self, id: u32) -> Result<&mut Package, PackageError> {
        self.items
            .iter_mut()
            .find(|package| package.id == id)
            .ok_or(PackageError::NotFound(id))
    }

    fn validate_name(name: &str) -> Result<String, PackageError> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err(PackageError::InvalidInput(
                "package name must not be empty".into(),
            ));
        }
        Ok(trimmed.to_string())
    }

    fn validate_channel_id(channel_id: Option<u32>) -> Result<Option<u32>, PackageError> {
        match channel_id {
            Some(0) => Err(PackageError::InvalidInput(
                "package channel_id must be a positive integer".into(),
            )),
            other => Ok(other),
        }
    }

    fn validate_config(config: Value) -> Result<Value, PackageError> {
        match config {
            Value::Null => Ok(json!({})),
            Value::Object(_) => Ok(config),
            _ => Err(PackageError::InvalidInput(
                "package config must be a JSON object".into(),
            )),
        }
    }

    /// Create a package; returns its new numeric id.
    pub fn create(
        &mut self,
        name: &str,
        package_type: PackageType,
        channel_id: Option<u32>,
        config: Value,
    ) -> Result<u32, PackageError> {
        let name = Self::validate_name(name)?;
        let channel_id = Self::validate_channel_id(channel_id)?;
        let config = Self::validate_config(config)?;
        let id = self
            .next_id
            .checked_add(1)
            .ok_or_else(|| PackageError::InvalidInput("package id space is exhausted".into()))?;
        self.next_id = id;
        self.items.push(Package {
            id,
            name,
            package_type,
            channel_id,
            config,
            variants: Vec::new(),
        });
        Ok(id)
    }

    fn take_variant_id(&mut self) -> Result<u32, PackageError> {
        let id = self
            .next_variant_id
            .checked_add(1)
            .ok_or_else(|| PackageError::InvalidInput("variant id space is exhausted".into()))?;
        self.next_variant_id = id;
        Ok(id)
    }

    /// Add a variant to a package; returns the stored variant.
    pub fn add_variant(
        &mut self,
        package_id: u32,
        name: &str,
        rendition: &str,
        video_stream: &str,
        audio_stream: &str,
        config: Value,
    ) -> Result<PackageVariant, PackageError> {
        let name = Self::validate_variant_name(name)?;
        let config = Self::validate_config(config)?;
        {
            let package = self
                .get(package_id)
                .ok_or(PackageError::NotFound(package_id))?;
            if package.variants.iter().any(|v| v.name == name) {
                return Err(PackageError::InvalidInput(format!(
                    "variant name '{name}' is already used on this package"
                )));
            }
        }
        let variant_id = self.take_variant_id()?;
        let package = self.get_mut(package_id)?;
        let variant = PackageVariant {
            id: variant_id,
            name,
            rendition: rendition.trim().to_string(),
            video_stream: video_stream.trim().to_string(),
            audio_stream: audio_stream.trim().to_string(),
            config,
        };
        package.variants.push(variant.clone());
        Ok(variant)
    }

    fn validate_variant_name(name: &str) -> Result<String, PackageError> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err(PackageError::InvalidInput(
                "variant name must not be empty".into(),
            ));
        }
        if trimmed.chars().count() > 120 {
            return Err(PackageError::InvalidInput(
                "variant name must be at most 120 characters".into(),
            ));
        }
        Ok(trimmed.to_string())
    }

    fn variant_position(package: &Package, variant_id: u32) -> Result<usize, PackageError> {
        package
            .variants
            .iter()
            .position(|variant| variant.id == variant_id)
            .ok_or_else(|| {
                PackageError::InvalidInput(format!(
                    "variant {variant_id} not found on package {}",
                    package.id
                ))
            })
    }

    /// Patch a variant; validation happens before mutation.
    pub fn update_variant(
        &mut self,
        package_id: u32,
        variant_id: u32,
        update: VariantUpdate,
    ) -> Result<PackageVariant, PackageError> {
        let name = match update.name {
            Some(name) => Some(Self::validate_variant_name(&name)?),
            None => None,
        };
        let config = match update.config {
            Some(value) => Some(Self::validate_config(value)?),
            None => None,
        };
        let package = self.get_mut(package_id)?;
        let pos = Self::variant_position(package, variant_id)?;
        if let Some(name) = &name {
            if package
                .variants
                .iter()
                .any(|variant| variant.id != variant_id && variant.name == *name)
            {
                return Err(PackageError::InvalidInput(format!(
                    "variant name '{name}' is already used on this package"
                )));
            }
        }
        let variant = &mut package.variants[pos];
        if let Some(name) = name {
            variant.name = name;
        }
        if let Some(rendition) = update.rendition {
            variant.rendition = rendition.trim().to_string();
        }
        if let Some(video_stream) = update.video_stream {
            variant.video_stream = video_stream.trim().to_string();
        }
        if let Some(audio_stream) = update.audio_stream {
            variant.audio_stream = audio_stream.trim().to_string();
        }
        if let Some(config) = config {
            variant.config = config;
        }
        Ok(variant.clone())
    }

    /// Remove a variant from a package.
    pub fn remove_variant(
        &mut self,
        package_id: u32,
        variant_id: u32,
    ) -> Result<PackageVariant, PackageError> {
        let package = self.get_mut(package_id)?;
        let pos = Self::variant_position(package, variant_id)?;
        Ok(package.variants.remove(pos))
    }

    /// Duplicate a variant on the same package.
    pub fn copy_variant(
        &mut self,
        package_id: u32,
        variant_id: u32,
    ) -> Result<PackageVariant, PackageError> {
        let source = {
            let package = self
                .get(package_id)
                .ok_or(PackageError::NotFound(package_id))?;
            package.variants[Self::variant_position(package, variant_id)?].clone()
        };
        let base = format!("{} copy", source.name);
        let name: String = if base.chars().count() > 120 {
            base.chars().take(120).collect()
        } else {
            base
        };
        self.add_variant(
            package_id,
            &name,
            &source.rendition,
            &source.video_stream,
            &source.audio_stream,
            source.config,
        )
    }

    /// Duplicate a package with its configuration and variants.
    pub fn copy_package(&mut self, package_id: u32) -> Result<u32, PackageError> {
        let source = self
            .get(package_id)
            .cloned()
            .ok_or(PackageError::NotFound(package_id))?;
        let base = format!("{} copy", source.name);
        let name: String = if base.chars().count() > 120 {
            base.chars().take(120).collect()
        } else {
            base
        };
        let new_id = self.create(&name, source.package_type, source.channel_id, source.config)?;
        for variant in source.variants {
            self.add_variant(
                new_id,
                &variant.name,
                &variant.rendition,
                &variant.video_stream,
                &variant.audio_stream,
                variant.config,
            )?;
        }
        Ok(new_id)
    }

    /// Apply a partial update; validates before mutating so failures leave the
    /// package untouched.
    pub fn update(&mut self, id: u32, update: PackageUpdate) -> Result<(), PackageError> {
        let name = match update.name {
            Some(name) => Some(Self::validate_name(&name)?),
            None => None,
        };
        let channel_id = match update.channel_id {
            Some(value) => Some(Self::validate_channel_id(value)?),
            None => None,
        };
        let config = match update.config {
            Some(value) => Some(Self::validate_config(value)?),
            None => None,
        };
        let package = self.get_mut(id)?;
        if let Some(name) = name {
            package.name = name;
        }
        if let Some(package_type) = update.package_type {
            package.package_type = package_type;
        }
        if let Some(channel_id) = channel_id {
            package.channel_id = channel_id;
        }
        if let Some(config) = config {
            package.config = config;
        }
        Ok(())
    }

    /// Remove a package by id and return it.
    pub fn remove(&mut self, id: u32) -> Result<Package, PackageError> {
        let pos = self
            .items
            .iter()
            .position(|package| package.id == id)
            .ok_or(PackageError::NotFound(id))?;
        Ok(self.items.remove(pos))
    }

    /// Persistable snapshot: `{"next_id": N, "items": [package...]}` where
    /// `next_id` is the last allocated id (0 before the first package).
    pub fn snapshot_json(&self) -> Value {
        let items: Vec<Value> = self.items.iter().map(Package::to_json).collect();
        json!({
            "next_id": self.next_id,
            "next_variant_id": self.next_variant_id,
            "items": items,
        })
    }

    /// Restore a store from the shape produced by [`Self::snapshot_json`].
    pub fn from_snapshot_json(value: &Value) -> Result<Self, String> {
        let obj = value
            .as_object()
            .ok_or_else(|| "packages must be a JSON object".to_string())?;
        let items = match obj.get("items") {
            Some(Value::Array(items)) => items,
            Some(_) => return Err("packages.items must be an array".into()),
            None => return Err("packages.items is required".into()),
        };
        let mut packages: Vec<Package> = Vec::with_capacity(items.len());
        let mut max_id: u32 = 0;
        for (index, item) in items.iter().enumerate() {
            let package =
                Package::from_json(item).map_err(|err| format!("packages.items[{index}]: {err}"))?;
            if packages.iter().any(|existing| existing.id == package.id) {
                return Err(format!(
                    "packages.items[{index}]: duplicate package id {}",
                    package.id
                ));
            }
            max_id = max_id.max(package.id);
            packages.push(package);
        }
        let declared = match obj.get("next_id") {
            None | Some(Value::Null) => max_id,
            Some(raw) => raw
                .as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .ok_or_else(|| "packages.next_id must be a non-negative integer".to_string())?,
        };
        let max_variant = packages
            .iter()
            .flat_map(|package| package.variants.iter().map(|variant| variant.id))
            .max()
            .unwrap_or(0);
        let declared_variant = match obj.get("next_variant_id") {
            None | Some(Value::Null) => max_variant,
            Some(raw) => raw
                .as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .ok_or_else(|| {
                    "packages.next_variant_id must be a non-negative integer".to_string()
                })?,
        };
        Ok(Self {
            items: packages,
            next_id: declared.max(max_id),
            next_variant_id: declared_variant.max(max_variant),
        })
    }
}

/// Parse an optional `channel_id` JSON value: absent/null -> `None`, positive
/// integer -> `Some(id)`, anything else is an error.
pub fn parse_channel_id_value(value: Option<&Value>) -> Result<Option<u32>, String> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(raw) => raw
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .filter(|n| *n > 0)
            .map(Some)
            .ok_or_else(|| "field 'channel_id' must be a positive integer or null".to_string()),
    }
}

/// Parse an optional `config` JSON value: absent/null -> empty object, object
/// -> object, anything else is an error.
pub fn parse_config_value(value: Option<&Value>) -> Result<Value, String> {
    match value {
        None | Some(Value::Null) => Ok(json!({})),
        Some(Value::Object(_)) => Ok(value.cloned().unwrap_or_else(|| json!({}))),
        Some(_) => Err("field 'config' must be a JSON object".to_string()),
    }
}

/// Helper for JSON-object inputs used by the HTTP and protocol handlers.
pub fn package_from_obj_fields(
    obj: &Map<String, Value>,
) -> Result<(String, PackageType, Option<u32>, Value), String> {
    let name = match obj.get("name") {
        Some(Value::String(text)) => text.clone(),
        Some(_) => return Err("field 'name' must be a string".into()),
        None => return Err("field 'name' is required".into()),
    };
    let type_value = obj
        .get("package_type")
        .or_else(|| obj.get("type"))
        .ok_or_else(|| "field 'package_type' is required".to_string())?;
    let type_text = type_value
        .as_str()
        .ok_or_else(|| "field 'package_type' must be a string".to_string())?;
    let package_type = PackageType::parse(type_text).ok_or_else(|| {
        format!(
            "field 'package_type' is not recognized: '{type_text}' (expected one of hls, dash, rtmp, mp4, youtubelive, facebooklive, transportstream, cmaf, periscope, rtmpazure, mp3)"
        )
    })?;
    let channel_id = parse_channel_id_value(obj.get("channel_id"))?;
    let config = parse_config_value(obj.get("config"))?;
    Ok((name, package_type, channel_id, config))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(tag: &str) -> PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "ocstream-pkg-{tag}-{}-{stamp}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn package_type_strings_parse_and_numeric_values_match_evidence() {
        let expected = [
            (PackageType::Hls, "hls", 1u8),
            (PackageType::Dash, "dash", 2),
            (PackageType::Rtmp, "rtmp", 3),
            (PackageType::Mp4, "mp4", 4),
            (PackageType::YouTubeLive, "youtubelive", 5),
            (PackageType::FacebookLive, "facebooklive", 6),
            (PackageType::TransportStream, "transportstream", 7),
            (PackageType::Cmaf, "cmaf", 8),
            (PackageType::Periscope, "periscope", 9),
            (PackageType::RtmpAzure, "rtmpazure", 10),
            (PackageType::Mp3, "mp3", 11),
        ];
        assert_eq!(PackageType::ALL.len(), expected.len());
        for (kind, text, numeric) in expected {
            assert!(PackageType::ALL.contains(&kind));
            assert_eq!(kind.as_str(), text);
            assert_eq!(kind.to_string(), text);
            assert_eq!(kind.numeric(), numeric);
            assert_eq!(PackageType::parse(text), Some(kind));
            assert_eq!(PackageType::parse(&format!("  {}  ", text.to_ascii_uppercase())), Some(kind));
            assert_eq!(PackageType::from_numeric(numeric), Some(kind));
        }
        assert_eq!(PackageType::from_numeric(0), None);
        assert_eq!(PackageType::from_numeric(12), None);
        for bad in ["", " ", "HLS2", "youtube", "facebook", "ts", "webm", "m3u8", "dash "] {
            if bad.trim() == "dash" {
                continue;
            }
            assert_eq!(PackageType::parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn hls_materialization_writes_playlist_and_placeholder_segment() {
        let base = temp_dir("hls");
        let package = Package {
            id: 3,
            name: "HLS output".into(),
            package_type: PackageType::Hls,
            channel_id: Some(1),
            config: json!({}),
            variants: Vec::new(),
        };
        let written = package.materialize_in(&base).unwrap();
        assert_eq!(
            written,
            vec![
                base.join("3").join("index.m3u8"),
                base.join("3").join("seg000000.ts")
            ]
        );
        let playlist = fs::read_to_string(base.join("3").join("index.m3u8")).unwrap();
        assert_eq!(
            playlist,
            "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:2\n#EXTINF:2.0,\nseg000000.ts\n#EXT-X-ENDLIST\n"
        );
        let lines: Vec<&str> = playlist.lines().collect();
        assert_eq!(lines[0], "#EXTM3U");
        assert_eq!(lines[1], "#EXT-X-VERSION:3");
        assert_eq!(lines[2], "#EXT-X-TARGETDURATION:2");
        assert_eq!(lines[3], "#EXTINF:2.0,");
        assert_eq!(lines[4], "seg000000.ts");
        assert_eq!(lines[5], "#EXT-X-ENDLIST");
        let segment = fs::read(base.join("3").join("seg000000.ts")).unwrap();
        assert_eq!(segment.len(), 188);
        assert_eq!(segment[0], 0x47);
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn dash_materialization_writes_minimal_valid_mpd_xml() {
        let base = temp_dir("dash");
        let package = Package {
            id: 4,
            name: "DASH output".into(),
            package_type: PackageType::Dash,
            channel_id: None,
            config: json!({"segment_duration": 2}),
            variants: Vec::new(),
        };
        let written = package.materialize_in(&base).unwrap();
        assert_eq!(written, vec![base.join("4").join("manifest.mpd")]);
        let manifest = fs::read_to_string(base.join("4").join("manifest.mpd")).unwrap();
        assert!(manifest.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n"));
        assert!(manifest.contains("<MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\""));
        assert!(manifest.contains("type=\"static\""));
        assert!(manifest.contains("<Period id=\"1\" start=\"PT0S\"/>"));
        assert!(manifest.trim_end().ends_with("</MPD>"));
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn non_manifest_package_types_write_json_descriptor() {
        for kind in [
            PackageType::Rtmp,
            PackageType::Mp4,
            PackageType::YouTubeLive,
            PackageType::FacebookLive,
            PackageType::TransportStream,
            PackageType::Cmaf,
            PackageType::Periscope,
            PackageType::RtmpAzure,
            PackageType::Mp3,
        ] {
            let base = temp_dir(kind.as_str());
            let package = Package {
                id: 9,
                name: format!("{} output", kind.as_str()),
                package_type: kind,
                channel_id: Some(2),
                config: json!({"destination": "example"}),
                variants: Vec::new(),
            };
            let written = package.materialize_in(&base).unwrap();
            assert_eq!(written, vec![base.join("9").join("descriptor.json")]);
            let text = fs::read_to_string(base.join("9").join("descriptor.json")).unwrap();
            let value: Value = serde_json::from_str(&text).unwrap();
            assert_eq!(value["id"], 9);
            assert_eq!(value["package_type"], kind.as_str());
            assert_eq!(value["channel_id"], 2);
            assert_eq!(value["config"]["destination"], "example");
            assert!(value["descriptor"].is_string());
            let _ = fs::remove_dir_all(&base);
        }
    }

    #[test]
    fn store_crud_snapshot_and_validation() {
        let mut store = PackageStore::new();
        assert!(store.is_empty());
        assert_eq!(store.get(1), None);
        assert!(matches!(
            store.create("  ", PackageType::Hls, None, json!({})),
            Err(PackageError::InvalidInput(_))
        ));
        assert!(matches!(
            store.create("Bad", PackageType::Hls, Some(0), json!({})),
            Err(PackageError::InvalidInput(_))
        ));
        assert!(matches!(
            store.create("Bad", PackageType::Hls, None, json!("nope")),
            Err(PackageError::InvalidInput(_))
        ));
        assert!(store.is_empty());

        let id1 = store
            .create(" HLS ", PackageType::Hls, Some(1), json!({"variants": ["720p"]}))
            .unwrap();
        let id2 = store
            .create("RTMP", PackageType::Rtmp, None, Value::Null)
            .unwrap();
        assert_eq!((id1, id2), (1, 2));
        assert_eq!(store.get(1).unwrap().name, "HLS");
        assert_eq!(store.get(2).unwrap().config, json!({}));

        store
            .update(
                1,
                PackageUpdate {
                    name: Some("HLS 720p".into()),
                    package_type: Some(PackageType::Cmaf),
                    channel_id: Some(None),
                    config: Some(json!({"dvr": true})),
                },
            )
            .unwrap();
        let updated = store.get(1).unwrap();
        assert_eq!(updated.name, "HLS 720p");
        assert_eq!(updated.package_type, PackageType::Cmaf);
        assert_eq!(updated.channel_id, None);
        assert_eq!(updated.config["dvr"], true);

        // Rejected update leaves the package untouched.
        assert!(store
            .update(
                2,
                PackageUpdate {
                    name: Some(" ".into()),
                    ..PackageUpdate::default()
                },
            )
            .is_err());
        assert_eq!(store.get(2).unwrap().name, "RTMP");
        assert_eq!(
            store.update(99, PackageUpdate::default()),
            Err(PackageError::NotFound(99))
        );

        let snapshot = store.snapshot_json();
        assert_eq!(snapshot["next_id"], 2);
        assert_eq!(snapshot["items"][0]["package_type"], "cmaf");
        let mut restored = PackageStore::from_snapshot_json(&snapshot).unwrap();
        assert_eq!(restored, store);
        let id3 = restored.create("MP3", PackageType::Mp3, Some(2), json!({})).unwrap();
        assert_eq!(id3, 3);

        let removed = store.remove(1).unwrap();
        assert_eq!(removed.id, 1);
        assert_eq!(store.remove(1), Err(PackageError::NotFound(1)));
        assert_eq!(store.list().len(), 1);

        // Malformed snapshots are rejected.
        assert!(PackageStore::from_snapshot_json(&json!([])).is_err());
        assert!(PackageStore::from_snapshot_json(&json!({"items": "no"})).is_err());
        assert!(PackageStore::from_snapshot_json(&json!({
            "items": [
                {"id": 1, "name": "A", "package_type": "hls"},
                {"id": 1, "name": "B", "package_type": "dash"}
            ]
        }))
        .is_err());
        assert!(PackageStore::from_snapshot_json(&json!({
            "items": [{"id": 1, "name": "A", "package_type": "bogus"}]
        }))
        .is_err());
    }
}
