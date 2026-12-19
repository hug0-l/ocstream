//! WebSocket command protocol core for OpenCapture Stream.
//!
//! Command names follow the evidence table `livestream-ws-command-fields.tsv` (for example
//! `GetChannels`, `GetChannel`, `AddChannel`, `RemoveChannel`, `DescribeChannel`,
//! `SubscribeChannels`, `SyncAndGetChannel`, `RequestChannelPreview`,
//! `GetLiveStreamVersion`).  Envelope (evidence): request
//! `{command, data, context?, identifier}`; reply `{command, identifier, data}`.
use serde_json::{json, Map, Value};

use crate::captions::{self, CaptionCue};
use crate::channel::{ChannelDetails, ChannelUpdate};
use crate::encoders::{self, Encoder, EncoderStream, StreamPatch};
use crate::http::AppState;
use crate::packages::{self, PackageType, PackageUpdate, VariantUpdate};
use crate::store::{self, ProgramPatch, ScheduledChannel, SourcePatch};

/// Deterministic own user id (not a vendor value).
pub const ADMIN_USER_ID: &str = "00000000-0000-4000-8000-00000000000a";

fn reply(command: &str, identifier: &Value, data: Value) -> Value {
    json!({ "command": command, "identifier": identifier.clone(), "data": data })
}

fn error_reply(command: &str, identifier: &Value, description: &str) -> Value {
    reply(command, identifier, json!({ "Description": description }))
}

fn value_id(data: &Value) -> Option<u32> {
    let v = data.get("value")?;
    v.as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .or_else(|| v.as_str().and_then(|s| s.parse::<u32>().ok()))
}

fn entity_id(data: &Value) -> Option<u32> {
    if let Some(id) = value_id(data) {
        return Some(id);
    }
    for key in [
        "Id",
        "id",
        "ChannelId",
        "channel_id",
        "SourceId",
        "source_id",
    ] {
        if let Some(v) = data.get(key) {
            if let Some(n) = v.as_u64().and_then(|n| u32::try_from(n).ok()) {
                return Some(n);
            }
            if let Some(s) = v.as_str().and_then(|s| s.parse::<u32>().ok()) {
                return Some(s);
            }
        }
    }
    None
}

/// Entity id for package commands. Unlike [`entity_id`] this does not treat
/// `ChannelId` as the entity id, because packages carry a separate optional
/// `ChannelId` field that UpdatePackage may change on its own.
fn package_id(data: &Value) -> Option<u32> {
    if let Some(id) = value_id(data) {
        return Some(id);
    }
    for key in ["Id", "id", "PackageId", "package_id"] {
        if let Some(v) = data.get(key) {
            if let Some(n) = v.as_u64().and_then(|n| u32::try_from(n).ok()) {
                return Some(n);
            }
            if let Some(s) = v.as_str().and_then(|s| s.parse::<u32>().ok()) {
                return Some(s);
            }
        }
    }
    None
}

fn str_field<'a>(data: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter()
        .find_map(|k| data.get(*k).and_then(Value::as_str))
}

/// Parse optional encode-policy fields (`Encode`/`encode` object or top-level
/// codec/prefer/force_gpu/threads keys) from a protocol data payload.
fn parse_data_encode(data: &Value) -> Result<Option<crate::hwaccel::EncodeOptions>, String> {
    if let Some(v) = data.get("Encode").or_else(|| data.get("encode")) {
        return match v {
            Value::Null => Ok(None),
            Value::Object(map) => crate::hwaccel::EncodeOptions::from_json(map).map(Some),
            _ => Err("encode must be an object".into()),
        };
    }
    let Some(obj) = data.as_object() else { return Ok(None) };
    let mut policy = serde_json::Map::new();
    for key in ["codec", "prefer", "force_gpu", "threads", "filter_threads", "bitrate", "low_priority", "encoder", "device", "gpu"] {
        if let Some(v) = obj.get(key) {
            policy.insert(key.to_string(), v.clone());
        }
    }
    if policy.is_empty() {
        Ok(None)
    } else {
        crate::hwaccel::EncodeOptions::from_json(&policy).map(Some)
    }
}

/// Read an optional string field from flexible key aliases. Returns `Ok(None)`
/// when no alias is present.
fn optional_data_string(data: &Value, keys: &[&str]) -> Result<Option<String>, String> {
    for key in keys {
        if let Some(value) = data.get(*key) {
            return match value {
                Value::String(text) => Ok(Some(text.clone())),
                Value::Null => Ok(Some(String::new())),
                _ => Err(format!("field '{key}' must be a string")),
            };
        }
    }
    Ok(None)
}

/// Read an optional string-or-number field from flexible key aliases.
///
/// The specimen identifies programs by a numeric id in some clients and by a
/// name string in others, so both are accepted and normalized to text.
fn optional_data_id_string(data: &Value, keys: &[&str]) -> Result<Option<String>, String> {
    for key in keys {
        if let Some(value) = data.get(*key) {
            return match value {
                Value::String(text) => Ok(Some(text.clone())),
                Value::Number(number) => Ok(Some(number.to_string())),
                Value::Null => Ok(Some(String::new())),
                _ => Err(format!("field '{key}' must be a string or number")),
            };
        }
    }
    Ok(None)
}

fn optional_data_bool(data: &Value, keys: &[&str]) -> Result<Option<bool>, String> {
    for key in keys {
        if let Some(value) = data.get(*key) {
            return match value {
                Value::Bool(flag) => Ok(Some(*flag)),
                Value::Null => Ok(Some(false)),
                _ => Err(format!("field '{key}' must be a boolean")),
            };
        }
    }
    Ok(None)
}

fn pick_value<'a>(data: &'a Value, keys: &[&str]) -> Option<&'a Value> {
    keys.iter().find_map(|key| data.get(*key))
}

fn data_u32(data: &Value, keys: &[&str]) -> Option<u32> {
    pick_value(data, keys).and_then(|value| {
        value
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .or_else(|| value.as_str().and_then(|text| text.trim().parse::<u32>().ok()))
    })
}

fn data_usize(data: &Value, keys: &[&str]) -> Option<usize> {
    pick_value(data, keys).and_then(|value| {
        value
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .or_else(|| value.as_str().and_then(|text| text.trim().parse::<usize>().ok()))
    })
}

fn encoder_ref(data: &Value) -> Option<u32> {
    data_u32(
        data,
        &["EncoderId", "encoder_id", "Encoder", "encoder", "value", "Id", "id"],
    )
}

fn stream_ref(data: &Value) -> Option<u32> {
    data_u32(
        data,
        &["StreamId", "stream_id", "Stream", "stream", "value", "Id", "id"],
    )
}

fn variant_ref(data: &Value) -> Option<u32> {
    data_u32(
        data,
        &["VariantId", "variant_id", "Variant", "variant", "value", "Id", "id"],
    )
}

fn program_ref(data: &Value) -> Option<u32> {
    data_u32(
        data,
        &["ProgramId", "program_id", "Program", "program", "value", "Id", "id"],
    )
}

fn rendition_ref(data: &Value) -> Option<usize> {
    data_usize(
        data,
        &["RenditionIndex", "rendition_index", "Rendition", "rendition", "Index", "index"],
    )
}

fn segment_ref(data: &Value) -> Option<usize> {
    data_usize(
        data,
        &["SegmentIndex", "segment_index", "Segment", "segment", "Index", "index"],
    )
}

fn material_ref(data: &Value) -> Option<usize> {
    data_usize(
        data,
        &["MaterialIndex", "material_index", "Material", "material", "Index", "index"],
    )
}

/* ---------- Extended protocol helpers: captions / encoders / variants / program depth ---------- */

fn default_condition() -> Value {
    json!({ "type": "manual", "value": "", "offset_ms": 0 })
}

fn default_segment(name: &str) -> Value {
    json!({
        "name": name,
        "start_condition": default_condition(),
        "end_condition": default_condition(),
        "materials": [],
    })
}

fn structured_segment(value: &Value, index: usize) -> Value {
    let mut segment = match value {
        Value::Object(obj) => obj.clone(),
        _ => Map::new(),
    };
    let name = segment
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("Segment {}", index + 1));
    segment.insert("name".into(), Value::String(name));
    if !segment.contains_key("start_condition") {
        segment.insert("start_condition".into(), default_condition());
    }
    if !segment.contains_key("end_condition") {
        segment.insert("end_condition".into(), default_condition());
    }
    if !segment.get("materials").is_some_and(Value::is_array) {
        segment.insert("materials".into(), Value::Array(Vec::new()));
    }
    Value::Object(segment)
}

fn structured_rendition(value: &Value, index: usize) -> Value {
    let base_name = match value {
        Value::String(text) if !text.trim().is_empty() => text.trim().to_string(),
        Value::Object(obj) => obj
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("Rendition {}", index + 1)),
        _ => format!("Rendition {}", index + 1),
    };
    let mut rendition = match value {
        Value::Object(obj) => obj.clone(),
        _ => Map::new(),
    };
    rendition.insert("name".into(), Value::String(base_name));
    let tracks = rendition
        .get("audio_tracks")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    rendition.insert("audio_tracks".into(), Value::Array(tracks));
    // Object renditions keep an explicitly empty `segments` array; string
    // renditions (legacy shorthand) and objects without `segments` receive one
    // default primary segment.
    let explicit_segments = matches!(value, Value::Object(_)) && rendition.contains_key("segments");
    let segments: Vec<Value> = if explicit_segments {
        rendition
            .get("segments")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
            .iter()
            .enumerate()
            .map(|(i, segment)| structured_segment(segment, i))
            .collect()
    } else {
        vec![default_segment("Primary Segment")]
    };
    rendition.insert("segments".into(), Value::Array(segments));
    Value::Object(rendition)
}

fn structured_renditions(program: &crate::store::Program) -> Vec<Value> {
    program
        .renditions
        .iter()
        .enumerate()
        .map(|(index, rendition)| structured_rendition(rendition, index))
        .collect()
}

fn load_program_renditions(state: &AppState, program_id: u32) -> Result<(Value, Vec<Value>), String> {
    let program = state
        .programs
        .get(program_id)
        .ok_or_else(|| format!("program {program_id} not found"))?;
    let json = program.to_json();
    Ok((json, structured_renditions(program)))
}

fn save_program_renditions(
    state: &mut AppState,
    program_id: u32,
    renditions: Vec<Value>,
) -> Result<Value, String> {
    state
        .programs
        .update(
            program_id,
            ProgramPatch {
                renditions: Some(renditions),
                ..Default::default()
            },
        )
        .map(|program| program.to_json())
        .map_err(|err| err.to_string())
}

fn rendition_mut<'a>(
    renditions: &'a mut [Value],
    index: usize,
) -> Result<&'a mut Map<String, Value>, String> {
    renditions
        .get_mut(index)
        .and_then(Value::as_object_mut)
        .ok_or_else(|| format!("rendition index {index} is out of range"))
}

fn segments_of<'a>(rendition: &'a mut Map<String, Value>) -> Result<&'a mut Vec<Value>, String> {
    rendition
        .get_mut("segments")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| "rendition has no segments array".to_string())
}

fn segment_mut<'a>(
    rendition: &'a mut Map<String, Value>,
    index: usize,
) -> Result<&'a mut Map<String, Value>, String> {
    segments_of(rendition)?
        .get_mut(index)
        .and_then(Value::as_object_mut)
        .ok_or_else(|| format!("segment index {index} is out of range"))
}

fn materials_of<'a>(segment: &'a mut Map<String, Value>) -> Result<&'a mut Vec<Value>, String> {
    segment
        .get_mut("materials")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| "segment has no materials array".to_string())
}

fn normalize_condition_lenient(raw: &Value) -> Result<Value, String> {
    let mapped = match raw {
        Value::Object(obj) => {
            let mut map = obj.clone();
            if !map.contains_key("type") {
                if let Some(value) = map.remove("Type") {
                    map.insert("type".into(), value);
                }
            }
            if !map.contains_key("value") {
                if let Some(value) = map.remove("Value") {
                    map.insert("value".into(), value);
                }
            }
            if !map.contains_key("offset_ms") {
                if let Some(value) = map.remove("OffsetMs").or_else(|| map.remove("Offset")) {
                    map.insert("offset_ms".into(), value);
                }
            }
            Value::Object(map)
        }
        other => other.clone(),
    };
    crate::http::normalize_condition(&mapped, "Condition")
}

