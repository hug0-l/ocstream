//! Encoder and encoder-stream model for the clean-room control room.
//!
//! An [`Encoder`] owns an ordered list of [`EncoderStream`]s. Each stream either
//! carries a real video codec (`h264`, `hevc`, `av1`) plus an optional audio
//! codec, or is audio-only (`video_codec = "none"`). Every field is validated
//! before a stream is stored, so an invalid stream never mutates the store.
//!
//! Streams can be added from a built-in [`presets`] table, created as a custom
//! stream, or expanded from every preset at once (`"preset": "*"` / `"all"`).
//! The preset names and values are this project's own and contain no
//! third-party branding.

use std::fmt;

use serde_json::{json, Map, Value};

/// Video codecs accepted by an encoder stream (`"none"` makes it audio-only).
pub const VIDEO_CODECS: [&str; 4] = ["h264", "hevc", "av1", "none"];
/// Audio codecs accepted by an encoder stream.
pub const AUDIO_CODECS: [&str; 5] = ["aac", "opus", "mp3", "ac3", "none"];
/// Rate-control modes.
pub const RATE_CONTROLS: [&str; 3] = ["cbr", "vbr", "crf"];
/// Audio sample rates (Hz).
pub const SAMPLE_RATES: [u32; 4] = [32000, 44100, 48000, 96000];
/// Audio channel counts.
pub const AUDIO_CHANNELS: [u32; 4] = [1, 2, 6, 8];

/// Valid encoder profile identifiers for a given video codec.
pub fn profiles_for(video_codec: &str) -> &'static [&'static str] {
    match video_codec {
        "h264" => &["baseline", "main", "high"],
        "hevc" => &["main", "main10"],
        "av1" => &["main", "main10"],
        _ => &[],
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EncoderError {
    NotFound(String),
    Invalid(String),
}

impl fmt::Display for EncoderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EncoderError::NotFound(message) | EncoderError::Invalid(message) => {
                f.write_str(message)
            }
        }
    }
}

impl std::error::Error for EncoderError {}

/// One configured output stream of an encoder.
#[derive(Debug, Clone, PartialEq)]
pub struct EncoderStream {
    pub id: u32,
    pub name: String,
    pub video_codec: String,
    pub video_profile: String,
    pub width: u32,
    pub height: u32,
    pub framerate: f64,
    pub video_bitrate_kbps: u32,
    pub rate_control: String,
    pub keyframe_interval: u32,
    pub audio_codec: String,
    pub audio_bitrate_kbps: u32,
    pub audio_sample_rate: u32,
    pub audio_channels: u32,
    pub preset: Option<String>,
}

impl EncoderStream {
    /// Audio-only stream (no video codec) using AAC stereo 48 kHz defaults.
    pub fn audio_only(name: &str) -> Self {
        Self {
            id: 0,
            name: name.to_string(),
            video_codec: "none".into(),
            video_profile: String::new(),
            width: 0,
            height: 0,
            framerate: 0.0,
            video_bitrate_kbps: 0,
            rate_control: "cbr".into(),
            keyframe_interval: 0,
            audio_codec: "aac".into(),
            audio_bitrate_kbps: 128,
            audio_sample_rate: 48000,
            audio_channels: 2,
            preset: None,
        }
    }

    /// Whether this stream carries video.
    pub fn has_video(&self) -> bool {
        self.video_codec != "none"
    }

    /// Whether this stream carries audio.
    pub fn has_audio(&self) -> bool {
        self.audio_codec != "none"
    }

    /// JSON view of the stream.
    pub fn to_json(&self) -> Value {
        json!({
            "id": self.id,
            "name": self.name,
            "video_codec": self.video_codec,
            "video_profile": self.video_profile,
            "width": self.width,
            "height": self.height,
            "framerate": self.framerate,
            "video_bitrate_kbps": self.video_bitrate_kbps,
            "rate_control": self.rate_control,
            "keyframe_interval": self.keyframe_interval,
            "audio_codec": self.audio_codec,
            "audio_bitrate_kbps": self.audio_bitrate_kbps,
            "audio_sample_rate": self.audio_sample_rate,
            "audio_channels": self.audio_channels,
            "preset": self.preset,
        })
    }

