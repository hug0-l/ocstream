//! Stateful handlers for Live Stream domain commands beyond the dedicated
//! channel/program/source/package routes: entity CRUD for encoders, streams,
//! renditions, segments, materials, variants, calendar events, users and
//! authentications, plus subscriptions and conditions.
//!
//! Entities are kept in an in-process domain store keyed by collection name.
//! Reply envelopes use the protocol's `{command, identifier, data}` shape.

use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};

use serde_json::{json, Value};

#[derive(Default)]
struct Domain {
    entities: BTreeMap<String, BTreeMap<String, Value>>,
    subscriptions: BTreeMap<String, Value>,
    next_id: u64,
}

fn domain() -> &'static Mutex<Domain> {
    static DOMAIN: OnceLock<Mutex<Domain>> = OnceLock::new();
    DOMAIN.get_or_init(|| Mutex::new(Domain::default()))
}

fn entity_id(data: &Value, context: &Value) -> Option<String> {
    for key in ["Identifier", "identifier", "Id", "id"] {
        if let Some(v) = data.get(key) {
            if let Some(s) = v.as_str() {
                if !s.trim().is_empty() {
                    return Some(s.trim().to_string());
                }
            }
            if let Some(n) = v.as_u64() {
                return Some(n.to_string());
            }
        }
    }
    if let Some(v) = data.get("value") {
        if let Some(s) = v.as_str() {
            if !s.trim().is_empty() {
                return Some(s.trim().to_string());
            }
        }
        if let Some(n) = v.as_u64() {
            return Some(n.to_string());
        }
    }
    if let Some(s) = context.as_str() {
        if !s.trim().is_empty() {
            return Some(s.trim().to_string());
        }
    }
    if let Some(s) = context.get("Identifier").and_then(Value::as_str) {
        return Some(s.to_string());
    }
    None
}