fn condition_from_data(data: &Value) -> Result<Value, String> {
    if let Some(raw) = pick_value(data, &["Condition", "condition"]) {
        return normalize_condition_lenient(raw);
    }
    let mut map = Map::new();
    if let Some(kind) = str_field(data, &["Type", "type", "ConditionType", "condition_type"]) {
        map.insert("type".into(), Value::String(kind.trim().to_string()));
    }
    if let Some(value) = pick_value(data, &["Value", "value"]) {
        if !value.is_null() {
            map.insert("value".into(), value.clone());
        }
    }
    if let Some(offset) = pick_value(data, &["OffsetMs", "offset_ms", "Offset", "offset"]) {
        map.insert("offset_ms".into(), offset.clone());
    }
    normalize_condition_lenient(&Value::Object(map))
}

fn normalize_audio_tracks_lenient(raw: &Value) -> Result<Vec<Value>, String> {
    let items = raw
        .as_array()
        .ok_or_else(|| "field 'AudioTracks' must be an array".to_string())?;
    let mut mapped = Vec::with_capacity(items.len());
    for item in items {
        let mut object = match item {
            Value::Object(obj) => obj.clone(),
            _ => {
                return Err("AudioTracks entries must be JSON objects".into());
            }
        };
        for (canonical, aliases) in [
            ("name", &["Name", "Title"][..]),
            ("language", &["Language", "Lang"][..]),
            ("channels", &["Channels"][..]),
            ("description", &["Description"][..]),
        ] {
            if !object.contains_key(canonical) {
                if let Some(value) = aliases.iter().find_map(|key| object.get(*key)).cloned() {
                    object.insert(canonical.into(), value);
                }
            }
            for alias in aliases {
                object.remove(*alias);
            }
        }
        mapped.push(Value::Object(object));
    }
    crate::http::normalize_audio_tracks(&Value::Array(mapped))
}

fn apply_material_patch(map: &mut Map<String, Value>, data: &Value) -> Result<(), String> {
    if let Some(Value::Object(patch)) = pick_value(data, &["Material", "material"]) {
        for (key, value) in patch {
            map.insert(key.clone(), value.clone());
        }
    }
    if let Some(name) = str_field(data, &["Name", "name"]) {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err("material name must not be empty".into());
        }
        map.insert("name".into(), Value::String(trimmed.to_string()));
    }
    if let Some(kind) = str_field(data, &["Kind", "kind"]) {
        let trimmed = kind.trim().to_ascii_lowercase();
        if trimmed.is_empty() {
            return Err("material kind must not be empty".into());
        }
        map.insert("kind".into(), Value::String(trimmed));
    }
    for (key, aliases) in [
        ("resource", &["Resource", "resource"][..]),
        ("label", &["Label", "label"][..]),
    ] {
        if let Some(value) = pick_value(data, aliases) {
            match value {
                Value::String(text) => {
                    map.insert(key.into(), Value::String(text.clone()));
                }
                Value::Null => {
                    map.insert(key.into(), Value::String(String::new()));
                }
                _ => return Err(format!("material {key} must be a string")),
            }
        }
    }
    for (key, aliases) in [
        ("x", &["x", "X"][..]),
        ("y", &["y", "Y"][..]),
        ("width", &["width", "Width"][..]),
        ("height", &["height", "Height"][..]),
        ("opacity", &["opacity", "Opacity"][..]),
        ("z", &["z", "Z", "z_order", "ZOrder"][..]),
    ] {
        if let Some(value) = pick_value(data, aliases) {
            if value.is_null() {
                continue;
            }
            if !value.is_number() {
                return Err(format!("material {key} must be a number"));
            }
            map.insert(key.into(), value.clone());
        }
    }
    Ok(())
}

fn material_from_data(data: &Value) -> Result<Value, String> {
    let mut map = Map::new();
    apply_material_patch(&mut map, data)?;
    let name = map
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    if name.is_empty() {
        return Err("material name is required".into());
    }
    map.insert("name".into(), Value::String(name.to_string()));
    let kind = map
        .get("kind")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|kind| !kind.is_empty())
        .unwrap_or("image")
        .to_string();
    map.insert("kind".into(), Value::String(kind));
    for (key, default) in [
        ("resource", json!("")),
        ("label", json!("")),
        ("x", json!(10.0)),
        ("y", json!(10.0)),
        ("width", json!(40.0)),
        ("height", json!(30.0)),
        ("opacity", json!(1.0)),
        ("z", json!(0)),
    ] {
        if !map.contains_key(key) {
            map.insert(key.into(), default);
        }
    }
    Ok(Value::Object(map))
}

fn stream_patch_from_data(data: &Value) -> Result<StreamPatch, String> {
    let mut map = Map::new();
    for (canonical, aliases) in [
        ("name", &["name", "Name"][..]),
        ("video_codec", &["video_codec", "VideoCodec"][..]),
        ("video_profile", &["video_profile", "VideoProfile"][..]),
        ("width", &["width", "Width"][..]),
        ("height", &["height", "Height"][..]),
        ("framerate", &["framerate", "Framerate", "FrameRate"][..]),
        ("video_bitrate_kbps", &["video_bitrate_kbps", "VideoBitrateKbps", "VideoBitrate", "video_bitrate"][..]),
        ("rate_control", &["rate_control", "RateControl"][..]),
        ("keyframe_interval", &["keyframe_interval", "KeyframeInterval", "Keyframe"][..]),
        ("audio_codec", &["audio_codec", "AudioCodec"][..]),
        ("audio_bitrate_kbps", &["audio_bitrate_kbps", "AudioBitrateKbps", "AudioBitrate", "audio_bitrate"][..]),
        ("audio_sample_rate", &["audio_sample_rate", "AudioSampleRate", "SampleRate"][..]),
        ("audio_channels", &["audio_channels", "AudioChannels", "Channels"][..]),
        ("preset", &["preset", "Preset"][..]),
    ] {
        if let Some(value) = pick_value(data, aliases) {
            map.insert(canonical.to_string(), value.clone());
        }
    }
    StreamPatch::from_obj(&map)
}

fn encoder_stream_from_data(data: &Value) -> Result<EncoderStream, String> {
    let mut map = Map::new();
    for (canonical, aliases) in [
        ("name", &["name", "Name"][..]),
        ("video_codec", &["video_codec", "VideoCodec"][..]),
        ("video_profile", &["video_profile", "VideoProfile"][..]),
        ("width", &["width", "Width"][..]),
        ("height", &["height", "Height"][..]),
        ("framerate", &["framerate", "Framerate", "FrameRate"][..]),
        ("video_bitrate_kbps", &["video_bitrate_kbps", "VideoBitrateKbps", "VideoBitrate", "video_bitrate"][..]),
        ("rate_control", &["rate_control", "RateControl"][..]),
        ("keyframe_interval", &["keyframe_interval", "KeyframeInterval", "Keyframe"][..]),
        ("audio_codec", &["audio_codec", "AudioCodec"][..]),
        ("audio_bitrate_kbps", &["audio_bitrate_kbps", "AudioBitrateKbps", "AudioBitrate", "audio_bitrate"][..]),
        ("audio_sample_rate", &["audio_sample_rate", "AudioSampleRate", "SampleRate"][..]),
        ("audio_channels", &["audio_channels", "AudioChannels", "Channels"][..]),
        ("preset", &["preset", "Preset"][..]),
    ] {
        if let Some(value) = pick_value(data, aliases) {
            if !value.is_null() {
                map.insert(canonical.to_string(), value.clone());
            }
        }
    }
    EncoderStream::from_json(&Value::Object(map))
}

fn encoder_streams_json(state: &AppState, encoder_id: u32) -> (Vec<Value>, Value) {
    match state.encoders.get(encoder_id) {
        Some(encoder) => (
            encoder
                .streams
                .iter()
                .map(EncoderStream::to_json)
                .collect(),
            encoder.to_json(),
        ),
        None => (Vec::new(), Value::Null),
    }
}

fn stream_reply(state: &AppState, encoder_id: u32, stream: &EncoderStream) -> Value {
    let (streams, encoder) = encoder_streams_json(state, encoder_id);
    json!({
        "value": stream.id.to_string(),
        "Stream": stream.to_json(),
        "Streams": streams,
        "Encoder": encoder,
    })
}

fn add_preset_stream(state: &mut AppState, encoder_id: u32, preset_name: &str) -> Result<Value, String> {
    let name = preset_name.trim();
    let lower = name.to_ascii_lowercase();
    if name == "*" || matches!(lower.as_str(), "all" | "all-presets" | "all_presets") {
        return add_all_presets(state, encoder_id);
    }
    let Some(preset) = encoders::preset_by_name(name) else {
        return Err(format!("preset '{name}' not found"));
    };
    let stream = state
        .encoders
        .add_stream(encoder_id, preset)
        .map_err(|err| err.to_string())?;
    Ok(stream_reply(state, encoder_id, &stream))
}

fn add_all_presets(state: &mut AppState, encoder_id: u32) -> Result<Value, String> {
    let all = encoders::presets();
    {
        let encoder = state
            .encoders
            .get(encoder_id)
            .ok_or_else(|| format!("encoder {encoder_id} not found"))?;
        for preset in &all {
            if encoder.streams.iter().any(|stream| stream.name == preset.name) {
                return Err(format!(
                    "stream name '{}' is already used on this encoder",
                    preset.name
                ));
            }
        }
    }
    let mut added = Vec::with_capacity(all.len());
    for preset in all {
        added.push(
            state
                .encoders
                .add_stream(encoder_id, preset)
                .map_err(|err| err.to_string())?,
        );
    }
    let (_, encoder) = encoder_streams_json(state, encoder_id);
    Ok(json!({
        "Added": added.len(),
        "Streams": added.iter().map(EncoderStream::to_json).collect::<Vec<_>>(),
        "Encoder": encoder,
    }))
}

fn variant_reply(state: &AppState, package_id: u32, variant: &packages::PackageVariant) -> Value {
    let package = state
        .packages
        .get(package_id)
        .map(|pkg| pkg.to_json())
        .unwrap_or(Value::Null);
    json!({
        "value": variant.id.to_string(),
        "Variant": variant.to_json(),
        "Package": package,
    })
}

fn reorder_values(list: &mut Vec<Value>, data: &Value) -> Result<(), String> {
    if let Some(Value::Array(order)) = pick_value(data, &["Order", "order"]) {
        let mut indexes = Vec::with_capacity(order.len());
        for item in order {
            let index = item
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .ok_or_else(|| "Order entries must be non-negative integers".to_string())?;
            if index >= list.len() {
                return Err(format!("Order index {index} is out of range"));
            }
            indexes.push(index);
        }
        let mut sorted = indexes.clone();
        sorted.sort_unstable();
        sorted.dedup();
        if indexes.len() != list.len() || sorted.len() != list.len() {
            return Err("Order must list every index exactly once".into());
        }
        let original = list.clone();
        for (slot, &source) in indexes.iter().enumerate() {
            list[slot] = original[source].clone();
        }
        return Ok(());
    }
    if let (Some(from), Some(to)) = (
        data_usize(data, &["From", "from", "FromIndex", "from_index"]),
        data_usize(data, &["To", "to", "ToIndex", "to_index"]),
    ) {
        if from >= list.len() || to >= list.len() {
            return Err(format!(
                "From/To indexes must be in 0..{}",
                list.len().saturating_sub(1)
            ));
        }
        let item = list.remove(from);
        list.insert(to, item);
        return Ok(());
    }
    Err("provide Order (full index permutation) or From/To indexes".into())
}