    /// Validate every field. Returns a human-readable message on the first
    /// invalid field.
    pub fn validate(&self) -> Result<(), String> {
        let name = self.name.trim();
        if name.is_empty() {
            return Err("stream name must not be empty".into());
        }
        if name.chars().count() > 120 {
            return Err("stream name must be at most 120 characters".into());
        }
        if !VIDEO_CODECS.contains(&self.video_codec.as_str()) {
            return Err(format!(
                "video_codec must be one of {} (got '{}')",
                VIDEO_CODECS.join(", "),
                self.video_codec
            ));
        }
        if !AUDIO_CODECS.contains(&self.audio_codec.as_str()) {
            return Err(format!(
                "audio_codec must be one of {} (got '{}')",
                AUDIO_CODECS.join(", "),
                self.audio_codec
            ));
        }
        if self.video_codec == "none" && self.audio_codec == "none" {
            return Err("a stream needs a video codec, an audio codec, or both".into());
        }
        if self.video_codec != "none" {
            let profiles = profiles_for(&self.video_codec);
            if !profiles.contains(&self.video_profile.as_str()) {
                return Err(format!(
                    "video_profile for {} must be one of {} (got '{}')",
                    self.video_codec,
                    profiles.join(", "),
                    self.video_profile
                ));
            }
            if !(16..=7680).contains(&self.width) || self.width % 2 != 0 {
                return Err("width must be an even integer in 16..=7680".into());
            }
            if !(16..=4320).contains(&self.height) || self.height % 2 != 0 {
                return Err("height must be an even integer in 16..=4320".into());
            }
            if !self.framerate.is_finite() || !(1.0..=120.0).contains(&self.framerate) {
                return Err("framerate must be a number in 1..=120".into());
            }
            if !(16..=200_000).contains(&self.video_bitrate_kbps) {
                return Err("video_bitrate_kbps must be an integer in 16..=200000".into());
            }
            if !RATE_CONTROLS.contains(&self.rate_control.as_str()) {
                return Err(format!(
                    "rate_control must be one of {} (got '{}')",
                    RATE_CONTROLS.join(", "),
                    self.rate_control
                ));
            }
            if !(1..=600).contains(&self.keyframe_interval) {
                return Err("keyframe_interval must be an integer in 1..=600".into());
            }
        }
        if self.audio_codec != "none" {
            if !(32..=1024).contains(&self.audio_bitrate_kbps) {
                return Err("audio_bitrate_kbps must be an integer in 32..=1024".into());
            }
            if !SAMPLE_RATES.contains(&self.audio_sample_rate) {
                return Err(format!(
                    "audio_sample_rate must be one of {} (got {})",
                    SAMPLE_RATES
                        .iter()
                        .map(u32::to_string)
                        .collect::<Vec<_>>()
                        .join(", "),
                    self.audio_sample_rate
                ));
            }
            if !AUDIO_CHANNELS.contains(&self.audio_channels) {
                return Err(format!(
                    "audio_channels must be one of {} (got {})",
                    AUDIO_CHANNELS
                        .iter()
                        .map(u32::to_string)
                        .collect::<Vec<_>>()
                        .join(", "),
                    self.audio_channels
                ));
            }
        }
        Ok(())
    }

    /// Parse a stream from JSON (`to_json` shape). Missing fields use sensible
    /// codec-specific defaults; present but invalid fields are rejected.
    pub fn from_json(value: &Value) -> Result<Self, String> {
        let obj = value
            .as_object()
            .ok_or_else(|| "stream must be a JSON object".to_string())?;
        let mut stream = Self::defaults_from_obj(obj)?;
        stream.apply_obj(obj)?;
        stream.validate()?;
        Ok(stream)
    }

    fn defaults_from_obj(obj: &Map<String, Value>) -> Result<Self, String> {
        let name = match obj.get("name") {
            Some(Value::String(text)) => text.trim().to_string(),
            Some(_) => return Err("stream.name must be a string".into()),
            None => return Err("stream.name is required".into()),
        };
        let video_codec = match obj.get("video_codec") {
            None | Some(Value::Null) => "h264".to_string(),
            Some(Value::String(text)) => text.trim().to_ascii_lowercase(),
            Some(_) => return Err("stream.video_codec must be a string".into()),
        };
        let profile = profiles_for(&video_codec)
            .last()
            .copied()
            .unwrap_or("")
            .to_string();
        let audio_codec = match obj.get("audio_codec") {
            None | Some(Value::Null) => "aac".to_string(),
            Some(Value::String(text)) => text.trim().to_ascii_lowercase(),
            Some(_) => return Err("stream.audio_codec must be a string".into()),
        };
        let preset = match obj.get("preset") {
            None | Some(Value::Null) => None,
            Some(Value::String(text)) if text.trim().is_empty() => None,
            Some(Value::String(text)) => Some(text.trim().to_string()),
            Some(_) => return Err("stream.preset must be a string".into()),
        };
        Ok(Self {
            id: 0,
            name,
            video_codec,
            video_profile: profile,
            width: 1920,
            height: 1080,
            framerate: 30.0,
            video_bitrate_kbps: 4000,
            rate_control: "cbr".into(),
            keyframe_interval: 60,
            audio_codec,
            audio_bitrate_kbps: 128,
            audio_sample_rate: 48000,
            audio_channels: 2,
            preset,
        })
    }