fn collection_for(command: &str) -> Option<(&'static str, &'static str, &'static str)> {
    // (verb prefix, type name, field token)
    const TYPES: [(&'static str, &'static str, &'static str); 14] = [
        ("CalendarEvent", "CalendarEvent", "CalendarEvents"),
        ("Encoder", "Encoder", "Encoders"),
        ("PackageVariant", "Variant", "PackageVariants"),
        ("RenditionSegment", "Segment", "RenditionSegments"),
        ("RenditionTrack", "RenditionTrack", "RenditionTracks"),
        ("Rendition", "Rendition", "Renditions"),
        ("SegmentMaterial", "Material", "SegmentMaterials"),
        ("SourceTrack", "SourceTrack", "SourceTracks"),
        ("TextTrack", "TextTrack", "TextTracks"),
        ("Source", "Source", "Sources"),
        ("Program", "Program", "Programs"),
        ("Package", "Package", "Packages"),
        ("Channel", "Channel", "Channels"),
        ("EncoderStream", "Stream", "EncoderStreams"),
    ];
    // 
    let mut sorted: Vec<(&'static str, &'static str, &'static str)> = TYPES.to_vec();
    sorted.sort_by_key(|(t, _, _)| std::cmp::Reverse(t.len()));
    for (token, ty, plural) in sorted {
        if let Some(rest) = command.strip_prefix("Add").or_else(|| command.strip_prefix("Update"))
            .or_else(|| command.strip_prefix("Remove"))
            .or_else(|| command.strip_prefix("Copy"))
            .or_else(|| command.strip_prefix("Get"))
            .or_else(|| command.strip_prefix("Describe"))
            .or_else(|| command.strip_prefix("Subscribe"))
            .or_else(|| command.strip_prefix("Unsubscribe"))
        {
            if rest == token {
                let verb = if command.starts_with("Add") { "Add" }
                    else if command.starts_with("Update") { "Update" }
                    else if command.starts_with("Remove") { "Remove" }
                    else if command.starts_with("Copy") { "Copy" }
                    else if command.starts_with("Get") { "Get" }
                    else if command.starts_with("Describe") { "Describe" }
                    else if command.starts_with("Subscribe") { "Subscribe" }
                    else { "Unsubscribe" };
                return Some((verb, ty, plural));
            }
        }
    }
    None
}

fn inventory_plural(command: &str) -> Option<&'static str> {
    const PAIRS: [(&str, &str); 15] = [
        ("Encoder", "Encoders"),
        ("Source", "Sources"),
        ("Package", "Packages"),
        ("PackageVariant", "PackageVariants"),
        ("RenditionSegment", "RenditionSegments"),
        ("Rendition", "Renditions"),
        ("SourceTrack", "SourceTracks"),
        ("TextTrack", "TextTracks"),
        ("SegmentMaterial", "SegmentMaterials"),
        ("Material", "SegmentMaterials"),
        ("Program", "Programs"),
        ("Machine", "Machines"),
        ("Authentication", "Authentications"),
        ("StartCondition", "StartConditions"),
        ("EndCondition", "EndConditions"),
    ];
    for (token, plural) in PAIRS {
        if command == format!("Get{token}Inventory") {
            return Some(plural);
        }
    }
    None
}

fn brief(entity: &Value) -> Value {
    json!({
        "Identifier": entity.get("Identifier").or_else(|| entity.get("id")).cloned().unwrap_or(Value::Null),
        "Name": entity.get("Name").cloned().unwrap_or(json!("")),
        "Description": entity.get("Description").cloned().unwrap_or(json!("")),
    })
}

/// Handle one command; returns reply `data` when the command belongs to this
/// generic domain layer.
pub fn handle(command: &str, data: &Value, context: &Value) -> Option<Value> {
    // Inventory/list commands.
    if command.starts_with("Get") && command.ends_with("Inventory") {
        let plural = inventory_plural(command)?;
        let guard = domain().lock().unwrap_or_else(|e| e.into_inner());
        let items: Vec<Value> = guard.entities.get(plural).map(|m| m.values().cloned().collect()).unwrap_or_default();
        return Some(json!({ plural: items, "value": items, "Count": items.len() }));
    }
    if command.starts_with("Subscribe") && command.ends_with("s") && command != "SubscribeStatus" {
        // Subscription to a collection: record identifier and return empty ack.
        let mut guard = domain().lock().unwrap_or_else(|e| e.into_inner());
        guard.subscriptions.insert(command.to_string(), json!({"subscribed": true}));
        return Some(json!({}));
    }
    if command.starts_with("Unsubscribe") {
        let mut guard = domain().lock().unwrap_or_else(|e| e.into_inner());
        guard.subscriptions.remove(command);
        return Some(json!({}));
    }
    // Legal/licence commands are disabled in this OSS build but still answer.
    for cmd in [
        "ActivateLicense",
        "ActivateLicenseOffline",
        "DeactivateLicense",
        "GetEntitlementState",
        "GetDaysUntilExpiration",
        "GetInstallationIdentifier",
        "SubscribeLicense",
    ] {
        if command == cmd {
            return Some(json!({
                "acknowledged": true,
                "licensed": true,
                "value": "OpenCapture-Stream",
                "licensing": "disabled (open-source build)",
            }));
        }
    }
    if command == "GetServiceTag" || command == "GetConfiguration" || command == "PutConfiguration" {
        let mut guard = domain().lock().unwrap_or_else(|e| e.into_inner());
        if command == "PutConfiguration" {
            let id = entity_id(data, context).unwrap_or_else(|| "Configuration".into());
            let obj = if data.is_object() { data.clone() } else { json!({}) };
            guard.entities.entry("Configuration".into()).or_default().insert(id.clone(), obj);
            return Some(json!({"value": id}));
        }
        if command == "GetServiceTag" {
            return Some(json!({"value": "OpenCapture-Stream"}));
        }
        let items: Vec<Value> = guard.entities.get("Configuration").map(|m| m.values().cloned().collect()).unwrap_or_default();
        return Some(json!({"Configuration": items, "value": if items.is_empty() { Value::Null } else { items[0].clone() }}));
    }
    if command == "ImportSystemConfiguration" {
        let mut guard = domain().lock().unwrap_or_else(|e| e.into_inner());
        guard.entities.entry("Import".into()).or_default().insert("last".into(), json!({"xml": data.get("value").cloned().unwrap_or(Value::Null)}));
        return Some(json!({"value": true}));
    }
    if command == "ChangePassword" {
        let id = entity_id(data, context).unwrap_or_else(|| "admin".into());
        let mut guard = domain().lock().unwrap_or_else(|e| e.into_inner());
        let mut entity = data.clone();
        if let Some(obj) = entity.as_object_mut() {
            obj.remove("Password");
            obj.remove("PreviousPassword");
        }
        guard.entities.entry("User".into()).or_default().insert(id.clone(), entity);
        return Some(json!({"value": id}));
    }
    if matches!(
        command,
        "PrioritizeRenditionSegments"
            | "ReorderSegmentMaterials"
            | "SetActiveSegmentCommand"
            | "SetSegmentStartCondition"
            | "SetSegmentEndCondition"
            | "AssignSource"
            | "RequestSourcePreview"
            | "Active"
            | "AddAuthentication"
            | "RemoveAuthentication"
            | "GetAuthentication"
            | "GetNewAuthenticationDetails"
            | "GetRefreshedAuthenticationDetails"
            | "GetResourceDetails"
            | "GetResourcePreview"
            | "StartSource"
            | "StopSource"
            | "SubscribeThumbnail"
            | "UnsubscribeThumbnail"
    ) {
        let mut guard = domain().lock().unwrap_or_else(|e| e.into_inner());
        let id = guard.next_id + 1;
        guard.next_id = id;
        guard.entities.entry(command.to_string()).or_default().insert(id.to_string(), json!({"request": data, "context": context}));
        return Some(json!({"ok": true, "acknowledged": true, "value": id.to_string()}));
    }
    let (verb, ty, plural) = collection_for(command)?;
    let mut guard = domain().lock().unwrap_or_else(|e| e.into_inner());
    match verb {
        "Add" => {
            let id = entity_id(data, context).unwrap_or_else(|| {
                guard.next_id += 1;
                format!("{ty}-{}", guard.next_id)
            });
            let mut entity = if data.is_object() { data.clone() } else { json!({}) };
            if let Some(obj) = entity.as_object_mut() {
                obj.insert("Identifier".into(), json!(id));
            }
            guard.entities.entry(plural.to_string()).or_default().insert(id.clone(), entity);
            Some(json!({ "value": id, "Identifier": id }))
        }
        "Update" => {
            let id = entity_id(data, context)?;
            let map = guard.entities.entry(plural.to_string()).or_default();
            let entry = map.entry(id.clone()).or_insert_with(|| json!({"Identifier": id}));
            if let (Some(dst), Some(src)) = (entry.as_object_mut(), data.as_object()) {
                for (k, v) in src {
                    dst.insert(k.clone(), v.clone());
                }
                dst.insert("Identifier".into(), json!(id));
            }
            Some(json!({ "value": id }))
        }
        "Remove" => {
            let id = entity_id(data, context)?;
            let removed = guard.entities.get_mut(plural).and_then(|m| m.remove(&id)).is_some();
            Some(json!({ "value": id, "removed": removed }))
        }
        "Copy" => {
            let src_id = entity_id(data, context)?;
            guard.next_id += 1;
            let new_id = format!("{ty}-copy-{}", guard.next_id);
            let source = guard.entities.get(plural).and_then(|m| m.get(&src_id)).cloned().unwrap_or_else(|| json!({}));
            let mut entity = source;
            if let Some(obj) = entity.as_object_mut() {
                obj.insert("Identifier".into(), json!(new_id));
            }
            guard.entities.entry(plural.to_string()).or_default().insert(new_id.clone(), entity);
            Some(json!({ "value": new_id, "Identifier": new_id }))
        }
        "Get" => {
            let id = entity_id(data, context);
            let found = id
                .as_ref()
                .and_then(|i| guard.entities.get(plural).and_then(|m| m.get(i)).cloned())
                .or_else(|| {
                    guard.entities.get(plural).and_then(|m| {
                        if m.len() == 1 { m.values().next().cloned() } else { None }
                    })
                });
            Some(found.unwrap_or_else(|| json!({"value": Value::Null})))
        }
        "Describe" => {
            let id = entity_id(data, context);
            let found = id.as_ref().and_then(|i| guard.entities.get(plural).and_then(|m| m.get(i)).cloned());
            Some(found.map(|e| brief(&e)).unwrap_or(json!({
                "Identifier": data.get("Identifier").cloned().unwrap_or(Value::Null),
                "Name": data.get("Name").cloned().unwrap_or(json!("")),
                "Description": "",
            })))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crud_lifecycle_for_encoder_stream_and_renditions() {
        let added = handle("AddEncoder", &json!({"Name": "Enc A", "Identifier": "enc-1"}), &Value::Null).unwrap();
        assert_eq!(added["value"], "enc-1");
        let updated = handle("UpdateEncoder", &json!({"Identifier": "enc-1", "Description": "main"}), &Value::Null).unwrap();
        assert_eq!(updated["value"], "enc-1");
        let got = handle("GetEncoder", &json!({"value": "enc-1"}), &Value::Null).unwrap();
        assert_eq!(got["Name"], "Enc A");
        assert_eq!(got["Description"], "main");
        let brief = handle("DescribeEncoder", &json!({"Identifier": "enc-1"}), &Value::Null).unwrap();
        assert_eq!(brief["Name"], "Enc A");
        let inv = handle("GetEncoderInventory", &Value::Null, &Value::Null).unwrap();
        assert_eq!(inv["Count"], 1);
        let copied = handle("CopyEncoder", &json!({"Identifier": "enc-1"}), &Value::Null).unwrap();
        let new_id = copied["value"].as_str().unwrap().to_string();
        assert_ne!(new_id, "enc-1");
        assert_eq!(handle("GetEncoderInventory", &Value::Null, &Value::Null).unwrap()["Count"], 2);
        let removed = handle("RemoveEncoder", &json!({"value": "enc-1"}), &Value::Null).unwrap();
        assert_eq!(removed["removed"], true);
        assert_eq!(handle("GetEncoderInventory", &Value::Null, &Value::Null).unwrap()["Count"], 1);

        // Nested collections are distinguished from shorter type tokens.
        handle("AddRenditionSegment", &json!({"Identifier": "seg-1", "Name": "S"}), &Value::Null).unwrap();
        handle("AddSegmentMaterial", &json!({"Identifier": "mat-1", "Name": "M"}), &Value::Null).unwrap();
        assert_eq!(handle("GetRenditionSegment", &json!({"value": "seg-1"}), &Value::Null).unwrap()["Name"], "S");
        assert_eq!(handle("GetSegmentMaterial", &json!({"value": "mat-1"}), &Value::Null).unwrap()["Name"], "M");
        assert_ne!(handle("GetRenditionSegment", &json!({"value": "mat-1"}), &Value::Null).unwrap()["Name"], "M");
    }

    #[test]
    fn subscriptions_conditions_and_disabled_licensing() {
        assert_eq!(handle("SubscribeEncoders", &Value::Null, &Value::Null).unwrap(), json!({}));
        assert_eq!(handle("UnsubscribeEncoders", &Value::Null, &Value::Null).unwrap(), json!({}));
        let active = handle("SetActiveSegmentCommand", &json!({"value": "seg-9"}), &Value::Null).unwrap();
        assert_eq!(active["acknowledged"], true);
        let lic = handle("ActivateLicense", &json!({"value": "KEY"}), &Value::Null).unwrap();
        assert_eq!(lic["licensing"], "disabled (open-source build)");
        assert!(handle("GetServiceTag", &Value::Null, &Value::Null).unwrap()["value"].as_str().is_some());
        let put = handle("PutConfiguration", &json!({"Identifier": "cfg", "Name": "Global"}), &Value::Null).unwrap();
        assert_eq!(put["value"], "cfg");
        let got = handle("GetConfiguration", &Value::Null, &Value::Null).unwrap();
        assert_eq!(got["Configuration"][0]["Name"], "Global");
    }
}