/// Extended command dispatch for captions, encoders/streams, package variants
/// and program-depth entities (programs, renditions, segments, materials,
/// audio tracks and trigger conditions). Returns `None` for command names that
/// are not part of this extended set.
fn extended_command(state: &mut AppState, c: &str, data: &Value) -> Option<Result<Value, String>> {
    let result: Result<Value, String> = match c {
        /* ---------- Encoders ---------- */
        "GetEncoders" | "GetEncoderInventory" => {
            let encoders_json: Vec<Value> = state
                .encoders
                .list()
                .iter()
                .map(Encoder::to_json)
                .collect();
            let presets_json: Vec<Value> = encoders::presets()
                .iter()
                .map(EncoderStream::to_json)
                .collect();
            Ok(json!({ "Encoders": encoders_json, "Presets": presets_json }))
        }
        "GetEncoder" => {
            let Some(id) = encoder_ref(data) else {
                return Some(Err("encoder id is required".into()));
            };
            let encoder = match state.encoders.get(id) {
                Some(encoder) => encoder,
                None => return Some(Err(format!("encoder {id} not found"))),
            };
            Ok(json!({ "Encoder": encoder.to_json() }))
        }
        "DescribeEncoder" => {
            let Some(id) = encoder_ref(data) else {
                return Some(Err("encoder id is required".into()));
            };
            let encoder = match state.encoders.get(id) {
                Some(encoder) => encoder,
                None => return Some(Err(format!("encoder {id} not found"))),
            };
            Ok(json!({
                "Name": encoder.name,
                "Description": encoder.encoder_type,
                "Parameters": [],
                "ParameterSelections": [],
                "Categories": [],
                "Encoder": encoder.to_json(),
            }))
        }
        "AddEncoder" => {
            let Some(name) = str_field(data, &["Name", "name"]) else {
                return Some(Err("field 'Name' is required".into()));
            };
            let kind = str_field(data, &["EncoderType", "encoder_type", "Type", "type"])
                .unwrap_or("software");
            match state.encoders.create(name, kind) {
                Ok(id) => {
                    let encoder = state
                        .encoders
                        .get(id)
                        .map(Encoder::to_json)
                        .unwrap_or(Value::Null);
                    Ok(json!({ "value": id.to_string(), "Encoder": encoder }))
                }
                Err(err) => Err(err.to_string()),
            }
        }
        "UpdateEncoder" => {
            let Some(id) = encoder_ref(data) else {
                return Some(Err("encoder id is required".into()));
            };
            let name = match optional_data_string(data, &["Name", "name"]) {
                Ok(value) => value,
                Err(message) => return Some(Err(message)),
            };
            let kind =
                match optional_data_string(data, &["EncoderType", "encoder_type", "Type", "type"]) {
                    Ok(value) => value,
                    Err(message) => return Some(Err(message)),
                };
            if name.is_none() && kind.is_none() {
                return Some(Err("provide Name and/or EncoderType to update".into()));
            }
            match state.encoders.update(id, name.as_deref(), kind.as_deref()) {
                Ok(encoder) => Ok(json!({ "Encoder": encoder.to_json() })),
                Err(err) => Err(err.to_string()),
            }
        }
        "CopyEncoder" => {
            let Some(id) = encoder_ref(data) else {
                return Some(Err("encoder id is required".into()));
            };
            match state.encoders.copy(id) {
                Ok(new_id) => {
                    let encoder = state
                        .encoders
                        .get(new_id)
                        .map(Encoder::to_json)
                        .unwrap_or(Value::Null);
                    Ok(json!({ "value": new_id.to_string(), "Encoder": encoder }))
                }
                Err(err) => Err(err.to_string()),
            }
        }
        "RemoveEncoder" => {
            let Some(id) = encoder_ref(data) else {
                return Some(Err("encoder id is required".into()));
            };
            match state.encoders.remove(id) {
                Ok(_) => Ok(json!({ "value": id.to_string() })),
                Err(err) => Err(err.to_string()),
            }
        }
        "GetEncoderStreams" | "SubscribeEncoderStreams" => {
            let Some(id) = encoder_ref(data) else {
                return Some(Err("encoder id is required".into()));
            };
            if state.encoders.get(id).is_none() {
                return Some(Err(format!("encoder {id} not found")));
            }
            let (streams, encoder) = encoder_streams_json(state, id);
            Ok(json!({ "Streams": streams, "Encoder": encoder }))
        }
        "GetEncoderStream" | "GetStream" | "DescribeStream" => {
            let Some(eid) = encoder_ref(data) else {
                return Some(Err("encoder id is required".into()));
            };
            let Some(sid) = stream_ref(data) else {
                return Some(Err("stream id is required".into()));
            };
            match state
                .encoders
                .get(eid)
                .and_then(|encoder| encoder.streams.iter().find(|stream| stream.id == sid))
            {
                Some(stream) => {
                    if c == "DescribeStream" {
                        Ok(json!({
                            "Name": stream.name,
                            "Description": stream.video_codec,
                            "EncoderId": eid.to_string(),
                            "StreamId": sid.to_string(),
                            "Stream": stream.to_json(),
                        }))
                    } else {
                        Ok(json!({ "Stream": stream.to_json() }))
                    }
                }
                None => Err(format!("stream {sid} not found on encoder {eid}")),
            }
        }
        "AddEncoderStream" => {
            let Some(eid) = encoder_ref(data) else {
                return Some(Err("encoder id is required".into()));
            };
            if state.encoders.get(eid).is_none() {
                return Some(Err(format!("encoder {eid} not found")));
            }
            if let Some(preset_name) = pick_value(data, &["Preset", "preset", "PresetName", "preset_name"])
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|name| !name.is_empty())
            {
                add_preset_stream(state, eid, preset_name)
            } else {
                match encoder_stream_from_data(data) {
                    Ok(stream) => state
                        .encoders
                        .add_stream(eid, stream)
                        .map(|stored| stream_reply(state, eid, &stored))
                        .map_err(|err| err.to_string()),
                    Err(message) => Err(message),
                }
            }
        }
        "AddEncoderStreamFromPreset" => {
            let Some(eid) = encoder_ref(data) else {
                return Some(Err("encoder id is required".into()));
            };
            let Some(preset_name) = str_field(
                data,
                &["Preset", "preset", "PresetName", "preset_name", "Name", "name"],
            ) else {
                return Some(Err("field 'Preset' is required".into()));
            };
            if preset_name.trim().is_empty() {
                return Some(Err("field 'Preset' must not be empty".into()));
            }
            add_preset_stream(state, eid, preset_name)
        }
        "AddEncoderStreamFromAllPresets" => {
            let Some(eid) = encoder_ref(data) else {
                return Some(Err("encoder id is required".into()));
            };
            if state.encoders.get(eid).is_none() {
                return Some(Err(format!("encoder {eid} not found")));
            }
            add_all_presets(state, eid)
        }
        "UpdateEncoderStream" => {
            let Some(eid) = encoder_ref(data) else {
                return Some(Err("encoder id is required".into()));
            };
            let Some(sid) = stream_ref(data) else {
                return Some(Err("stream id is required".into()));
            };
            let patch = match stream_patch_from_data(data) {
                Ok(patch) => patch,
                Err(message) => return Some(Err(message)),
            };
            match state.encoders.update_stream(eid, sid, &patch) {
                Ok(stream) => Ok(stream_reply(state, eid, &stream)),
                Err(err) => Err(err.to_string()),
            }
        }
        "CopyEncoderStream" => {
            let Some(eid) = encoder_ref(data) else {
                return Some(Err("encoder id is required".into()));
            };
            let Some(sid) = stream_ref(data) else {
                return Some(Err("stream id is required".into()));
            };
            match state.encoders.copy_stream(eid, sid) {
                Ok(stream) => Ok(stream_reply(state, eid, &stream)),
                Err(err) => Err(err.to_string()),
            }
        }
        "RemoveEncoderStream" => {
            let Some(eid) = encoder_ref(data) else {
                return Some(Err("encoder id is required".into()));
            };
            let Some(sid) = stream_ref(data) else {
                return Some(Err("stream id is required".into()));
            };
            match state.encoders.remove_stream(eid, sid) {
                Ok(_) => {
                    let (_, encoder) = encoder_streams_json(state, eid);
                    Ok(json!({ "value": sid.to_string(), "Encoder": encoder }))
                }
                Err(err) => Err(err.to_string()),
            }
        }

        /* ---------- Packages: get / copy / variants ---------- */
        "GetPackage" => {
            let Some(pid) = package_id(data) else {
                return Some(Err("package id is required".into()));
            };
            match state.packages.get(pid) {
                Some(package) => Ok(json!({ "Package": package.to_json() })),
                None => Err(format!("package {pid} not found")),
            }
        }
        "CopyPackage" => {
            let Some(pid) = package_id(data) else {
                return Some(Err("package id is required".into()));
            };
            match state.packages.copy_package(pid) {
                Ok(new_id) => {
                    let package = state
                        .packages
                        .get(new_id)
                        .map(|pkg| pkg.to_json())
                        .unwrap_or(Value::Null);
                    Ok(json!({ "value": new_id.to_string(), "Package": package }))
                }
                Err(err) => Err(err.to_string()),
            }
        }
        "GetPackageVariants" | "SubscribePackageVariants" | "GetPackageVariantInventory" => {
            let Some(pid) = package_id(data) else {
                return Some(Err("package id is required".into()));
            };
            let package = match state.packages.get(pid) {
                Some(package) => package,
                None => return Some(Err(format!("package {pid} not found"))),
            };
            let variants: Vec<Value> = package
                .variants
                .iter()
                .map(packages::PackageVariant::to_json)
                .collect();
            Ok(json!({
                "PackageId": pid.to_string(),
                "Variants": variants,
                "Package": package.to_json(),
            }))
        }
        "GetPackageVariant" => {
            let Some(pid) = package_id(data) else {
                return Some(Err("package id is required".into()));
            };
            let Some(vid) = variant_ref(data) else {
                return Some(Err("variant id is required".into()));
            };
            let package = match state.packages.get(pid) {
                Some(package) => package,
                None => return Some(Err(format!("package {pid} not found"))),
            };
            let variant = match package.variants.iter().find(|variant| variant.id == vid) {
                Some(variant) => variant,
                None => {
                    return Some(Err(format!(
                        "variant {vid} not found on package {pid}"
                    )))
                }
            };
            Ok(json!({ "Variant": variant.to_json(), "Package": package.to_json() }))
        }
        "DescribeVariant" => {
            if let (Some(pid), Some(vid)) = (package_id(data), variant_ref(data)) {
                if let Some(variant) = state
                    .packages
                    .get(pid)
                    .and_then(|package| package.variants.iter().find(|variant| variant.id == vid))
                {
                    return Some(Ok(json!({
                        "Name": variant.name,
                        "Description": variant.rendition,
                        "Parameters": [],
                        "ParameterSelections": [],
                        "Categories": [],
                        "Variant": variant.to_json(),
                    })));
                }
            }
            Ok(json!({
                "Name": "Variant",
                "Description": "",
                "Parameters": [],
                "ParameterSelections": [],
                "Categories": [],
            }))
        }
        "AddPackageVariant" => {
            let Some(pid) = package_id(data) else {
                return Some(Err("package id is required".into()));
            };
            let Some(name) = str_field(data, &["Name", "name"]) else {
                return Some(Err("field 'Name' is required".into()));
            };
            let text = |keys: &[&str]| -> Result<String, String> {
                optional_data_string(data, keys).map(|value| value.unwrap_or_default())
            };
            let rendition = match text(&["Rendition", "rendition"]) {
                Ok(value) => value,
                Err(message) => return Some(Err(message)),
            };
            let video_stream = match text(&["VideoStream", "video_stream"]) {
                Ok(value) => value,
                Err(message) => return Some(Err(message)),
            };
            let audio_stream = match text(&["AudioStream", "audio_stream"]) {
                Ok(value) => value,
                Err(message) => return Some(Err(message)),
            };
            let config = match packages::parse_config_value(pick_value(data, &["Config", "config"])) {
                Ok(value) => value,
                Err(message) => return Some(Err(message)),
            };
            match state.packages.add_variant(
                pid,
                name,
                &rendition,
                &video_stream,
                &audio_stream,
                config,
            ) {
                Ok(variant) => Ok(variant_reply(state, pid, &variant)),
                Err(err) => Err(err.to_string()),
            }
        }
        "UpdatePackageVariant" => {
            let Some(pid) = package_id(data) else {
                return Some(Err("package id is required".into()));
            };
            let Some(vid) = variant_ref(data) else {
                return Some(Err("variant id is required".into()));
            };
            let mut update = VariantUpdate::default();
            for (keys, slot) in [
                (&["Name", "name"][..], &mut update.name),
                (&["Rendition", "rendition"][..], &mut update.rendition),
                (&["VideoStream", "video_stream"][..], &mut update.video_stream),
                (&["AudioStream", "audio_stream"][..], &mut update.audio_stream),
            ] {
                match optional_data_string(data, keys) {
                    Ok(value) => *slot = value,
                    Err(message) => return Some(Err(message)),
                }
            }
            if let Some(raw_config) = pick_value(data, &["Config", "config"]) {
                match packages::parse_config_value(Some(raw_config)) {
                    Ok(value) => update.config = Some(value),
                    Err(message) => return Some(Err(message)),
                }
            }
            match state.packages.update_variant(pid, vid, update) {
                Ok(variant) => Ok(variant_reply(state, pid, &variant)),
                Err(err) => Err(err.to_string()),
            }
        }
        "CopyPackageVariant" => {
            let Some(pid) = package_id(data) else {
                return Some(Err("package id is required".into()));
            };
            let Some(vid) = variant_ref(data) else {
                return Some(Err("variant id is required".into()));
            };
            match state.packages.copy_variant(pid, vid) {
                Ok(variant) => Ok(variant_reply(state, pid, &variant)),
                Err(err) => Err(err.to_string()),
            }
        }
        "RemovePackageVariant" => {
            let Some(pid) = package_id(data) else {
                return Some(Err("package id is required".into()));
            };
            let Some(vid) = variant_ref(data) else {
                return Some(Err("variant id is required".into()));
            };
            match state.packages.remove_variant(pid, vid) {
                Ok(removed) => {
                    let package = state
                        .packages
                        .get(pid)
                        .map(|pkg| pkg.to_json())
                        .unwrap_or(Value::Null);
                    Ok(json!({
                        "value": removed.id.to_string(),
                        "Removed": removed.to_json(),
                        "Package": package,
                    }))
                }
                Err(err) => Err(err.to_string()),
            }
        }

        /* ---------- Programs: depth entities ---------- */
        "GetProgram" => {
            let Some(pid) = program_ref(data) else {
                return Some(Err("program id is required".into()));
            };
            match state.programs.get(pid) {
                Some(program) => Ok(json!({ "Program": program.to_json() })),
                None => Err(format!("program {pid} not found")),
            }
        }
        "CopyProgram" => {
            let Some(pid) = program_ref(data) else {
                return Some(Err("program id is required".into()));
            };
            match state.programs.copy(pid) {
                Ok(new_id) => {
                    let program = state
                        .programs
                        .get(new_id)
                        .map(|program| program.to_json())
                        .unwrap_or(Value::Null);
                    Ok(json!({ "value": new_id.to_string(), "Program": program }))
                }
                Err(err) => Err(err.to_string()),
            }
        }
        "GetRenditionDetail" | "GetRenditionInventory" | "DescribeRendition" => {
            let Some(pid) = program_ref(data) else {
                return Some(Err("program id is required".into()));
            };
            let Some(ri) = rendition_ref(data) else {
                return Some(Err("rendition index is required".into()));
            };
            let (program, renditions) = match load_program_renditions(state, pid) {
                Ok(value) => value,
                Err(message) => return Some(Err(message)),
            };
            let Some(rendition) = renditions.get(ri).cloned() else {
                return Some(Err(format!("rendition index {ri} is out of range")));
            };
            if c == "DescribeRendition" {
                let name = rendition
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("Rendition");
                return Some(Ok(json!({
                    "Name": name,
                    "Description": "",
                    "Parameters": [],
                    "ParameterSelections": [],
                    "Categories": [],
                    "Rendition": rendition,
                    "Index": ri,
                    "Program": program,
                })));
            }
            Ok(json!({ "Rendition": rendition, "Index": ri, "Program": program }))
        }
        "AddRendition" => {
            let Some(pid) = program_ref(data) else {
                return Some(Err("program id is required".into()));
            };
            let (_, mut renditions) = match load_program_renditions(state, pid) {
                Ok(value) => value,
                Err(message) => return Some(Err(message)),
            };
            let name = str_field(data, &["Name", "name"])
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| format!("Rendition {}", renditions.len() + 1));
            if let Some(raw_tracks) =
                pick_value(data, &["AudioTracks", "audio_tracks", "Tracks", "tracks"])
            {
                match normalize_audio_tracks_lenient(raw_tracks) {
                    Ok(tracks) => {
                        let rendition = json!({
                            "name": name,
                            "audio_tracks": tracks,
                            "segments": [],
                        });
                        renditions.push(rendition);
                    }
                    Err(message) => return Some(Err(message)),
                }
            } else {
                renditions.push(json!({ "name": name, "audio_tracks": [], "segments": [] }));
            }
            let new_index = renditions.len() - 1;
            let rendition = renditions[new_index].clone();
            match save_program_renditions(state, pid, renditions) {
                Ok(program) => Ok(json!({
                    "value": new_index.to_string(),
                    "Rendition": rendition,
                    "Program": program,
                })),
                Err(message) => Err(message),
            }
        }
        "UpdateRendition" => {
            let Some(pid) = program_ref(data) else {
                return Some(Err("program id is required".into()));
            };
            let Some(ri) = rendition_ref(data) else {
                return Some(Err("rendition index is required".into()));
            };
            let (_, mut renditions) = match load_program_renditions(state, pid) {
                Ok(value) => value,
                Err(message) => return Some(Err(message)),
            };
            let updated = {
                let rendition = match rendition_mut(&mut renditions, ri) {
                    Ok(value) => value,
                    Err(message) => return Some(Err(message)),
                };
                if let Some(name) = str_field(data, &["Name", "name"]) {
                    let trimmed = name.trim();
                    if trimmed.is_empty() {
                        return Some(Err("rendition name must not be empty".into()));
                    }
                    rendition.insert("name".into(), Value::String(trimmed.to_string()));
                }
                if let Some(raw_tracks) =
                    pick_value(data, &["AudioTracks", "audio_tracks", "Tracks", "tracks"])
                {
                    match normalize_audio_tracks_lenient(raw_tracks) {
                        Ok(tracks) => {
                            rendition.insert("audio_tracks".into(), Value::Array(tracks));
                        }
                        Err(message) => return Some(Err(message)),
                    }
                }
                Value::Object(rendition.clone())
            };
            match save_program_renditions(state, pid, renditions) {
                Ok(program) => Ok(json!({ "Rendition": updated, "Index": ri, "Program": program })),
                Err(message) => Err(message),
            }
        }
        "CopyRendition" => {
            let Some(pid) = program_ref(data) else {
                return Some(Err("program id is required".into()));
            };
            let Some(ri) = rendition_ref(data) else {
                return Some(Err("rendition index is required".into()));
            };
            let (_, mut renditions) = match load_program_renditions(state, pid) {
                Ok(value) => value,
                Err(message) => return Some(Err(message)),
            };
            let Some(source) = renditions.get(ri).cloned() else {
                return Some(Err(format!("rendition index {ri} is out of range")));
            };
            let mut clone = source;
            if let Some(obj) = clone.as_object_mut() {
                let name = obj.get("name").and_then(Value::as_str).unwrap_or("Rendition");
                let copied = format!("{name} copy");
                let clamped: String = copied.chars().take(120).collect();
                obj.insert("name".into(), Value::String(clamped));
            }
            let new_index = ri + 1;
            renditions.insert(new_index, clone.clone());
            match save_program_renditions(state, pid, renditions) {
                Ok(program) => Ok(json!({
                    "value": new_index.to_string(),
                    "Rendition": clone,
                    "Program": program,
                    "Index": new_index,
                })),
                Err(message) => Err(message),
            }
        }
        "RemoveRendition" => {
            let Some(pid) = program_ref(data) else {
                return Some(Err("program id is required".into()));
            };
            let Some(ri) = rendition_ref(data) else {
                return Some(Err("rendition index is required".into()));
            };
            let (_, mut renditions) = match load_program_renditions(state, pid) {
                Ok(value) => value,
                Err(message) => return Some(Err(message)),
            };
            if ri >= renditions.len() {
                return Some(Err(format!("rendition index {ri} is out of range")));
            }
            let removed = renditions.remove(ri);
            match save_program_renditions(state, pid, renditions) {
                Ok(program) => Ok(json!({
                    "value": ri.to_string(),
                    "Removed": removed,
                    "Program": program,
                })),
                Err(message) => Err(message),
            }
        }
        "SetRenditionAudioTracks" => {
            let Some(pid) = program_ref(data) else {
                return Some(Err("program id is required".into()));
            };
            let Some(ri) = rendition_ref(data) else {
                return Some(Err("rendition index is required".into()));
            };
            let Some(raw_tracks) =
                pick_value(data, &["AudioTracks", "audio_tracks", "Tracks", "tracks"])
            else {
                return Some(Err("field 'AudioTracks' is required".into()));
            };
            let tracks = match normalize_audio_tracks_lenient(raw_tracks) {
                Ok(tracks) => tracks,
                Err(message) => return Some(Err(message)),
            };
            let (_, mut renditions) = match load_program_renditions(state, pid) {
                Ok(value) => value,
                Err(message) => return Some(Err(message)),
            };
            {
                let rendition = match rendition_mut(&mut renditions, ri) {
                    Ok(value) => value,
                    Err(message) => return Some(Err(message)),
                };
                rendition.insert("audio_tracks".into(), Value::Array(tracks.clone()));
            }
            let rendition = renditions[ri].clone();
            match save_program_renditions(state, pid, renditions) {
                Ok(program) => Ok(json!({
                    "AudioTracks": tracks,
                    "Rendition": rendition,
                    "Program": program,
                })),
                Err(message) => Err(message),
            }
        }
        "AddRenditionSegment" => {
            let Some(pid) = program_ref(data) else {
                return Some(Err("program id is required".into()));
            };
            let Some(ri) = rendition_ref(data) else {
                return Some(Err("rendition index is required".into()));
            };
            let (_, mut renditions) = match load_program_renditions(state, pid) {
                Ok(value) => value,
                Err(message) => return Some(Err(message)),
            };
            let segment = {
                let rendition = match rendition_mut(&mut renditions, ri) {
                    Ok(value) => value,
                    Err(message) => return Some(Err(message)),
                };
                let segments = match segments_of(rendition) {
                    Ok(value) => value,
                    Err(message) => return Some(Err(message)),
                };
                let name = str_field(data, &["Name", "name"])
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("Segment {}", segments.len() + 1));
                let segment = default_segment(&name);
                segments.push(segment.clone());
                (segments.len() - 1, segment)
            };
            match save_program_renditions(state, pid, renditions) {
                Ok(program) => Ok(json!({
                    "value": segment.0.to_string(),
                    "Segment": segment.1,
                    "RenditionIndex": ri,
                    "Program": program,
                })),
                Err(message) => Err(message),
            }
        }
        "UpdateRenditionSegment" => {
            let Some(pid) = program_ref(data) else {
                return Some(Err("program id is required".into()));
            };
            let (Some(ri), Some(si)) = (rendition_ref(data), segment_ref(data)) else {
                return Some(Err("rendition and segment indexes are required".into()));
            };
            let Some(name) = str_field(data, &["Name", "name"]) else {
                return Some(Err("field 'Name' is required".into()));
            };
            let name = name.trim();
            if name.is_empty() {
                return Some(Err("segment name must not be empty".into()));
            }
            let (_, mut renditions) = match load_program_renditions(state, pid) {
                Ok(value) => value,
                Err(message) => return Some(Err(message)),
            };
            let segment = {
                let rendition = match rendition_mut(&mut renditions, ri) {
                    Ok(value) => value,
                    Err(message) => return Some(Err(message)),
                };
                let segment = match segment_mut(rendition, si) {
                    Ok(value) => value,
                    Err(message) => return Some(Err(message)),
                };
                segment.insert("name".into(), Value::String(name.to_string()));
                Value::Object(segment.clone())
            };
            match save_program_renditions(state, pid, renditions) {
                Ok(program) => Ok(json!({ "Segment": segment, "Program": program })),
                Err(message) => Err(message),
            }
        }
        "RemoveRenditionSegment" => {
            let Some(pid) = program_ref(data) else {
                return Some(Err("program id is required".into()));
            };
            let (Some(ri), Some(si)) = (rendition_ref(data), segment_ref(data)) else {
                return Some(Err("rendition and segment indexes are required".into()));
            };
            let (_, mut renditions) = match load_program_renditions(state, pid) {
                Ok(value) => value,
                Err(message) => return Some(Err(message)),
            };
            let removed = {
                let rendition = match rendition_mut(&mut renditions, ri) {
                    Ok(value) => value,
                    Err(message) => return Some(Err(message)),
                };
                let segments = match segments_of(rendition) {
                    Ok(value) => value,
                    Err(message) => return Some(Err(message)),
                };
                if si >= segments.len() {
                    return Some(Err(format!("segment index {si} is out of range")));
                }
                segments.remove(si)
            };
            match save_program_renditions(state, pid, renditions) {
                Ok(program) => Ok(json!({
                    "value": si.to_string(),
                    "Removed": removed,
                    "Program": program,
                })),
                Err(message) => Err(message),
            }
        }
        "PrioritizeRenditionSegments" => {
            let Some(pid) = program_ref(data) else {
                return Some(Err("program id is required".into()));
            };
            let Some(ri) = rendition_ref(data) else {
                return Some(Err("rendition index is required".into()));
            };
            let (_, mut renditions) = match load_program_renditions(state, pid) {
                Ok(value) => value,
                Err(message) => return Some(Err(message)),
            };
            let segments_json = {
                let rendition = match rendition_mut(&mut renditions, ri) {
                    Ok(value) => value,
                    Err(message) => return Some(Err(message)),
                };
                let segments = match segments_of(rendition) {
                    Ok(value) => value,
                    Err(message) => return Some(Err(message)),
                };
                if let Err(message) = reorder_values(segments, data) {
                    return Some(Err(message));
                }
                Value::Array(segments.clone())
            };
            match save_program_renditions(state, pid, renditions) {
                Ok(program) => Ok(json!({ "Segments": segments_json, "Program": program })),
                Err(message) => Err(message),
            }
        }
        "SetSegmentStartCondition" | "SetSegmentEndCondition" => {
            let Some(pid) = program_ref(data) else {
                return Some(Err("program id is required".into()));
            };
            let (Some(ri), Some(si)) = (rendition_ref(data), segment_ref(data)) else {
                return Some(Err("rendition and segment indexes are required".into()));
            };
            let condition = match condition_from_data(data) {
                Ok(value) => value,
                Err(message) => return Some(Err(message)),
            };
            let (_, mut renditions) = match load_program_renditions(state, pid) {
                Ok(value) => value,
                Err(message) => return Some(Err(message)),
            };
            let segment = {
                let rendition = match rendition_mut(&mut renditions, ri) {
                    Ok(value) => value,
                    Err(message) => return Some(Err(message)),
                };
                let segment = match segment_mut(rendition, si) {
                    Ok(value) => value,
                    Err(message) => return Some(Err(message)),
                };
                if c == "SetSegmentStartCondition" {
                    segment.insert("start_condition".into(), condition);
                } else {
                    segment.insert("end_condition".into(), condition);
                }
                segment
                    .entry("start_condition".to_string())
                    .or_insert_with(default_condition);
                segment
                    .entry("end_condition".to_string())
                    .or_insert_with(default_condition);
                Value::Object(segment.clone())
            };
            match save_program_renditions(state, pid, renditions) {
                Ok(program) => Ok(json!({ "Segment": segment, "Program": program })),
                Err(message) => Err(message),
            }
        }
        "SetActiveSegmentCommand" => {
            let Some(pid) = program_ref(data) else {
                return Some(Err("program id is required".into()));
            };
            let (Some(ri), Some(si)) = (rendition_ref(data), segment_ref(data)) else {
                return Some(Err("rendition and segment indexes are required".into()));
            };
            let (_, mut renditions) = match load_program_renditions(state, pid) {
                Ok(value) => value,
                Err(message) => return Some(Err(message)),
            };
            let mut found = false;
            for (r_index, rendition) in renditions.iter_mut().enumerate() {
                if let Some(segments) = rendition.get_mut("segments").and_then(Value::as_array_mut) {
                    for (s_index, segment) in segments.iter_mut().enumerate() {
                        if let Some(obj) = segment.as_object_mut() {
                            let active = r_index == ri && s_index == si;
                            if active {
                                found = true;
                            }
                            obj.insert("active".into(), Value::Bool(active));
                        }
                    }
                }
            }
            if !found {
                return Some(Err(format!(
                    "segment index {si} is out of range for rendition {ri}"
                )));
            }
            match save_program_renditions(state, pid, renditions) {
                Ok(program) => Ok(json!({
                    "Active": { "rendition_index": ri, "segment_index": si },
                    "Program": program,
                })),
                Err(message) => Err(message),
            }
        }
        "AddSegmentMaterial" => {
            let Some(pid) = program_ref(data) else {
                return Some(Err("program id is required".into()));
            };
            let (Some(ri), Some(si)) = (rendition_ref(data), segment_ref(data)) else {
                return Some(Err("rendition and segment indexes are required".into()));
            };
            let material = match material_from_data(data) {
                Ok(value) => value,
                Err(message) => return Some(Err(message)),
            };
            let (_, mut renditions) = match load_program_renditions(state, pid) {
                Ok(value) => value,
                Err(message) => return Some(Err(message)),
            };
            let index = {
                let rendition = match rendition_mut(&mut renditions, ri) {
                    Ok(value) => value,
                    Err(message) => return Some(Err(message)),
                };
                let segment = match segment_mut(rendition, si) {
                    Ok(value) => value,
                    Err(message) => return Some(Err(message)),
                };
                let materials = match materials_of(segment) {
                    Ok(value) => value,
                    Err(message) => return Some(Err(message)),
                };
                materials.push(material.clone());
                materials.len() - 1
            };
            match save_program_renditions(state, pid, renditions) {
                Ok(program) => Ok(json!({
                    "value": index.to_string(),
                    "Material": material,
                    "Program": program,
                })),
                Err(message) => Err(message),
            }
        }
        "UpdateSegmentMaterial" => {
            let Some(pid) = program_ref(data) else {
                return Some(Err("program id is required".into()));
            };
            let (Some(ri), Some(si), Some(mi)) =
                (rendition_ref(data), segment_ref(data), material_ref(data))
            else {
                return Some(Err(
                    "rendition, segment and material indexes are required".into(),
                ));
            };
            let (_, mut renditions) = match load_program_renditions(state, pid) {
                Ok(value) => value,
                Err(message) => return Some(Err(message)),
            };
            let material = {
                let rendition = match rendition_mut(&mut renditions, ri) {
                    Ok(value) => value,
                    Err(message) => return Some(Err(message)),
                };
                let segment = match segment_mut(rendition, si) {
                    Ok(value) => value,
                    Err(message) => return Some(Err(message)),
                };
                let materials = match materials_of(segment) {
                    Ok(value) => value,
                    Err(message) => return Some(Err(message)),
                };
                let Some(existing) = materials.get_mut(mi).and_then(Value::as_object_mut) else {
                    return Some(Err(format!("material index {mi} is out of range")));
                };
                if let Err(message) = apply_material_patch(existing, data) {
                    return Some(Err(message));
                }
                let name = existing
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                if name.is_empty() {
                    return Some(Err("material name must not be empty".into()));
                }
                Value::Object(existing.clone())
            };
            match save_program_renditions(state, pid, renditions) {
                Ok(program) => Ok(json!({ "Material": material, "Program": program })),
                Err(message) => Err(message),
            }
        }
        "RemoveSegmentMaterial" => {
            let Some(pid) = program_ref(data) else {
                return Some(Err("program id is required".into()));
            };
            let (Some(ri), Some(si), Some(mi)) =
                (rendition_ref(data), segment_ref(data), material_ref(data))
            else {
                return Some(Err(
                    "rendition, segment and material indexes are required".into(),
                ));
            };
            let (_, mut renditions) = match load_program_renditions(state, pid) {
                Ok(value) => value,
                Err(message) => return Some(Err(message)),
            };
            let removed = {
                let rendition = match rendition_mut(&mut renditions, ri) {
                    Ok(value) => value,
                    Err(message) => return Some(Err(message)),
                };
                let segment = match segment_mut(rendition, si) {
                    Ok(value) => value,
                    Err(message) => return Some(Err(message)),
                };
                let materials = match materials_of(segment) {
                    Ok(value) => value,
                    Err(message) => return Some(Err(message)),
                };
                if mi >= materials.len() {
                    return Some(Err(format!("material index {mi} is out of range")));
                }
                materials.remove(mi)
            };
            match save_program_renditions(state, pid, renditions) {
                Ok(program) => Ok(json!({
                    "value": mi.to_string(),
                    "Removed": removed,
                    "Program": program,
                })),
                Err(message) => Err(message),
            }
        }
        "ReorderSegmentMaterials" => {
            let Some(pid) = program_ref(data) else {
                return Some(Err("program id is required".into()));
            };
            let (Some(ri), Some(si)) = (rendition_ref(data), segment_ref(data)) else {
                return Some(Err("rendition and segment indexes are required".into()));
            };
            let (_, mut renditions) = match load_program_renditions(state, pid) {
                Ok(value) => value,
                Err(message) => return Some(Err(message)),
            };
            let materials_json = {
                let rendition = match rendition_mut(&mut renditions, ri) {
                    Ok(value) => value,
                    Err(message) => return Some(Err(message)),
                };
                let segment = match segment_mut(rendition, si) {
                    Ok(value) => value,
                    Err(message) => return Some(Err(message)),
                };
                let materials = match materials_of(segment) {
                    Ok(value) => value,
                    Err(message) => return Some(Err(message)),
                };
                if let Err(message) = reorder_values(materials, data) {
                    return Some(Err(message));
                }
                Value::Array(materials.clone())
            };
            match save_program_renditions(state, pid, renditions) {
                Ok(program) => Ok(json!({ "Materials": materials_json, "Program": program })),
                Err(message) => Err(message),
            }
        }

        /* ---------- Structured schedules + package materialization / preview / QR ---------- */
        "UpdateSchedule" | "UpdateCalendarEvent" => {
            let Some(id) = data_u32(data, &["ScheduleId", "schedule_id", "value", "Id", "id"])
            else {
                return Some(Err("schedule id is required".into()));
            };
            let Some(position) = state.schedules.iter().position(|schedule| schedule.id == id)
            else {
                return Some(Err(format!("schedule {id} not found")));
            };
            let mut candidate = state.schedules[position].clone();
            let previous_start = candidate.start_ms;
            if let Some(channel_value) = pick_value(data, &["ChannelId", "channel_id", "ChannelID"]) {
                let channel_id = match store::parse_channel_id(channel_value) {
                    Ok(value) => value,
                    Err(message) => return Some(Err(message)),
                };
                if state.channels.get(channel_id).is_none() {
                    return Some(Err(format!("channel {channel_id} not found")));
                }
                candidate.channel_id = channel_id;
            }
            if let Some(start_value) = pick_value(data, &["StartMs", "start_ms", "Start", "start"]) {
                let start_ms = match store::parse_start_ms(start_value) {
                    Ok(value) => value,
                    Err(message) => return Some(Err(message)),
                };
                if start_ms != candidate.start_ms {
                    candidate.start_ms = start_ms;
                    candidate.month_day = None;
                }
            }
            if data.get("Note").is_some() || data.get("note").is_some() {
                candidate.note = match data.get("Note").or_else(|| data.get("note")) {
                    None | Some(Value::Null) => None,
                    Some(Value::String(text)) => {
                        let trimmed = text.trim();
                        if trimmed.is_empty() {
                            None
                        } else {
                            Some(trimmed.to_string())
                        }
                    }
                    Some(_) => return Some(Err("field 'Note' must be a string".into())),
                };
            }
            if let Err(message) = apply_protocol_schedule_fields(&mut candidate, data) {
                return Some(Err(message));
            }
            if let Err(message) = candidate.validate_event() {
                return Some(Err(message));
            }
            if let Some(fired) = data.get("Fired").or_else(|| data.get("fired")) {
                match fired {
                    Value::Bool(flag) => candidate.fired = *flag,
                    _ => return Some(Err("field 'Fired' must be a boolean".into())),
                }
            } else if candidate.start_ms != previous_start {
                candidate.fired = false;
            }
            state.schedules[position] = candidate.clone();
            Ok(json!({
                "value": id.to_string(),
                "Schedule": candidate.to_json(),
                "schedule": candidate.to_json(),
            }))
        }
        "MaterializePackage" => {
            let Some(pid) = package_id(data) else {
                return Some(Err("package id is required".into()));
            };
            let Some(package) = state.packages.get(pid).cloned() else {
                return Some(Err(format!("package {pid} not found")));
            };
            match package.materialize() {
                Ok(paths) => {
                    let files: Vec<String> = paths
                        .iter()
                        .map(|path| path.to_string_lossy().replace('\\', "/"))
                        .collect();
                    Ok(json!({
                        "value": pid.to_string(),
                        "package_type": package.package_type.as_str(),
                        "Files": files,
                        "file_count": files.len(),
                        "Package": package.to_json(),
                    }))
                }
                Err(message) => Err(message),
            }
        }
        "GetPackageMaterialization"
        | "PackageMaterialization"
        | "GetPackagePreview"
        | "PackagePreview" => {
            let Some(pid) = package_id(data) else {
                return Some(Err("package id is required".into()));
            };
            let Some(package) = state.packages.get(pid) else {
                return Some(Err(format!("package {pid} not found")));
            };
            let mut status = crate::http::package_status_json(package);
            if c == "GetPackagePreview" || c == "PackagePreview" {
                if let Some(obj) = status.as_object_mut() {
                    obj.insert("Package".into(), package.to_json());
                }
            }
            Ok(status)
        }
        "GenerateQr" | "CreateQr" => {
            let Some(text) = str_field(data, &["Text", "text", "Payload", "payload"]) else {
                return Some(Err("field 'Text' is required".into()));
            };
            let ecc = match str_field(data, &["Ecc", "ecc", "ErrorCorrection", "error_correction"]) {
                Some(text) => match crate::qr::Ecc::parse(text) {
                    Some(ecc) => ecc,
                    None => {
                        return Some(Err(format!(
                            "field 'Ecc' must be one of L, M, Q, H (got '{text}')"
                        )))
                    }
                },
                None => crate::qr::Ecc::L,
            };
            match crate::qr::encode_text_with_ecc(text, ecc) {
                Ok(code) => Ok(json!({
                    "Payload": text,
                    "Ecc": code.ecc.as_str(),
                    "Version": code.version,
                    "Size": code.size,
                    "Mask": code.mask,
                    "Utf8Eci": code.utf8_eci,
                    "Modules": code.to_matrix_strings(),
                    "Svg": code.to_svg(),
                })),
                Err(err) => Err(err.to_string()),
            }
        }

        /* ---------- Channel captions ---------- */
        "GetChannelCaptions" => {
            let Some(cid) = entity_id(data) else {
                return Some(Err("channel id is required".into()));
            };
            match state.channels.get(cid) {
                Some(channel) => Ok(json!({
                    "ChannelId": cid.to_string(),
                    "Captioning": channel.captioning,
                    "Count": channel.caption_cues.len(),
                    "Cues": captions::cues_to_json(&channel.caption_cues),
                })),
                None => Err(format!("channel {cid} not found")),
            }
        }
        "SetChannelCaptions" => {
            let Some(cid) = entity_id(data) else {
                return Some(Err("channel id is required".into()));
            };
            if state.channels.get(cid).is_none() {
                return Some(Err(format!("channel {cid} not found")));
            }
            let cues: Vec<CaptionCue> = if let Some(raw_cues) = pick_value(data, &["Cues", "cues", "CaptionCues", "caption_cues"]) {
                match captions::cues_from_json(raw_cues).and_then(captions::validate_cues) {
                    Ok(cues) => cues,
                    Err(message) => return Some(Err(message)),
                }
            } else {
                let Some(content) = str_field(data, &["Content", "content", "Text", "text"]) else {
                    return Some(Err("field 'Content' or 'Cues' is required".into()));
                };
                let format = str_field(data, &["Format", "format"]);
                match captions::parse_captions(content, format) {
                    Ok(cues) => cues,
                    Err(message) => return Some(Err(message)),
                }
            };
            let update = ChannelUpdate {
                caption_cues: Some(cues.clone()),
                ..Default::default()
            };
            match state.channels.update(cid, update) {
                Ok(()) => {
                    let channel = state
                        .channels
                        .get(cid)
                        .map(|channel| channel.to_json())
                        .unwrap_or(Value::Null);
                    Ok(json!({
                        "ChannelId": cid.to_string(),
                        "Count": cues.len(),
                        "Cues": captions::cues_to_json(&cues),
                        "Channel": channel,
                    }))
                }
                Err(err) => Err(err.to_string()),
            }
        }
        _ => return None,
    };
    Some(result)
}