    fn apply_obj(&mut self, obj: &Map<String, Value>) -> Result<(), String> {
        if obj.contains_key("video_codec") {
            self.video_profile = profiles_for(&self.video_codec)
                .last()
                .copied()
                .unwrap_or("")
                .to_string();
        }
        if let Some(value) = obj.get("video_profile") {
            self.video_profile = match value {
                Value::Null => String::new(),
                Value::String(text) => text.trim().to_ascii_lowercase(),
                _ => return Err("stream.video_profile must be a string".into()),
            };
        }
        if let Some(value) = obj.get("width") {
            self.width = json_u32(value, "width")?;
        }
        if let Some(value) = obj.get("height") {
            self.height = json_u32(value, "height")?;
        }
        if let Some(value) = obj.get("framerate") {
            self.framerate = match value {
                Value::Number(number) => number
                    .as_f64()
                    .filter(|v| v.is_finite())
                    .ok_or_else(|| "stream.framerate must be a number".to_string())?,
                _ => return Err("stream.framerate must be a number".into()),
            };
        }
        if let Some(value) = obj.get("video_bitrate_kbps") {
            self.video_bitrate_kbps = json_u32(value, "video_bitrate_kbps")?;
        }
        if let Some(value) = obj.get("rate_control") {
            self.rate_control = match value {
                Value::Null => String::new(),
                Value::String(text) => text.trim().to_ascii_lowercase(),
                _ => return Err("stream.rate_control must be a string".into()),
            };
        }
        if let Some(value) = obj.get("keyframe_interval") {
            self.keyframe_interval = json_u32(value, "keyframe_interval")?;
        }
        if let Some(value) = obj.get("audio_bitrate_kbps") {
            self.audio_bitrate_kbps = json_u32(value, "audio_bitrate_kbps")?;
        }
        if let Some(value) = obj.get("audio_sample_rate") {
            self.audio_sample_rate = json_u32(value, "audio_sample_rate")?;
        }
        if let Some(value) = obj.get("audio_channels") {
            self.audio_channels = json_u32(value, "audio_channels")?;
        }
        Ok(())
    }
}

fn json_u32(value: &Value, field: &str) -> Result<u32, String> {
    value
        .as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .ok_or_else(|| format!("stream.{field} must be a non-negative integer"))
}

/// Partial stream update used by `PUT /api/encoders/{id}/streams/{sid}`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StreamPatch {
    pub name: Option<String>,
    pub video_codec: Option<String>,
    pub video_profile: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub framerate: Option<f64>,
    pub video_bitrate_kbps: Option<u32>,
    pub rate_control: Option<String>,
    pub keyframe_interval: Option<u32>,
    pub audio_codec: Option<String>,
    pub audio_bitrate_kbps: Option<u32>,
    pub audio_sample_rate: Option<u32>,
    pub audio_channels: Option<u32>,
    pub preset: Option<Option<String>>,
}

impl StreamPatch {
    /// Parse the fields present in a JSON object. Unknown keys are ignored.
    pub fn from_obj(obj: &Map<String, Value>) -> Result<Self, String> {
        let mut patch = Self::default();
        if let Some(value) = obj.get("name") {
            patch.name = Some(match value {
                Value::String(text) => text.clone(),
                _ => return Err("field 'name' must be a string".into()),
            });
        }
        if let Some(value) = obj.get("video_codec") {
            patch.video_codec = Some(match value {
                Value::String(text) => text.trim().to_ascii_lowercase(),
                _ => return Err("field 'video_codec' must be a string".into()),
            });
        }
        if let Some(value) = obj.get("video_profile") {
            patch.video_profile = Some(match value {
                Value::Null => String::new(),
                Value::String(text) => text.trim().to_ascii_lowercase(),
                _ => return Err("field 'video_profile' must be a string".into()),
            });
        }
        if let Some(value) = obj.get("width") {
            patch.width = Some(json_u32(value, "width")?);
        }
        if let Some(value) = obj.get("height") {
            patch.height = Some(json_u32(value, "height")?);
        }
        if let Some(value) = obj.get("framerate") {
            patch.framerate = Some(match value {
                Value::Number(number) => number
                    .as_f64()
                    .filter(|v| v.is_finite())
                    .ok_or_else(|| "field 'framerate' must be a number".to_string())?,
                _ => return Err("field 'framerate' must be a number".into()),
            });
        }
        if let Some(value) = obj.get("video_bitrate_kbps") {
            patch.video_bitrate_kbps = Some(json_u32(value, "video_bitrate_kbps")?);
        }
        if let Some(value) = obj.get("rate_control") {
            patch.rate_control = Some(match value {
                Value::String(text) => text.trim().to_ascii_lowercase(),
                _ => return Err("field 'rate_control' must be a string".into()),
            });
        }
        if let Some(value) = obj.get("keyframe_interval") {
            patch.keyframe_interval = Some(json_u32(value, "keyframe_interval")?);
        }
        if let Some(value) = obj.get("audio_codec") {
            patch.audio_codec = Some(match value {
                Value::String(text) => text.trim().to_ascii_lowercase(),
                _ => return Err("field 'audio_codec' must be a string".into()),
            });
        }
        if let Some(value) = obj.get("audio_bitrate_kbps") {
            patch.audio_bitrate_kbps = Some(json_u32(value, "audio_bitrate_kbps")?);
        }
        if let Some(value) = obj.get("audio_sample_rate") {
            patch.audio_sample_rate = Some(json_u32(value, "audio_sample_rate")?);
        }
        if let Some(value) = obj.get("audio_channels") {
            patch.audio_channels = Some(json_u32(value, "audio_channels")?);
        }
        if let Some(value) = obj.get("preset") {
            patch.preset = Some(match value {
                Value::Null => None,
                Value::String(text) if text.trim().is_empty() => None,
                Value::String(text) => Some(text.trim().to_string()),
                _ => return Err("field 'preset' must be a string".into()),
            });
        }
        Ok(patch)
    }

