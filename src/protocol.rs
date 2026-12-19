//! WebSocket command protocol core for OpenCapture Stream.
//!
//! Command names follow the evidence table `livestream-ws-command-fields.tsv` (for example
//! `GetChannels`, `GetChannel`, `AddChannel`, `RemoveChannel`, `DescribeChannel`,
//! `SubscribeChannels`, `SyncAndGetChannel`, `RequestChannelPreview`,
//! `GetLiveStreamVersion`).  Envelope (evidence): request
//! `{command, data, context?, identifier}`; reply `{command, identifier, data}`.
use serde_json::{json, Value};

use crate::http::AppState;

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

fn str_field<'a>(data: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|k| data.get(*k).and_then(Value::as_str))
}

/// Handle one incoming command text frame.
pub fn handle_command(state: &mut AppState, text: &str) -> Vec<Value> {
    let req: Value = match serde_json::from_str(text) {
        Ok(v) => v,
        Err(_) => {
            return vec![json!({"command": "", "identifier": Value::Null,
                "data": {"Description": "invalid JSON"}})];
        }
    };
    let command = req.get("command").and_then(Value::as_str).unwrap_or("").to_string();
    let identifier = req.get("identifier").cloned().unwrap_or(Value::Null);
    let data = req.get("data").cloned().unwrap_or(Value::Null);
    let c = command.as_str();

    match c {
        "GetLiveStreamVersion" | "GetLiveSourceVersion" => {
            vec![reply(c, &identifier, json!({ "value": env!("CARGO_PKG_VERSION") }))]
        }

        "Authenticate" => {
            let name = str_field(&data, &["Name", "Username", "name"]).unwrap_or("").trim();
            let pass = str_field(&data, &["Password", "password"]).unwrap_or("");
            if name.is_empty() || pass.is_empty() {
                vec![error_reply(c, &identifier, "invalid credentials")]
            } else {
                vec![reply(c, &identifier, json!({ "value": ADMIN_USER_ID }))]
            }
        }

        "GetUser" => vec![reply(c, &identifier, json!({
            "Identifier": ADMIN_USER_ID,
            "Name": "admin",
            "Username": "admin",
        }))],

        "GetChannels" | "SubscribeChannels" => {
            let channels: Vec<Value> = state.channels.list().iter().map(|ch| ch.to_json()).collect();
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
            match state.channels.create(name, source) {
                Ok(id) => vec![reply(c, &identifier, json!({ "value": id.to_string() }))],
                Err(e) => vec![error_reply(c, &identifier, &e.to_string())],
            }
        }

        "RemoveChannel" => {
            let Some(id) = value_id(&data) else {
                return vec![error_reply(c, &identifier, "channel id is required")];
            };
            match state.channels.remove(id) {
                Ok(ch) => vec![reply(c, &identifier, json!({ "value": ch.id.to_string() }))],
                Err(e) => vec![error_reply(c, &identifier, &e.to_string())],
            }
        }

        "DescribeChannel" => vec![reply(c, &identifier, json!({
            "Name": "", "Description": "", "Parameters": [], "ParameterSelections": [],
            "Categories": [],
        }))],

        "RequestChannelPreview" => vec![reply(c, &identifier, json!({ "ok": true }))],

        _ => vec![error_reply(c, &identifier, &format!("unknown command '{command}'"))],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_auth_and_unknown() {
        let mut state = AppState::default();
        let v = handle_command(&mut state, r#"{"command":"GetLiveStreamVersion","identifier":"i"}"#);
        assert_eq!(v[0]["identifier"], "i");
        assert_eq!(v[0]["data"]["value"], env!("CARGO_PKG_VERSION"));

        let bad = handle_command(&mut state, r#"{"command":"Authenticate","data":{"Name":"admin"}}"#);
        assert_eq!(bad[0]["data"]["Description"], "invalid credentials");
        let ok = handle_command(&mut state, r#"{"command":"Authenticate","data":{"Name":"admin","Password":"pw"}}"#);
        assert_eq!(ok[0]["data"]["value"], ADMIN_USER_ID);

        let u = handle_command(&mut state, r#"{"command":"Nope"}"#);
        assert!(u[0]["data"]["Description"].as_str().unwrap().contains("unknown command"));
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
}