/// Apply structured schedule event fields from PascalCase/snake_case protocol
/// data (`Recurrence`, `Weekdays`, `MonthDay`, `TzOffsetMinutes`, `EndMs`,
/// `RangeStartMs`, `RangeEndMs`, `TimeStart`, `TimeEnd`, `Title`) to a schedule.
fn apply_protocol_schedule_fields(
    schedule: &mut ScheduledChannel,
    data: &Value,
) -> Result<(), String> {
    let mut obj = Map::new();
    for (canonical, aliases) in [
        ("recurrence", &["Recurrence", "recurrence"][..]),
        ("weekdays", &["Weekdays", "weekdays"][..]),
        ("month_day", &["MonthDay", "month_day"][..]),
        (
            "tz_offset_minutes",
            &["TzOffsetMinutes", "tz_offset_minutes", "TimeZoneOffsetMinutes"][..],
        ),
        ("end_ms", &["EndMs", "end_ms", "End"][..]),
        ("range_start_ms", &["RangeStartMs", "range_start_ms", "RangeStart"][..]),
        ("range_end_ms", &["RangeEndMs", "range_end_ms", "RangeEnd"][..]),
        ("time_start", &["TimeStart", "time_start"][..]),
        ("time_end", &["TimeEnd", "time_end"][..]),
        ("title", &["Title", "title"][..]),
        ("timezone", &["Timezone", "timezone", "TimeZone"][..]),
        ("monthly_mode", &["MonthlyMode", "monthly_mode"][..]),
        ("ordinal", &["Ordinal", "ordinal", "MonthlyOrdinal", "monthly_ordinal"][..]),
    ] {
        if let Some(value) = pick_value(data, aliases) {
            obj.insert(canonical.to_string(), value.clone());
        }
    }
    crate::http::apply_schedule_fields(schedule, &obj)
}