    fn apply(&self, stream: &mut EncoderStream) {
        if let Some(name) = &self.name {
            stream.name = name.clone();
        }
        if let Some(codec) = &self.video_codec {
            stream.video_codec = codec.clone();
        }
        if let Some(profile) = &self.video_profile {
            stream.video_profile = profile.clone();
        }
        if let Some(width) = self.width {
            stream.width = width;
        }
        if let Some(height) = self.height {
            stream.height = height;
        }
        if let Some(framerate) = self.framerate {
            stream.framerate = framerate;
        }
        if let Some(bitrate) = self.video_bitrate_kbps {
            stream.video_bitrate_kbps = bitrate;
        }
        if let Some(rate_control) = &self.rate_control {
            stream.rate_control = rate_control.clone();
        }
        if let Some(keyframe) = self.keyframe_interval {
            stream.keyframe_interval = keyframe;
        }
        if let Some(codec) = &self.audio_codec {
            stream.audio_codec = codec.clone();
        }
        if let Some(bitrate) = self.audio_bitrate_kbps {
            stream.audio_bitrate_kbps = bitrate;
        }
        if let Some(rate) = self.audio_sample_rate {
            stream.audio_sample_rate = rate;
        }
        if let Some(channels) = self.audio_channels {
            stream.audio_channels = channels;
        }
        if let Some(preset) = &self.preset {
            stream.preset = preset.clone();
        }
    }
}

/// One configured encoder with its ordered streams.
#[derive(Debug, Clone, PartialEq)]
pub struct Encoder {
    pub id: u32,
    pub name: String,
    pub encoder_type: String,
    pub streams: Vec<EncoderStream>,
}

impl Encoder {
    pub fn to_json(&self) -> Value {
        json!({
            "id": self.id,
            "name": self.name,
            "encoder_type": self.encoder_type,
            "streams": self.streams.iter().map(EncoderStream::to_json).collect::<Vec<_>>(),
        })
    }

    pub fn from_json(value: &Value) -> Result<Self, String> {
        let obj = value
            .as_object()
            .ok_or_else(|| "encoder must be a JSON object".to_string())?;
        let id = obj
            .get("id")
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
            .filter(|n| *n > 0)
            .ok_or_else(|| "encoder.id must be a positive integer".to_string())?;
        let name = normalize_encoder_name(
            obj.get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| "encoder.name is required".to_string())?,
        )?;
        let encoder_type = match obj.get("encoder_type") {
            None | Some(Value::Null) => default_encoder_type(),
            Some(Value::String(text)) => normalize_encoder_type(text)?,
            Some(_) => return Err("encoder.encoder_type must be a string".into()),
        };
        let mut streams = Vec::new();
        if let Some(raw) = obj.get("streams") {
            let items = raw
                .as_array()
                .ok_or_else(|| "encoder.streams must be an array".to_string())?;
            for (index, item) in items.iter().enumerate() {
                let mut stream = EncoderStream::from_json(item)
                    .map_err(|err| format!("encoder.streams[{index}]: {err}"))?;
                stream.id = match item.get("id") {
                    Some(raw_id) => raw_id
                        .as_u64()
                        .and_then(|n| u32::try_from(n).ok())
                        .filter(|n| *n > 0)
                        .ok_or_else(|| {
                            format!("encoder.streams[{index}].id must be a positive integer")
                        })?,
                    None => return Err(format!("encoder.streams[{index}].id is required")),
                };
                if streams.iter().any(|existing: &EncoderStream| existing.id == stream.id) {
                    return Err(format!(
                        "encoder.streams[{index}]: duplicate stream id {}",
                        stream.id
                    ));
                }
                streams.push(stream);
            }
        }
        Ok(Self {
            id,
            name,
            encoder_type,
            streams,
        })
    }
}

