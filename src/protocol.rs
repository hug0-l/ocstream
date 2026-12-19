//! WebSocket command protocol core for OpenCapture Stream.
//!
//! Command names follow the evidence table `livestream-ws-command-fields.tsv` (for example
//! `GetChannels`, `GetChannel`, `AddChannel`, `RemoveChannel`, `DescribeChannel`,
//! `SubscribeChannels`, `SyncAndGetChannel`, `RequestChannelPreview`,
//! `GetLiveStreamVersion`).  Envelope (evidence): request
//! `{command, data, context?, identifier}`; reply `{command, identifier, data}`.
use serde_json::{json, Value};

use crate::channel::{ChannelDetails, ChannelUpdate};
use crate::http::AppState;
use crate::packages::{self, PackageType, PackageUpdate};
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

/// Protocol commands that change `AppState` and therefore trigger a state-file
/// save (when the state is bound to a state file).
pub const MUTATING_COMMANDS: [&str; 14] = [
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
            let schedule = ScheduledChannel {
                id,
                channel_id,
                start_ms,
                note,
                fired: false,
            };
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