/// Protocol commands that change `AppState` and therefore trigger a state-file
/// save (when the state is bound to a state file).
pub const MUTATING_COMMANDS: &[&str] = &[
    "AddChannel",
    "UpdateChannel",
    "RemoveChannel",
    "AddSource",
    "UpdateSource",
    "RemoveSource",
    "AddProgram",
    "UpdateProgram",
    "RemoveProgram",
    "AddPackage",
    "UpdatePackage",
    "RemovePackage",
    "AddSchedule",
    "RemoveSchedule",
    "UpdateSchedule",
    "UpdateCalendarEvent",
    // Extended 2026-12-19: captions, encoders/streams, package variants,
    // program-depth entities.
    "SetChannelCaptions",
    "AddEncoder",
    "UpdateEncoder",
    "RemoveEncoder",
    "CopyEncoder",
    "AddEncoderStream",
    "AddEncoderStreamFromPreset",
    "AddEncoderStreamFromAllPresets",
    "UpdateEncoderStream",
    "CopyEncoderStream",
    "RemoveEncoderStream",
    "CopyPackage",
    "AddPackageVariant",
    "UpdatePackageVariant",
    "RemovePackageVariant",
    "CopyPackageVariant",
    "CopyProgram",
    "AddRendition",
    "UpdateRendition",
    "CopyRendition",
    "RemoveRendition",
    "SetRenditionAudioTracks",
    "AddRenditionSegment",
    "UpdateRenditionSegment",
    "RemoveRenditionSegment",
    "PrioritizeRenditionSegments",
    "AddSegmentMaterial",
    "UpdateSegmentMaterial",
    "RemoveSegmentMaterial",
    "ReorderSegmentMaterials",
    "SetSegmentStartCondition",
    "SetSegmentEndCondition",
    "SetActiveSegmentCommand",
];