fn normalize_encoder_name(name: &str) -> Result<String, String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("encoder name must not be empty".into());
    }
    if trimmed.chars().count() > 120 {
        return Err("encoder name must be at most 120 characters".into());
    }
    Ok(trimmed.to_string())
}

fn default_encoder_type() -> String {
    "software".into()
}

fn normalize_encoder_type(text: &str) -> Result<String, String> {
    let trimmed = text.trim().to_ascii_lowercase();
    match trimmed.as_str() {
        "software" | "hardware" | "custom" => Ok(trimmed),
        _ => Err("encoder_type must be one of software, hardware, custom".into()),
    }
}

/// Built-in stream presets (own values, no third-party names).
pub fn presets() -> Vec<EncoderStream> {
    let mut list = Vec::new();
    let mut push = |name: &str, video: &str, profile: &str, width: u32, height: u32,
                    fps: f64, vbr: u32, rc: &str, gop: u32,
                    audio: &str, abr: u32, rate: u32, channels: u32| {
        list.push(EncoderStream {
            id: 0,
            name: name.to_string(),
            video_codec: video.to_string(),
            video_profile: profile.to_string(),
            width,
            height,
            framerate: fps,
            video_bitrate_kbps: vbr,
            rate_control: rc.to_string(),
            keyframe_interval: gop,
            audio_codec: audio.to_string(),
            audio_bitrate_kbps: abr,
            audio_sample_rate: rate,
            audio_channels: channels,
            preset: Some(name.to_string()),
        });
    };
    push("H.264 1080p30", "h264", "high", 1920, 1080, 30.0, 6000, "cbr", 60, "aac", 128, 48000, 2);
    push("H.264 720p30", "h264", "main", 1280, 720, 30.0, 3500, "cbr", 60, "aac", 128, 48000, 2);
    push("H.264 480p30", "h264", "main", 854, 480, 30.0, 1500, "vbr", 60, "aac", 96, 48000, 2);
    push("HEVC 1080p30", "hevc", "main", 1920, 1080, 30.0, 4500, "cbr", 60, "aac", 128, 48000, 2);
    push("HEVC 2160p30", "hevc", "main10", 3840, 2160, 30.0, 15000, "vbr", 60, "aac", 192, 48000, 2);
    push("AV1 1080p30", "av1", "main", 1920, 1080, 30.0, 3500, "vbr", 120, "opus", 128, 48000, 2);
    push("AV1 720p30", "av1", "main", 1280, 720, 30.0, 2000, "vbr", 120, "opus", 96, 48000, 2);
    push("Audio AAC 128k", "none", "", 0, 0, 0.0, 0, "cbr", 0, "aac", 128, 48000, 2);
    list
}

/// Look up one built-in preset by its exact name.
pub fn preset_by_name(name: &str) -> Option<EncoderStream> {
    presets().into_iter().find(|preset| preset.name == name.trim())
}

/// In-memory encoder collection with monotonic encoder and stream ids.
#[derive(Debug, Clone, PartialEq)]
pub struct EncoderStore {
    items: Vec<Encoder>,
    next_id: u32,
    next_stream_id: u32,
}

impl Default for EncoderStore {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            next_id: 1,
            next_stream_id: 1,
        }
    }
}

impl EncoderStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn list(&self) -> &[Encoder] {
        &self.items
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn get(&self, id: u32) -> Option<&Encoder> {
        self.items.iter().find(|encoder| encoder.id == id)
    }

    fn get_mut(&mut self, id: u32) -> Result<&mut Encoder, EncoderError> {
        self.items
            .iter_mut()
            .find(|encoder| encoder.id == id)
            .ok_or_else(|| EncoderError::NotFound(format!("encoder {id} not found")))
    }

    fn take_stream_id(&mut self) -> Result<u32, EncoderError> {
        let id = self.next_stream_id;
        self.next_stream_id = id
            .checked_add(1)
            .ok_or_else(|| EncoderError::Invalid("stream id space is exhausted".into()))?;
        Ok(id)
    }

    /// Create an encoder; returns its numeric id.
    pub fn create(&mut self, name: &str, encoder_type: &str) -> Result<u32, EncoderError> {
        let name = normalize_encoder_name(name).map_err(EncoderError::Invalid)?;
        let encoder_type = normalize_encoder_type(encoder_type).map_err(EncoderError::Invalid)?;
        let id = self.next_id;
        self.next_id = id
            .checked_add(1)
            .ok_or_else(|| EncoderError::Invalid("encoder id space is exhausted".into()))?;
        self.items.push(Encoder {
            id,
            name,
            encoder_type,
            streams: Vec::new(),
        });
        Ok(id)
    }

    /// Partial update of name / encoder type.
    pub fn update(
        &mut self,
        id: u32,
        name: Option<&str>,
        encoder_type: Option<&str>,
    ) -> Result<&Encoder, EncoderError> {
        let new_name = match name {
            Some(name) => Some(normalize_encoder_name(name).map_err(EncoderError::Invalid)?),
            None => None,
        };
        let new_type = match encoder_type {
            Some(kind) => Some(normalize_encoder_type(kind).map_err(EncoderError::Invalid)?),
            None => None,
        };
        let encoder = self.get_mut(id)?;
        if let Some(name) = new_name {
            encoder.name = name;
        }
        if let Some(kind) = new_type {
            encoder.encoder_type = kind;
        }
        Ok(encoder)
    }

    pub fn remove(&mut self, id: u32) -> Result<Encoder, EncoderError> {
        let pos = self
            .items
            .iter()
            .position(|encoder| encoder.id == id)
            .ok_or_else(|| EncoderError::NotFound(format!("encoder {id} not found")))?;
        Ok(self.items.remove(pos))
    }

    /// Copy an encoder with all of its streams (each copy gets fresh ids).
    pub fn copy(&mut self, id: u32) -> Result<u32, EncoderError> {
        let source = self
            .get(id)
            .cloned()
            .ok_or_else(|| EncoderError::NotFound(format!("encoder {id} not found")))?;
        let base = format!("{} copy", source.name);
        let name: String = if base.chars().count() > 120 {
            base.chars().take(120).collect()
        } else {
            base
        };
        let new_id = self.create(&name, &source.encoder_type)?;
        for stream in source.streams {
            let mut cloned = stream;
            cloned.id = 0;
            cloned.name = format!("{} copy", cloned.name);
            if cloned.name.chars().count() > 120 {
                cloned.name = cloned.name.chars().take(120).collect();
            }
            self.add_stream(new_id, cloned)?;
        }
        Ok(new_id)
    }

    /// Add a validated stream to an encoder; returns the stored stream.
    pub fn add_stream(
        &mut self,
        encoder_id: u32,
        mut stream: EncoderStream,
    ) -> Result<EncoderStream, EncoderError> {
        stream.id = 0;
        stream.validate().map_err(EncoderError::Invalid)?;
        {
            let encoder = self.get(encoder_id).ok_or_else(|| {
                EncoderError::NotFound(format!("encoder {encoder_id} not found"))
            })?;
            if encoder.streams.iter().any(|item| item.name == stream.name) {
                return Err(EncoderError::Invalid(format!(
                    "stream name '{}' is already used on this encoder",
                    stream.name
                )));
            }
        }
        let stream_id = self.take_stream_id()?;
        let encoder = self.get_mut(encoder_id)?;
        stream.id = stream_id;
        encoder.streams.push(stream.clone());
        Ok(stream)
    }

    /// Patch a stream; validation happens on a clone so failure leaves the
    /// stored stream untouched.
    pub fn update_stream(
        &mut self,
        encoder_id: u32,
        stream_id: u32,
        patch: &StreamPatch,
    ) -> Result<EncoderStream, EncoderError> {
        let encoder = self
            .items
            .iter()
            .find(|encoder| encoder.id == encoder_id)
            .ok_or_else(|| EncoderError::NotFound(format!("encoder {encoder_id} not found")))?;
        let mut candidate = encoder
            .streams
            .iter()
            .find(|stream| stream.id == stream_id)
            .cloned()
            .ok_or_else(|| {
                EncoderError::NotFound(format!("stream {stream_id} not found on encoder {encoder_id}"))
            })?;
        patch.apply(&mut candidate);
        candidate.validate().map_err(EncoderError::Invalid)?;
        let encoder = self.get_mut(encoder_id)?;
        if encoder
            .streams
            .iter()
            .any(|item| item.id != stream_id && item.name == candidate.name)
        {
            return Err(EncoderError::Invalid(format!(
                "stream name '{}' is already used on this encoder",
                candidate.name
            )));
        }
        let slot = encoder
            .streams
            .iter_mut()
            .find(|stream| stream.id == stream_id)
            .ok_or_else(|| EncoderError::NotFound(format!("stream {stream_id} not found")))?;
        *slot = candidate.clone();
        Ok(candidate)
    }