/// Handle one incoming command text frame.
///
/// When the state is bound to a state file, a successful mutating command is
/// saved atomically. If the save fails, the in-memory state is rolled back to
/// the pre-command snapshot and the command's reply is replaced by an error
/// envelope (`data.Description: "state save failed: ..."`).
pub fn handle_command(state: &mut AppState, text: &str) -> Vec<Value> {
    let parsed: Option<Value> = serde_json::from_str(text).ok();
    let command = parsed
        .as_ref()
        .and_then(|req| req.get("command"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let identifier = parsed
        .as_ref()
        .and_then(|req| req.get("identifier"))
        .cloned()
        .unwrap_or(Value::Null);
    let persists = state.state_path().is_some() && MUTATING_COMMANDS.contains(&command.as_str());
    let backup = if persists { Some(state.clone()) } else { None };
    let replies = dispatch_command(state, text);
    if persists {
        let succeeded = !replies.is_empty()
            && replies.iter().all(|reply| {
                reply
                    .get("data")
                    .and_then(|data| data.get("Description"))
                    .is_none()
            });
        if succeeded {
            if let Err(err) = state.save() {
                if let Some(backup) = backup {
                    *state = backup;
                    state.channels.reconcile_processes();
                }
                return vec![error_reply(
                    &command,
                    &identifier,
                    &format!("state save failed: {err}"),
                )];
            }
        }
    }
    replies
}

fn dispatch_command(state: &mut AppState, text: &str) -> Vec<Value> {
    let req: Value = match serde_json::from_str(text) {
        Ok(v) => v,
        Err(_) => {
            return vec![json!({"command": "", "identifier": Value::Null,
                "data": {"Description": "invalid JSON"}})];
        }
    };
    let command = req
        .get("command")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let identifier = req.get("identifier").cloned().unwrap_or(Value::Null);
    let data = req.get("data").cloned().unwrap_or(Value::Null);
    let context = req.get("context").cloned().unwrap_or(Value::Null);
    let c = command.as_str();

    match c {
        "GetLiveStreamVersion" | "GetLiveSourceVersion" => {
            vec![reply(
                c,
                &identifier,
                json!({ "value": env!("CARGO_PKG_VERSION") }),
            )]
        }

        "Authenticate" => {
            let name = str_field(&data, &["Name", "Username", "name"])
                .unwrap_or("")
                .trim();
            let pass = str_field(&data, &["Password", "password"]).unwrap_or("");
            if name.is_empty() || pass.is_empty() {
                vec![error_reply(c, &identifier, "invalid credentials")]
            } else {
                vec![reply(c, &identifier, json!({ "value": ADMIN_USER_ID }))]
            }
        }

        "GetUser" => vec![reply(
            c,
            &identifier,
            json!({
                "Identifier": ADMIN_USER_ID,
                "Name": "admin",
                "Username": "admin",
            }),
        )],

        "GetChannels" | "SubscribeChannels" => {
            let channels: Vec<Value> = state
                .channels
                .list()
                .iter()
                .map(|ch| ch.to_json())
                .collect();
            vec![reply(c, &identifier, json!({ "Channels": channels }))]
        }

        "GetChannel" | "SyncAndGetChannel" => {
            let Some(id) = value_id(&data) else {
                return vec![error_reply(c, &identifier, "channel id is required")];
            };
            match state.channels.get(id) {
                Some(ch) => vec![reply(c, &identifier, ch.to_json())],
                None => vec![error_reply(c, &identifier, "channel not found")],
            }
        }

        "AddChannel" => {
            let name = str_field(&data, &["Name", "name"]).unwrap_or("");
            let source = str_field(&data, &["Source", "source", "Description"])
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("default");
            let encode = match parse_data_encode(&data) {
                Ok(v) => v,
                Err(message) => return vec![error_reply(c, &identifier, &message)],
            };
            let details = ChannelDetails {
                description: str_field(&data, &["Description", "description"])
                    .unwrap_or("")
                    .trim()
                    .to_string(),
                program: optional_data_id_string(&data, &["Program", "program"])
                    .ok()
                    .flatten()
                    .unwrap_or_default()
                    .trim()
                    .to_string(),
                video_stream: str_field(&data, &["VideoStream", "video_stream"])
                    .unwrap_or("")
                    .trim()
                    .to_string(),
                audio_stream: str_field(&data, &["AudioStream", "audio_stream"])
                    .unwrap_or("")
                    .trim()
                    .to_string(),
                captioning: data
                    .get("Captioning")
                    .or_else(|| data.get("captioning"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                caption_cues: Vec::new(),
                package: str_field(&data, &["Package", "package"])
                    .unwrap_or("")
                    .trim()
                    .to_string(),
                outputs: str_field(&data, &["Outputs", "outputs"])
                    .unwrap_or("")
                    .trim()
                    .to_string(),
                source_url: str_field(&data, &["SourceUrl", "source_url"])
                    .unwrap_or("")
                    .trim()
                    .to_string(),
                output_dir: str_field(&data, &["OutputDir", "output_dir"])
                    .unwrap_or("")
                    .trim()
                    .to_string(),
                segment_secs: data
                    .get("SegmentSecs")
                    .or_else(|| data.get("segment_secs"))
                    .and_then(Value::as_u64)
                    .and_then(|value| u32::try_from(value).ok()),
                encode,
            };
            match state.channels.create_with_details(name, source, details) {
                Ok(id) => vec![reply(c, &identifier, json!({ "value": id.to_string() }))],
                Err(e) => vec![error_reply(c, &identifier, &e.to_string())],
            }
        }

        "UpdateChannel" => {
            let Some(id) = entity_id(&data) else {
                return vec![error_reply(c, &identifier, "channel id is required")];
            };
            let mut update = ChannelUpdate::default();
            macro_rules! read_string {
                ($field:ident, $keys:expr) => {
                    match optional_data_string(&data, $keys) {
                        Ok(value) => update.$field = value,
                        Err(message) => return vec![error_reply(c, &identifier, &message)],
                    }
                };
            }
            if data.is_object() {
                read_string!(name, &["Name", "name"]);
                read_string!(source, &["Source", "source"]);
                read_string!(description, &["Description", "description"]);
                match optional_data_id_string(&data, &["Program", "program"]) {
                    Ok(value) => update.program = value,
                    Err(message) => return vec![error_reply(c, &identifier, &message)],
                }
                read_string!(video_stream, &["VideoStream", "video_stream"]);
                read_string!(audio_stream, &["AudioStream", "audio_stream"]);
                read_string!(package, &["Package", "package"]);
                read_string!(outputs, &["Outputs", "outputs"]);
                match optional_data_bool(&data, &["Captioning", "captioning"]) {
                    Ok(value) => update.captioning = value,
                    Err(message) => return vec![error_reply(c, &identifier, &message)],
                }
                match parse_data_encode(&data) {
                    Ok(value) => update.encode = value,
                    Err(message) => return vec![error_reply(c, &identifier, &message)],
                }
            }
            match state.channels.update(id, update) {
                Ok(()) => match state.channels.get(id) {
                    Some(channel) => {
                        let mut payload = channel.to_json();
                        payload["value"] = json!(id.to_string());
                        vec![reply(c, &identifier, payload)]
                    }
                    None => vec![error_reply(c, &identifier, "channel not found")],
                },
                Err(e) => vec![error_reply(c, &identifier, &e.to_string())],
            }
        }

        "RemoveChannel" => {
            let Some(id) = value_id(&data).or_else(|| entity_id(&data)) else {
                return vec![error_reply(c, &identifier, "channel id is required")];
            };
            match state.channels.remove(id) {
                Ok(ch) => vec![reply(c, &identifier, json!({ "value": ch.id.to_string() }))],
                Err(e) => vec![error_reply(c, &identifier, &e.to_string())],
            }
        }

        "GetSources" => {
            let sources: Vec<Value> = state.sources.list().iter().map(|s| s.to_json()).collect();
            vec![reply(c, &identifier, json!({ "Sources": sources }))]
        }

        "AddSource" => {
            let name = str_field(&data, &["Name", "name"]).unwrap_or("");
            let kind = str_field(&data, &["Kind", "kind", "Type", "type"]).unwrap_or("");
            let url =
                str_field(&data, &["Url", "url", "URL", "Location", "location"]).unwrap_or("");
            let config = data.get("Config").or_else(|| data.get("config")).cloned();
            match state.sources.create(name, kind, url, config) {
                Ok(id) => vec![reply(c, &identifier, json!({ "value": id.to_string() }))],
                Err(e) => vec![error_reply(c, &identifier, &e.to_string())],
            }
        }

        "UpdateSource" => {
            let Some(id) = entity_id(&data) else {
                return vec![error_reply(c, &identifier, "source id is required")];
            };
            let mut patch = SourcePatch::default();
            match optional_data_string(&data, &["Name", "name"]) {
                Ok(value) => patch.name = value,
                Err(message) => return vec![error_reply(c, &identifier, &message)],
            }
            match optional_data_string(&data, &["Kind", "kind", "Type", "type"]) {
                Ok(value) => patch.kind = value,
                Err(message) => return vec![error_reply(c, &identifier, &message)],
            }
            match optional_data_string(&data, &["Url", "url", "URL", "Location", "location"]) {
                Ok(value) => patch.url = value,
                Err(message) => return vec![error_reply(c, &identifier, &message)],
            }
            if let Some(config) = data.get("Config").or_else(|| data.get("config")) {
                patch.config = Some(config.clone());
            }
            match state.sources.update(id, patch) {
                Ok(source) => vec![reply(
                    c,
                    &identifier,
                    json!({ "value": id.to_string(), "source": source.to_json() }),
                )],
                Err(e) => vec![error_reply(c, &identifier, &e.to_string())],
            }
        }

        "RemoveSource" => {
            let Some(id) = entity_id(&data) else {
                return vec![error_reply(c, &identifier, "source id is required")];
            };
            match state.sources.remove(id) {
                Ok(source) => vec![reply(
                    c,
                    &identifier,
                    json!({ "value": source.id.to_string() }),
                )],
                Err(e) => vec![error_reply(c, &identifier, &e.to_string())],
            }
        }

        "GetPrograms" => {
            let programs: Vec<Value> = state.programs.list().iter().map(|p| p.to_json()).collect();
            vec![reply(c, &identifier, json!({ "Programs": programs }))]
        }

        "AddProgram" => {
            let name = str_field(&data, &["Name", "name"]).unwrap_or("");
            let description = str_field(&data, &["Description", "description"]).unwrap_or("");
            let renditions = match data.get("Renditions").or_else(|| data.get("renditions")) {
                None | Some(Value::Null) => Vec::new(),
                Some(Value::Array(items)) => items.clone(),
                Some(_) => {
                    return vec![error_reply(
                        c,
                        &identifier,
                        "field 'Renditions' must be an array",
                    )]
                }
            };
            match state.programs.create(name, description, renditions) {
                Ok(id) => vec![reply(c, &identifier, json!({ "value": id.to_string() }))],
                Err(e) => vec![error_reply(c, &identifier, &e.to_string())],
            }
        }

        "UpdateProgram" => {
            let Some(id) = entity_id(&data) else {
                return vec![error_reply(c, &identifier, "program id is required")];
            };
            let mut patch = ProgramPatch::default();
            match optional_data_string(&data, &["Name", "name"]) {
                Ok(value) => patch.name = value,
                Err(message) => return vec![error_reply(c, &identifier, &message)],
            }
            match optional_data_string(&data, &["Description", "description"]) {
                Ok(value) => patch.description = value,
                Err(message) => return vec![error_reply(c, &identifier, &message)],
            }
            if let Some(value) = data.get("Renditions").or_else(|| data.get("renditions")) {
                match value {
                    Value::Array(items) => patch.renditions = Some(items.clone()),
                    Value::Null => patch.renditions = Some(Vec::new()),
                    _ => {
                        return vec![error_reply(
                            c,
                            &identifier,
                            "field 'Renditions' must be an array",
                        )]
                    }
                }
            }
            match state.programs.update(id, patch) {
                Ok(program) => vec![reply(
                    c,
                    &identifier,
                    json!({ "value": id.to_string(), "program": program.to_json() }),
                )],
                Err(e) => vec![error_reply(c, &identifier, &e.to_string())],
            }
        }

        "RemoveProgram" => {
            let Some(id) = entity_id(&data) else {
                return vec![error_reply(c, &identifier, "program id is required")];
            };
            match state.programs.remove(id) {
                Ok(program) => {
                    vec![reply(
                        c,
                        &identifier,
                        json!({ "value": program.id.to_string() }),
                    )]
                }
                Err(e) => vec![error_reply(c, &identifier, &e.to_string())],
            }
        }

        "GetPackages" => {
            let packages: Vec<Value> = state
                .packages
                .list()
                .iter()
                .map(|package| package.to_json())
                .collect();
            vec![reply(c, &identifier, json!({ "Packages": packages }))]
        }

        "AddPackage" => {
            let name = str_field(&data, &["Name", "name"]).unwrap_or("");
            let type_text = str_field(&data, &["PackageType", "package_type", "Type", "type"])
                .unwrap_or("");
            let Some(package_type) = PackageType::parse(type_text) else {
                return vec![error_reply(
                    c,
                    &identifier,
                    &format!("package_type is not recognized: '{type_text}'"),
                )];
            };
            let channel_id = match data
                .get("ChannelId")
                .or_else(|| data.get("channel_id"))
                .or_else(|| data.get("channelId"))
            {
                None | Some(Value::Null) => None,
                Some(v) => match v
                    .as_u64()
                    .and_then(|n| u32::try_from(n).ok())
                    .or_else(|| v.as_str().and_then(|s| s.parse::<u32>().ok()))
                    .filter(|n| *n > 0)
                {
                    Some(id) => Some(id),
                    None => {
                        return vec![error_reply(
                            c,
                            &identifier,
                            "field 'ChannelId' must be a positive integer or null",
                        )]
                    }
                },
            };
            let config = match packages::parse_config_value(
                data.get("Config").or_else(|| data.get("config")),
            ) {
                Ok(config) => config,
                Err(message) => return vec![error_reply(c, &identifier, &message)],
            };
            match state.packages.create(name, package_type, channel_id, config) {
                Ok(id) => {
                    let package = state
                        .packages
                        .get(id)
                        .map(|package| package.to_json())
                        .unwrap_or(Value::Null);
                    vec![reply(
                        c,
                        &identifier,
                        json!({ "value": id.to_string(), "package": package }),
                    )]
                }
                Err(e) => vec![error_reply(c, &identifier, &e.to_string())],
            }
        }

        "UpdatePackage" => {
            let Some(id) = package_id(&data) else {
                return vec![error_reply(c, &identifier, "package id is required")];
            };
            let mut update = PackageUpdate::default();
            if data.is_object() {
                match optional_data_string(&data, &["Name", "name"]) {
                    Ok(value) => update.name = value,
                    Err(message) => return vec![error_reply(c, &identifier, &message)],
                }
                if let Some(type_value) = ["PackageType", "package_type", "Type", "type"]
                    .iter()
                    .find_map(|key| data.get(*key))
                {
                    match type_value.as_str().and_then(PackageType::parse) {
                        Some(parsed) => update.package_type = Some(parsed),
                        None => {
                            return vec![error_reply(
                                c,
                                &identifier,
                                "field 'PackageType' must be a recognized package type string",
                            )]
                        }
                    }
                }
                if let Some(channel_value) = ["ChannelId", "channel_id", "channelId"]
                    .iter()
                    .find_map(|key| data.get(*key))
                {
                    match channel_value {
                        Value::Null => update.channel_id = Some(None),
                        other => {
                            let parsed = other
                                .as_u64()
                                .and_then(|n| u32::try_from(n).ok())
                                .or_else(|| other.as_str().and_then(|s| s.parse::<u32>().ok()))
                                .filter(|n| *n > 0);
                            match parsed {
                                Some(channel_id) => update.channel_id = Some(Some(channel_id)),
                                None => {
                                    return vec![error_reply(
                                        c,
                                        &identifier,
                                        "field 'ChannelId' must be a positive integer or null",
                                    )]
                                }
                            }
                        }
                    }
                }
                if let Some(config_value) =
                    data.get("Config").or_else(|| data.get("config"))
                {
                    match packages::parse_config_value(Some(config_value)) {
                        Ok(config) => update.config = Some(config),
                        Err(message) => return vec![error_reply(c, &identifier, &message)],
                    }
                }
            }
            match state.packages.update(id, update) {
                Ok(()) => match state.packages.get(id) {
                    Some(package) => vec![reply(
                        c,
                        &identifier,
                        json!({ "value": id.to_string(), "package": package.to_json() }),
                    )],
                    None => vec![error_reply(c, &identifier, "package not found")],
                },
                Err(e) => vec![error_reply(c, &identifier, &e.to_string())],
            }
        }

        "RemovePackage" => {
            let Some(id) = package_id(&data) else {
                return vec![error_reply(c, &identifier, "package id is required")];
            };
            match state.packages.remove(id) {
                Ok(package) => vec![reply(
                    c,
                    &identifier,
                    json!({ "value": package.id.to_string() }),
                )],
                Err(e) => vec![error_reply(c, &identifier, &e.to_string())],
            }
        }

        "GetSchedules" => {
            let schedules: Vec<Value> = state
                .schedules
                .iter()
                .map(|schedule| schedule.to_json())
                .collect();
            vec![reply(c, &identifier, json!({ "Schedules": schedules }))]
        }

        "AddSchedule" => {
            let channel_value = ["ChannelId", "channel_id", "ChannelID", "channelId"]
                .iter()
                .find_map(|key| data.get(*key));
            let Some(channel_value) = channel_value else {
                return vec![error_reply(c, &identifier, "channel_id is required")];
            };
            let channel_id = match store::parse_channel_id(channel_value) {
                Ok(id) => id,
                Err(message) => return vec![error_reply(c, &identifier, &message)],
            };
            let start_value = ["StartMs", "start_ms", "Start", "start"]
                .iter()
                .find_map(|key| data.get(*key));
            let Some(start_value) = start_value else {
                return vec![error_reply(c, &identifier, "start_ms is required")];
            };
            let start_ms = match store::parse_start_ms(start_value) {
                Ok(value) => value,
                Err(message) => return vec![error_reply(c, &identifier, &message)],
            };
            let note = match data.get("Note").or_else(|| data.get("note")) {
                None | Some(Value::Null) => None,
                Some(Value::String(text)) => {
                    let trimmed = text.trim();
                    if trimmed.is_empty() {
                        None
                    } else {
                        Some(trimmed.to_string())
                    }
                }
                Some(_) => {
                    return vec![error_reply(c, &identifier, "field 'Note' must be a string")]
                }
            };
            if state.channels.get(channel_id).is_none() {
                return vec![error_reply(
                    c,
                    &identifier,
                    &format!("channel {channel_id} not found"),
                )];
            }
            let id = state.next_schedule_id;
            state.next_schedule_id = id.saturating_add(1);
            let mut schedule = ScheduledChannel::new(id, channel_id, start_ms, note);
            if let Err(message) = apply_protocol_schedule_fields(&mut schedule, &data) {
                return vec![error_reply(c, &identifier, &message)];
            }
            if let Err(message) = schedule.validate_event() {
                return vec![error_reply(c, &identifier, &message)];
            }
            let payload = schedule.to_json();
            state.schedules.push(schedule);
            vec![reply(
                c,
                &identifier,
                json!({ "value": id.to_string(), "schedule": payload }),
            )]
        }

        "RemoveSchedule" => {
            let Some(id) = entity_id(&data) else {
                return vec![error_reply(c, &identifier, "schedule id is required")];
            };
            match state.schedules.iter().position(|item| item.id == id) {
                Some(pos) => {
                    let removed = state.schedules.remove(pos);
                    vec![reply(
                        c,
                        &identifier,
                        json!({ "value": removed.id.to_string() }),
                    )]
                }
                None => vec![error_reply(
                    c,
                    &identifier,
                    &format!("schedule {id} not found"),
                )],
            }
        }

        "DescribeChannel" => {
            if let Some(id) = entity_id(&data) {
                if let Some(channel) = state.channels.get(id) {
                    return vec![reply(
                        c,
                        &identifier,
                        json!({
                            "Name": channel.name,
                            "Description": channel.description,
                            "Parameters": [],
                            "ParameterSelections": [],
                            "Categories": [],
                        }),
                    )];
                }
            }
            vec![reply(
                c,
                &identifier,
                json!({
                    "Name": "", "Description": "", "Parameters": [], "ParameterSelections": [],
                    "Categories": [],
                }),
            )]
        }

        "RequestChannelPreview" => vec![reply(c, &identifier, json!({ "ok": true }))],

        _ => {
            if let Some(result) = extended_command(state, c, &data) {
                return match result {
                    Ok(value) => vec![reply(c, &identifier, value)],
                    Err(message) => vec![error_reply(c, &identifier, &message)],
                };
            }
            if let Some(handled) = crate::live_domain::handle(&command, &data, &context) {
                return vec![reply(c, &identifier, handled)];
            }
            if crate::ws_commands::is_known(&command) {
                vec![reply(
                    c,
                    &identifier,
                    json!({
                        "ok": true,
                        "acknowledged": true,
                        "command": command,
                        "note": "known command accepted with generic acknowledgement",
                    }),
                )]
            } else {
                vec![error_reply(
                    c,
                    &identifier,
                    &format!("unknown command '{command}'"),
                )]
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_auth_and_unknown() {
        let mut state = AppState::default();
        let v = handle_command(
            &mut state,
            r#"{"command":"GetLiveStreamVersion","identifier":"i"}"#,
        );
        assert_eq!(v[0]["identifier"], "i");
        assert_eq!(v[0]["data"]["value"], env!("CARGO_PKG_VERSION"));

        let bad = handle_command(
            &mut state,
            r#"{"command":"Authenticate","data":{"Name":"admin"}}"#,
        );
        assert_eq!(bad[0]["data"]["Description"], "invalid credentials");
        let ok = handle_command(
            &mut state,
            r#"{"command":"Authenticate","data":{"Name":"admin","Password":"pw"}}"#,
        );
        assert_eq!(ok[0]["data"]["value"], ADMIN_USER_ID);

        let u = handle_command(&mut state, r#"{"command":"Nope"}"#);
        assert!(u[0]["data"]["Description"]
            .as_str()
            .unwrap()
            .contains("unknown command"));
        let inv = handle_command(&mut state, "not json");
        assert_eq!(inv[0]["data"]["Description"], "invalid JSON");
    }

    #[test]
    fn channel_flow_over_commands() {
        let mut state = AppState::default();
        let added = handle_command(
            &mut state,
            r#"{"command":"AddChannel","identifier":"1","data":{"Name":"Cam 1","Source":"SDI 1"}}"#,
        );
        let id = added[0]["data"]["value"].as_str().unwrap().to_string();
        let list = handle_command(&mut state, r#"{"command":"GetChannels"}"#);
        assert_eq!(list[0]["data"]["Channels"].as_array().unwrap().len(), 1);
        let get = handle_command(
            &mut state,
            &format!(r#"{{"command":"GetChannel","data":{{"value":"{id}"}}}}"#),
        );
        assert_eq!(get[0]["data"]["name"], "Cam 1");
        let removed = handle_command(
            &mut state,
            &format!(r#"{{"command":"RemoveChannel","data":{{"value":{id}}}}}"#),
        );
        assert_eq!(removed[0]["data"]["value"], id);
        assert!(state.channels.list().is_empty());
        let missing = handle_command(
            &mut state,
            &format!(r#"{{"command":"GetChannel","data":{{"value":{id}}}}}"#),
        );
        assert_eq!(missing[0]["data"]["Description"], "channel not found");
    }

    #[test]
    fn source_program_schedule_and_channel_update_commands() {
        let mut state = AppState::default();

        // Sources
        let empty = handle_command(&mut state, r#"{"command":"GetSources","identifier":"s"}"#);
        assert_eq!(empty[0]["identifier"], "s");
        assert_eq!(empty[0]["data"]["Sources"].as_array().unwrap().len(), 0);

        let bad = handle_command(
            &mut state,
            r#"{"command":"AddSource","data":{"Name":"Cam","Kind":"HDMI"}}"#,
        );
        assert!(bad[0]["data"]["Description"]
            .as_str()
            .unwrap()
            .contains("source kind"));

        let added = handle_command(
            &mut state,
            r#"{"command":"AddSource","data":{"Name":"Cam 1","Kind":"SDI","Url":"sdi://1","Config":{"input":1}}}"#,
        );
        let source_id = added[0]["data"]["value"].as_str().unwrap().to_string();
        assert_eq!(source_id, "1");
        assert_eq!(state.sources.get(1).unwrap().config["input"], 1);

        let updated = handle_command(
            &mut state,
            r#"{"command":"UpdateSource","data":{"value":1,"Name":"Cam A","Kind":"NDI","Url":"ndi://cam"}}"#,
        );
        assert_eq!(updated[0]["data"]["value"], "1");
        assert_eq!(updated[0]["data"]["source"]["name"], "Cam A");
        assert_eq!(state.sources.get(1).unwrap().kind, "NDI");

        let listed = handle_command(&mut state, r#"{"command":"GetSources"}"#);
        assert_eq!(listed[0]["data"]["Sources"].as_array().unwrap().len(), 1);
        assert_eq!(listed[0]["data"]["Sources"][0]["name"], "Cam A");

        let removed = handle_command(&mut state, r#"{"command":"RemoveSource","data":{"Id":1}}"#);
        assert_eq!(removed[0]["data"]["value"], "1");
        assert!(state.sources.is_empty());
        let missing = handle_command(
            &mut state,
            r#"{"command":"RemoveSource","data":{"value":1}}"#,
        );
        assert!(missing[0]["data"]["Description"]
            .as_str()
            .unwrap()
            .contains("not found"));

        // Programs
        let programs = handle_command(&mut state, r#"{"command":"GetPrograms"}"#);
        assert_eq!(programs[0]["data"]["Programs"].as_array().unwrap().len(), 0);

        let added = handle_command(
            &mut state,
            r#"{"command":"AddProgram","data":{"Name":"News","Description":"Evening","Renditions":["1080p","720p"]}}"#,
        );
        assert_eq!(added[0]["data"]["value"], "1");
        assert_eq!(state.programs.get(1).unwrap().renditions.len(), 2);

        let updated = handle_command(
            &mut state,
            r#"{"command":"UpdateProgram","data":{"value":"1","Description":"Late"}}"#,
        );
        assert_eq!(updated[0]["data"]["program"]["name"], "News");
        assert_eq!(updated[0]["data"]["program"]["description"], "Late");

        let listed = handle_command(&mut state, r#"{"command":"GetPrograms"}"#);
        assert_eq!(listed[0]["data"]["Programs"].as_array().unwrap().len(), 1);
        let removed = handle_command(&mut state, r#"{"command":"RemoveProgram","data":{"id":1}}"#);
        assert_eq!(removed[0]["data"]["value"], "1");
        assert!(state.programs.is_empty());

        // Channels: AddChannel extended metadata + UpdateChannel
        let added = handle_command(
            &mut state,
            r#"{"command":"AddChannel","data":{"Name":"Studio","Source":"sdi://1","Description":"Main","Program":"News","VideoStream":"v1","AudioStream":"a1","Captioning":true}}"#,
        );
        assert_eq!(added[0]["data"]["value"], "1");
        let channel = state.channels.get(1).unwrap();
        assert_eq!(channel.description, "Main");
        assert_eq!(channel.program, "News");
        assert_eq!(channel.video_stream, "v1");
        assert_eq!(channel.audio_stream, "a1");
        assert!(channel.captioning);

        let updated = handle_command(
            &mut state,
            r#"{"command":"UpdateChannel","data":{"value":1,"Description":"Updated","Program":"Evening","VideoStream":"v2","AudioStream":"a2","Captioning":false}}"#,
        );
        assert_eq!(updated[0]["data"]["value"], "1");
        assert_eq!(updated[0]["data"]["description"], "Updated");
        assert_eq!(updated[0]["data"]["program"], "Evening");
        assert_eq!(updated[0]["data"]["video_stream"], "v2");
        assert_eq!(updated[0]["data"]["audio_stream"], "a2");
        assert_eq!(updated[0]["data"]["captioning"], false);
        assert_eq!(state.channels.get(1).unwrap().name, "Studio");

        let described = handle_command(
            &mut state,
            r#"{"command":"DescribeChannel","data":{"value":1}}"#,
        );
        assert_eq!(described[0]["data"]["Name"], "Studio");
        assert_eq!(described[0]["data"]["Description"], "Updated");

        // Schedules
        let schedules = handle_command(&mut state, r#"{"command":"GetSchedules"}"#);
        assert_eq!(
            schedules[0]["data"]["Schedules"].as_array().unwrap().len(),
            0
        );

        let added = handle_command(
            &mut state,
            r#"{"command":"AddSchedule","data":{"channel_id":1,"start_ms":1700000000000,"note":"Opening"}}"#,
        );
        assert_eq!(added[0]["data"]["value"], "1");
        assert_eq!(added[0]["data"]["schedule"]["note"], "Opening");
        assert_eq!(state.schedules.len(), 1);

        let bad = handle_command(
            &mut state,
            r#"{"command":"AddSchedule","data":{"channel_id":99,"start_ms":1}}"#,
        );
        assert!(bad[0]["data"]["Description"]
            .as_str()
            .unwrap()
            .contains("channel 99 not found"));

        let listed = handle_command(&mut state, r#"{"command":"GetSchedules"}"#);
        assert_eq!(listed[0]["data"]["Schedules"].as_array().unwrap().len(), 1);
        let removed = handle_command(
            &mut state,
            r#"{"command":"RemoveSchedule","data":{"Id":1}}"#,
        );
        assert_eq!(removed[0]["data"]["value"], "1");
        assert!(state.schedules.is_empty());
    }
}