    pub fn remove_stream(
        &mut self,
        encoder_id: u32,
        stream_id: u32,
    ) -> Result<EncoderStream, EncoderError> {
        let encoder = self.get_mut(encoder_id)?;
        let pos = encoder
            .streams
            .iter()
            .position(|stream| stream.id == stream_id)
            .ok_or_else(|| EncoderError::NotFound(format!("stream {stream_id} not found")))?;
        Ok(encoder.streams.remove(pos))
    }

    /// Duplicate one stream on the same encoder.
    pub fn copy_stream(&mut self, encoder_id: u32, stream_id: u32) -> Result<EncoderStream, EncoderError> {
        let source = self
            .get(encoder_id)
            .and_then(|encoder| encoder.streams.iter().find(|stream| stream.id == stream_id))
            .cloned()
            .ok_or_else(|| EncoderError::NotFound(format!("stream {stream_id} not found")))?;
        let mut cloned = source;
        cloned.id = 0;
        let base = format!("{} copy", cloned.name);
        cloned.name = if base.chars().count() > 120 {
            base.chars().take(120).collect()
        } else {
            base
        };
        self.add_stream(encoder_id, cloned)
    }

    /// Persistable snapshot: `{"next_id", "next_stream_id", "items"}`.
    pub fn snapshot_json(&self) -> Value {
        let items: Vec<Value> = self.items.iter().map(Encoder::to_json).collect();
        json!({
            "next_id": self.next_id,
            "next_stream_id": self.next_stream_id,
            "items": items,
        })
    }

    /// Restore a store from [`Self::snapshot_json`] output. Unknown fields are
    /// ignored; ids are preserved and `next_*` stays monotonic.
    pub fn from_snapshot_json(value: &Value) -> Result<Self, String> {
        let obj = value
            .as_object()
            .ok_or_else(|| "encoders must be a JSON object".to_string())?;
        let items = match obj.get("items") {
            Some(Value::Array(items)) => items,
            Some(_) => return Err("encoders.items must be an array".into()),
            None => return Err("encoders.items is required".into()),
        };
        let mut store = EncoderStore::new();
        let mut max_id = 0u32;
        let mut max_stream_id = 0u32;
        for (index, item) in items.iter().enumerate() {
            let encoder =
                Encoder::from_json(item).map_err(|err| format!("encoders.items[{index}]: {err}"))?;
            if store.get(encoder.id).is_some() {
                return Err(format!(
                    "encoders.items[{index}]: duplicate encoder id {}",
                    encoder.id
                ));
            }
            max_id = max_id.max(encoder.id);
            for stream in &encoder.streams {
                max_stream_id = max_stream_id.max(stream.id);
            }
            store.items.push(encoder);
        }
        let parse_next = |key: &str| -> Result<Option<u32>, String> {
            match obj.get(key) {
                None | Some(Value::Null) => Ok(None),
                Some(raw) => raw
                    .as_u64()
                    .and_then(|n| u32::try_from(n).ok())
                    .map(Some)
                    .ok_or_else(|| format!("encoders.{key} must be a non-negative integer")),
            }
        };
        store.next_id = parse_next("next_id")?
            .unwrap_or(0)
            .max(max_id.saturating_add(1))
            .max(1);
        store.next_stream_id = parse_next("next_stream_id")?
            .unwrap_or(0)
            .max(max_stream_id.saturating_add(1))
            .max(1);
        Ok(store)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stream(name: &str) -> EncoderStream {
        let mut stream = EncoderStream::from_json(&json!({"name": name})).unwrap();
        stream.id = 0;
        stream
    }

    #[test]
    fn presets_are_valid_and_unique() {
        let list = presets();
        assert!(list.len() >= 7);
        let mut names = std::collections::BTreeSet::new();
        for preset in &list {
            preset.validate().unwrap_or_else(|err| panic!("{}: {err}", preset.name));
            assert!(names.insert(preset.name.clone()), "duplicate preset {}", preset.name);
            assert_eq!(preset.preset.as_deref(), Some(preset.name.as_str()));
            assert!(preset_by_name(&preset.name).is_some());
        }
        assert!(preset_by_name("does-not-exist").is_none());
    }

    #[test]
    fn stream_validation_covers_codecs_and_ranges() {
        // Every codec accepts its documented profile.
        for (codec, profile) in [("h264", "high"), ("hevc", "main10"), ("av1", "main")] {
            let mut s = stream("ok");
            s.video_codec = codec.into();
            s.video_profile = profile.into();
            s.validate().unwrap();
        }
        let mut bad = stream("bad");
        bad.video_codec = "vp8".into();
        assert!(bad.validate().unwrap_err().contains("video_codec"));
        let mut bad = stream("bad");
        bad.video_profile = "high".into(); // h264 ok
        bad.video_codec = "hevc".into(); // high is not a hevc profile
        assert!(bad.validate().unwrap_err().contains("video_profile"));
        let mut bad = stream("bad");
        bad.width = 1919;
        assert!(bad.validate().unwrap_err().contains("width"));
        let mut bad = stream("bad");
        bad.height = 99999;
        assert!(bad.validate().unwrap_err().contains("height"));
        let mut bad = stream("bad");
        bad.framerate = 240.0;
        assert!(bad.validate().unwrap_err().contains("framerate"));
        let mut bad = stream("bad");
        bad.video_bitrate_kbps = 1;
        assert!(bad.validate().unwrap_err().contains("video_bitrate_kbps"));
        let mut bad = stream("bad");
        bad.rate_control = "crf2".into();
        assert!(bad.validate().unwrap_err().contains("rate_control"));
        let mut bad = stream("bad");
        bad.keyframe_interval = 0;
        assert!(bad.validate().unwrap_err().contains("keyframe_interval"));
        let mut bad = stream("bad");
        bad.audio_codec = "pcm".into();
        assert!(bad.validate().unwrap_err().contains("audio_codec"));
        let mut bad = stream("bad");
        bad.audio_bitrate_kbps = 8;
        assert!(bad.validate().unwrap_err().contains("audio_bitrate_kbps"));
        let mut bad = stream("bad");
        bad.audio_sample_rate = 12345;
        assert!(bad.validate().unwrap_err().contains("audio_sample_rate"));
        let mut bad = stream("bad");
        bad.audio_channels = 3;
        assert!(bad.validate().unwrap_err().contains("audio_channels"));
        let mut bad = stream("ok");
        bad.name = "  ".into();
        assert!(bad.validate().unwrap_err().contains("name"));
        // Audio-only is valid; neither video nor audio is rejected.
        let mut audio = EncoderStream::audio_only("audio");
        audio.validate().unwrap();
        audio.audio_codec = "none".into();
        assert!(audio.validate().unwrap_err().contains("both"));
    }

    #[test]
    fn store_crud_copy_streams_and_snapshot_round_trip() {
        let mut store = EncoderStore::new();
        let id = store.create(" Main Encoder ", " software ").unwrap();
        assert_eq!(id, 1);
        assert!(store.create("   ", "software").is_err());
        assert!(store.create("Bad type", "quantum").is_err());
        store.update(1, Some("Main A"), Some("hardware")).unwrap();
        let s1 = store.add_stream(1, stream("Program 1080p")).unwrap();
        let s2 = store.add_stream(1, stream("Program 720p")).unwrap();
        assert_eq!(s1.id, 1);
        assert_eq!(s2.id, 2);
        assert!(store.add_stream(1, stream("Program 720p")).is_err());

        let copy = store.copy_stream(1, 1).unwrap();
        assert_eq!(copy.name, "Program 1080p copy");
        assert_eq!(copy.id, 3);

        let patch = StreamPatch::from_obj(
            json!({"video_codec":"av1","video_profile":"main10","audio_codec":"opus","audio_channels":6})
                .as_object()
                .unwrap(),
        )
        .unwrap();
        let updated = store.update_stream(1, 2, &patch).unwrap();
        assert_eq!(updated.video_codec, "av1");
        assert_eq!(updated.audio_channels, 6);
        assert_eq!(updated.name, "Program 720p");

        let before = store.get(1).unwrap().clone();
        let bad = StreamPatch::from_obj(json!({"width": 3}).as_object().unwrap()).unwrap();
        assert!(store.update_stream(1, 1, &bad).is_err());
        assert_eq!(store.get(1).unwrap(), &before, "failed patch must not mutate");

        store.remove_stream(1, 3).unwrap();
        assert_eq!(store.get(1).unwrap().streams.len(), 2);

        let copy_id = store.copy(1).unwrap();
        assert_eq!(copy_id, 2);
        let copied = store.get(2).unwrap();
        assert_eq!(copied.name, "Main A copy");
        assert_eq!(copied.streams.len(), 2);
        assert_ne!(copied.streams[0].id, 1, "copied streams get fresh ids");

        let snapshot = store.snapshot_json();
        let restored = EncoderStore::from_snapshot_json(&snapshot).unwrap();
        assert_eq!(restored, store);
        let next = restored.get(2).unwrap().streams.iter().map(|s| s.id).max().unwrap();
        assert!(next >= 4);

        store.remove(1).unwrap();
        assert!(store.get(1).is_none());
        assert!(store.remove(99).is_err());
        assert!(store.update(99, Some("x"), None).is_err());
    }
}
