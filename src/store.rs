//! In-memory stores and validation helpers for OpenCapture Stream:
//! capture sources, programs, schedules, runtime settings, and asset storage
//! under `data/assets/`.
//!
//! All validation is pure and deterministic; only the asset helpers touch the
//! filesystem (`data/assets/`). No outbound network I/O is performed here.

use std::fmt;
use std::fs;
use std::path::PathBuf;

use chrono::{Datelike, Timelike};
use chrono_tz::Tz;
use serde_json::{json, Map, Value};

/// Accepted capture source kinds.
pub const SOURCE_KINDS: [&str; 6] = ["SDI", "TS", "RTMP", "SRT", "NDI", "ST2110"];

/// Maximum decoded asset size accepted through `POST /api/assets`.
pub const ASSET_MAX_BYTES: usize = 5 * 1024 * 1024;

/// Directory (relative to the process working directory) holding uploaded assets.
pub const ASSET_DIR: &str = "data/assets";

/// The seven Settings tab sections, in documented UI order.
pub const SETTINGS_SECTIONS: [&str; 7] = [
    "network",
    "external_resources",
    "notifications",
    "thumbnails",
    "social_accounts",
    "audio_descriptions",
    "advanced",
];

/// Shared store error used by sources, programs, and import helpers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreError {
    NotFound(String),
    Invalid(String),
}

impl StoreError {
    pub fn message(&self) -> &str {
        match self {
            StoreError::NotFound(message) | StoreError::Invalid(message) => message,
        }
    }
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message())
    }
}

impl std::error::Error for StoreError {}

/* ------------------------------------------------------------------------- */
/* Sources                                                                   */
/* ------------------------------------------------------------------------- */

#[derive(Debug, Clone, PartialEq)]
pub struct Source {
    pub id: u32,
    pub name: String,
    pub kind: String,
    pub url: String,
    pub config: Value,
}

impl Source {
    pub fn to_json(&self) -> Value {
        json!({
            "id": self.id,
            "name": self.name,
            "kind": self.kind,
            "url": self.url,
            "config": self.config,
        })
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SourcePatch {
    pub name: Option<String>,
    pub kind: Option<String>,
    pub url: Option<String>,
    pub config: Option<Value>,
}

fn normalize_kind(kind: &str) -> Result<String, StoreError> {
    let normalized = kind.trim().to_ascii_uppercase();
    if SOURCE_KINDS.contains(&normalized.as_str()) {
        Ok(normalized)
    } else {
        Err(StoreError::Invalid(format!(
            "source kind must be one of {}",
            SOURCE_KINDS.join(", ")
        )))
    }
}

fn normalize_source_name(name: &str) -> Result<String, StoreError> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(StoreError::Invalid("source name must not be empty".into()));
    }
    Ok(trimmed.to_string())
}

fn normalize_config(config: Option<Value>) -> Value {
    match config {
        None | Some(Value::Null) => json!({}),
        Some(value) => value,
    }
}

/// In-memory capture source collection. IDs start at 1 and are monotonic.
#[derive(Debug, Clone, PartialEq)]
pub struct SourceStore {
    items: Vec<Source>,
    next_id: u32,
}

impl Default for SourceStore {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            next_id: 1,
        }
    }
}

impl SourceStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn list(&self) -> &[Source] {
        &self.items
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn get(&self, id: u32) -> Option<&Source> {
        self.items.iter().find(|source| source.id == id)
    }

    pub fn create(
        &mut self,
        name: &str,
        kind: &str,
        url: &str,
        config: Option<Value>,
    ) -> Result<u32, StoreError> {
        let name = normalize_source_name(name)?;
        let kind = normalize_kind(kind)?;
        let id = self.next_id;
        let next = id
            .checked_add(1)
            .ok_or_else(|| StoreError::Invalid("source id space is exhausted".into()))?;
        self.next_id = next;
        self.items.push(Source {
            id,
            name,
            kind,
            url: url.trim().to_string(),
            config: normalize_config(config),
        });
        Ok(id)
    }

    pub fn update(&mut self, id: u32, patch: SourcePatch) -> Result<&Source, StoreError> {
        let source = self
            .items
            .iter_mut()
            .find(|source| source.id == id)
            .ok_or_else(|| StoreError::NotFound(format!("source {id} not found")))?;
        if let Some(name) = patch.name {
            source.name = normalize_source_name(&name)?;
        }
        if let Some(kind) = patch.kind {
            source.kind = normalize_kind(&kind)?;
        }
        if let Some(url) = patch.url {
            source.url = url.trim().to_string();
        }
        if let Some(config) = patch.config {
            source.config = normalize_config(Some(config));
        }
        Ok(source)
    }

    pub fn remove(&mut self, id: u32) -> Result<Source, StoreError> {
        let pos = self
            .items
            .iter()
            .position(|source| source.id == id)
            .ok_or_else(|| StoreError::NotFound(format!("source {id} not found")))?;
        Ok(self.items.remove(pos))
    }

    /// Replace all sources from JSON objects (used by config import). IDs are
    /// reassigned sequentially from 1.
    pub fn replace_from_values(&mut self, items: &[Value]) -> Result<usize, StoreError> {
        let mut replacement = SourceStore::new();
        for (index, item) in items.iter().enumerate() {
            let obj = item.as_object().ok_or_else(|| {
                StoreError::Invalid(format!("sources[{index}] must be a JSON object"))
            })?;
            let name = match obj.get("name") {
                Some(Value::String(name)) => name.as_str(),
                Some(_) => {
                    return Err(StoreError::Invalid(format!(
                        "sources[{index}].name must be a string"
                    )))
                }
                None => {
                    return Err(StoreError::Invalid(format!(
                        "sources[{index}].name is required"
                    )))
                }
            };
            let kind = match obj.get("kind") {
                Some(Value::String(kind)) => kind.as_str(),
                Some(_) => {
                    return Err(StoreError::Invalid(format!(
                        "sources[{index}].kind must be a string"
                    )))
                }
                None => {
                    return Err(StoreError::Invalid(format!(
                        "sources[{index}].kind is required"
                    )))
                }
            };
            let url = match obj.get("url") {
                None | Some(Value::Null) => "",
                Some(Value::String(url)) => url.as_str(),
                Some(_) => {
                    return Err(StoreError::Invalid(format!(
                        "sources[{index}].url must be a string"
                    )))
                }
            };
            let config = obj.get("config").cloned();
            replacement
                .create(name, kind, url, config)
                .map_err(|err| StoreError::Invalid(format!("sources[{index}]: {err}")))?;
        }
        *self = replacement;
        Ok(self.items.len())
    }

    /// Persistable snapshot: `{"next_id": N, "items": [source...]}` where
    /// `next_id` is the id the next created source will receive.
    pub fn snapshot_json(&self) -> Value {
        let items: Vec<Value> = self.items.iter().map(Source::to_json).collect();
        json!({
            "next_id": self.next_id,
            "items": items,
        })
    }

    /// Restore a source store from [`Self::snapshot_json`] output. Unknown
    /// fields are ignored; existing ids and the next id are preserved.
    pub fn from_snapshot_json(value: &Value) -> Result<Self, String> {
        let obj = value
            .as_object()
            .ok_or_else(|| "sources must be a JSON object".to_string())?;
        let items = match obj.get("items") {
            Some(Value::Array(items)) => items,
            Some(_) => return Err("sources.items must be an array".into()),
            None => return Err("sources.items is required".into()),
        };
        let mut store = SourceStore::new();
        let mut max_id: u32 = 0;
        for (index, item) in items.iter().enumerate() {
            let entry = item
                .as_object()
                .ok_or_else(|| format!("sources.items[{index}] must be a JSON object"))?;
            let id = positive_id(entry.get("id"))
                .map_err(|err| format!("sources.items[{index}]: {err}"))?;
            if store.get(id).is_some() {
                return Err(format!(
                    "sources.items[{index}]: duplicate source id {id}"
                ));
            }
            let name = match entry.get("name") {
                Some(Value::String(name)) => name.as_str(),
                Some(_) => return Err(format!("sources.items[{index}].name must be a string")),
                None => return Err(format!("sources.items[{index}].name is required")),
            };
            let kind = match entry.get("kind") {
                Some(Value::String(kind)) => kind.as_str(),
                Some(_) => return Err(format!("sources.items[{index}].kind must be a string")),
                None => return Err(format!("sources.items[{index}].kind is required")),
            };
            let url = match entry.get("url") {
                None | Some(Value::Null) => String::new(),
                Some(Value::String(url)) => url.trim().to_string(),
                Some(_) => return Err(format!("sources.items[{index}].url must be a string")),
            };
            let name = normalize_source_name(name)
                .map_err(|err| format!("sources.items[{index}]: {err}"))?;
            let kind =
                normalize_kind(kind).map_err(|err| format!("sources.items[{index}]: {err}"))?;
            max_id = max_id.max(id);
            store.items.push(Source {
                id,
                name,
                kind,
                url,
                config: normalize_config(entry.get("config").cloned()),
            });
        }
        let declared = optional_next_id(obj.get("next_id"), "sources.next_id")?;
        store.next_id = match declared {
            Some(next) => next.max(max_id.saturating_add(1)),
            None => max_id.saturating_add(1).max(1),
        };
        Ok(store)
    }
}

fn positive_id(raw: Option<&Value>) -> Result<u32, String> {
    match raw {
        Some(value) => value
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .filter(|n| *n > 0)
            .ok_or_else(|| "id must be a positive integer".to_string()),
        None => Err("id is required".into()),
    }
}

fn optional_next_id(raw: Option<&Value>, context: &str) -> Result<Option<u32>, String> {
    match raw {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .map(Some)
            .ok_or_else(|| format!("{context} must be a non-negative integer")),
    }
}

/* ------------------------------------------------------------------------- */
/* Programs                                                                  */
/* ------------------------------------------------------------------------- */

#[derive(Debug, Clone, PartialEq)]
pub struct Program {
    pub id: u32,
    pub name: String,
    pub description: String,
    pub renditions: Vec<Value>,
}

impl Program {
    pub fn to_json(&self) -> Value {
        json!({
            "id": self.id,
            "name": self.name,
            "description": self.description,
            "renditions": self.renditions,
        })
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProgramPatch {
    pub name: Option<String>,
    pub description: Option<String>,
    pub renditions: Option<Vec<Value>>,
}

fn normalize_program_name(name: &str) -> Result<String, StoreError> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(StoreError::Invalid("program name must not be empty".into()));
    }
    Ok(trimmed.to_string())
}

/// In-memory program collection. IDs start at 1 and are monotonic.
#[derive(Debug, Clone, PartialEq)]
pub struct ProgramStore {
    items: Vec<Program>,
    next_id: u32,
}

impl Default for ProgramStore {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            next_id: 1,
        }
    }
}

impl ProgramStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn list(&self) -> &[Program] {
        &self.items
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn get(&self, id: u32) -> Option<&Program> {
        self.items.iter().find(|program| program.id == id)
    }

    pub fn create(
        &mut self,
        name: &str,
        description: &str,
        renditions: Vec<Value>,
    ) -> Result<u32, StoreError> {
        let name = normalize_program_name(name)?;
        let id = self.next_id;
        let next = id
            .checked_add(1)
            .ok_or_else(|| StoreError::Invalid("program id space is exhausted".into()))?;
        self.next_id = next;
        self.items.push(Program {
            id,
            name,
            description: description.trim().to_string(),
            renditions,
        });
        Ok(id)
    }

    pub fn update(&mut self, id: u32, patch: ProgramPatch) -> Result<&Program, StoreError> {
        let program = self
            .items
            .iter_mut()
            .find(|program| program.id == id)
            .ok_or_else(|| StoreError::NotFound(format!("program {id} not found")))?;
        if let Some(name) = patch.name {
            program.name = normalize_program_name(&name)?;
        }
        if let Some(description) = patch.description {
            program.description = description.trim().to_string();
        }
        if let Some(renditions) = patch.renditions {
            program.renditions = renditions;
        }
        Ok(program)
    }

    pub fn remove(&mut self, id: u32) -> Result<Program, StoreError> {
        let pos = self
            .items
            .iter()
            .position(|program| program.id == id)
            .ok_or_else(|| StoreError::NotFound(format!("program {id} not found")))?;
        Ok(self.items.remove(pos))
    }

    /// Duplicate a program with its full nested rendition tree. The copy is
    /// named `<name> copy` (clamped to 120 characters) and receives a fresh id.
    pub fn copy(&mut self, id: u32) -> Result<u32, StoreError> {
        let source = self
            .get(id)
            .cloned()
            .ok_or_else(|| StoreError::NotFound(format!("program {id} not found")))?;
        let base = format!("{} copy", source.name);
        let name: String = if base.chars().count() > 120 {
            base.chars().take(120).collect()
        } else {
            base
        };
        self.create(&name, &source.description, source.renditions)
    }

    /// Replace all programs from JSON objects (used by config import). IDs are
    /// reassigned sequentially from 1.
    pub fn replace_from_values(&mut self, items: &[Value]) -> Result<usize, StoreError> {
        let mut replacement = ProgramStore::new();
        for (index, item) in items.iter().enumerate() {
            let obj = item.as_object().ok_or_else(|| {
                StoreError::Invalid(format!("programs[{index}] must be a JSON object"))
            })?;
            let name = match obj.get("name") {
                Some(Value::String(name)) => name.as_str(),
                Some(_) => {
                    return Err(StoreError::Invalid(format!(
                        "programs[{index}].name must be a string"
                    )))
                }
                None => {
                    return Err(StoreError::Invalid(format!(
                        "programs[{index}].name is required"
                    )))
                }
            };
            let description = match obj.get("description") {
                None | Some(Value::Null) => "",
                Some(Value::String(description)) => description.as_str(),
                Some(_) => {
                    return Err(StoreError::Invalid(format!(
                        "programs[{index}].description must be a string"
                    )))
                }
            };
            let renditions = match obj.get("renditions") {
                None | Some(Value::Null) => Vec::new(),
                Some(Value::Array(items)) => items.clone(),
                Some(_) => {
                    return Err(StoreError::Invalid(format!(
                        "programs[{index}].renditions must be an array"
                    )))
                }
            };
            replacement
                .create(name, description, renditions)
                .map_err(|err| StoreError::Invalid(format!("programs[{index}]: {err}")))?;
        }
        *self = replacement;
        Ok(self.items.len())
    }

    /// Persistable snapshot: `{"next_id": N, "items": [program...]}` where
    /// `next_id` is the id the next created program will receive.
    pub fn snapshot_json(&self) -> Value {
        let items: Vec<Value> = self.items.iter().map(Program::to_json).collect();
        json!({
            "next_id": self.next_id,
            "items": items,
        })
    }

    /// Restore a program store from [`Self::snapshot_json`] output. Unknown
    /// fields are ignored; existing ids and the next id are preserved.
    pub fn from_snapshot_json(value: &Value) -> Result<Self, String> {
        let obj = value
            .as_object()
            .ok_or_else(|| "programs must be a JSON object".to_string())?;
        let items = match obj.get("items") {
            Some(Value::Array(items)) => items,
            Some(_) => return Err("programs.items must be an array".into()),
            None => return Err("programs.items is required".into()),
        };
        let mut store = ProgramStore::new();
        let mut max_id: u32 = 0;
        for (index, item) in items.iter().enumerate() {
            let entry = item
                .as_object()
                .ok_or_else(|| format!("programs.items[{index}] must be a JSON object"))?;
            let id = positive_id(entry.get("id"))
                .map_err(|err| format!("programs.items[{index}]: {err}"))?;
            if store.get(id).is_some() {
                return Err(format!(
                    "programs.items[{index}]: duplicate program id {id}"
                ));
            }
            let name = match entry.get("name") {
                Some(Value::String(name)) => name.as_str(),
                Some(_) => return Err(format!("programs.items[{index}].name must be a string")),
                None => return Err(format!("programs.items[{index}].name is required")),
            };
            let description = match entry.get("description") {
                None | Some(Value::Null) => String::new(),
                Some(Value::String(text)) => text.trim().to_string(),
                Some(_) => {
                    return Err(format!(
                        "programs.items[{index}].description must be a string"
                    ))
                }
            };
            let renditions = match entry.get("renditions") {
                None | Some(Value::Null) => Vec::new(),
                Some(Value::Array(items)) => items.clone(),
                Some(_) => {
                    return Err(format!(
                        "programs.items[{index}].renditions must be an array"
                    ))
                }
            };
            let name = normalize_program_name(name)
                .map_err(|err| format!("programs.items[{index}]: {err}"))?;
            max_id = max_id.max(id);
            store.items.push(Program {
                id,
                name,
                description,
                renditions,
            });
        }
        let declared = optional_next_id(obj.get("next_id"), "programs.next_id")?;
        store.next_id = match declared {
            Some(next) => next.max(max_id.saturating_add(1)),
            None => max_id.saturating_add(1).max(1),
        };
        Ok(store)
    }
}

/* ------------------------------------------------------------------------- */
/* Schedules                                                                 */
/* ------------------------------------------------------------------------- */

/// One scheduled channel activation (epoch milliseconds `start_ms`).
///
/// `fired` becomes true once the schedule executor has started the channel for
/// this occurrence; fired schedules never start a channel again. Recurring
/// schedules re-arm on the next occurrence after firing until their end/range
/// bound is reached.
///
/// The event fields (`recurrence`, `weekdays`, `end_ms`, `range_*`, `time_*`,
/// `title`) are optional on load and default to a one-off activation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduledChannel {
    pub id: u32,
    pub channel_id: u32,
    pub start_ms: u64,
    pub note: Option<String>,
    pub fired: bool,
    /// `once`, `daily`, `weekly` or `monthly`.
    pub recurrence: String,
    /// Weekday numbers, 0 = Sunday .. 6 = Saturday, sorted and deduplicated.
    pub weekdays: Vec<u8>,
    /// Anchor day-of-month (1..=31) for monthly recurrences so month-end
    /// clamping (for example the 31st -> Feb 28/29 -> Mar 31) stays stable
    /// across re-arms. Defaults to the day of `start_ms` for legacy loads.
    pub month_day: Option<u8>,
    /// Optional IANA timezone name (for example `America/New_York`) for local
    /// wall-clock recurrence, weekday and event-window evaluation across DST.
    /// When `None`, the legacy fixed `tz_offset_minutes` offset is used.
    pub timezone: Option<String>,
    /// Monthly recurrence mode: `anchor_day` (legacy), `nth_weekday` or
    /// `all_matching_weekdays`.
    pub monthly_mode: String,
    /// Signed ordinal for `nth_weekday` (`1..=5` from month start, or
    /// `-1..=-5` from month end).
    pub ordinal: Option<i8>,
    /// Local timezone offset east of UTC in minutes (for example UTC+8 = 480).
    /// `time_start`/`time_end` and recurrence day/weekday/month-day matching are
    /// evaluated in local wall-clock time (`start_ms + tz_offset_minutes`);
    /// legacy schedules default to 0 (UTC).
    pub tz_offset_minutes: i32,
    /// Optional event end (epoch ms); must be after `start_ms`.
    pub end_ms: Option<u64>,
    /// Optional recurrence range start (epoch ms).
    pub range_start_ms: Option<u64>,
    /// Optional recurrence range end (epoch ms).
    pub range_end_ms: Option<u64>,
    /// Optional daily event-time window start (`HH:MM`).
    pub time_start: Option<String>,
    /// Optional daily event-time window end (`HH:MM`).
    pub time_end: Option<String>,
    /// Optional event title.
    pub title: Option<String>,
}

impl ScheduledChannel {
    /// One-off activation with every event field at its default.
    pub fn new(id: u32, channel_id: u32, start_ms: u64, note: Option<String>) -> Self {
        Self {
            id,
            channel_id,
            start_ms,
            note,
            fired: false,
            recurrence: "once".into(),
            weekdays: Vec::new(),
            month_day: None,
            timezone: None,
            monthly_mode: "anchor_day".into(),
            ordinal: None,
            tz_offset_minutes: 0,
            end_ms: None,
            range_start_ms: None,
            range_end_ms: None,
            time_start: None,
            time_end: None,
            title: None,
        }
    }

    pub fn to_json(&self) -> Value {
        json!({
            "id": self.id,
            "channel_id": self.channel_id,
            "start_ms": self.start_ms,
            "note": self.note,
            "fired": self.fired,
            "recurrence": self.recurrence,
            "weekdays": self.weekdays,
            "month_day": self.month_day,
            "timezone": self.timezone,
            "tz_offset_minutes": self.tz_offset_minutes,
            "monthly_mode": self.monthly_mode,
            "ordinal": self.ordinal,
            "end_ms": self.end_ms,
            "range_start_ms": self.range_start_ms,
            "range_end_ms": self.range_end_ms,
            "time_start": self.time_start,
            "time_end": self.time_end,
            "title": self.title,
        })
    }

    /// Restore a schedule from the shape produced by [`Self::to_json`].
    /// Unknown fields are ignored; a missing `fired` defaults to `false` and
    /// missing event fields default to a one-off activation. Legacy documents
    /// without `timezone` use the fixed `tz_offset_minutes` offset (UTC by
    /// default), and documents without `monthly_mode` use `anchor_day`.
    pub fn from_json(value: &Value) -> Result<Self, String> {
        let obj = value
            .as_object()
            .ok_or_else(|| "schedule must be a JSON object".to_string())?;
        let id = match obj.get("id") {
            Some(raw) => raw
                .as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .filter(|n| *n > 0)
                .ok_or_else(|| "schedule.id must be a positive integer".to_string())?,
            None => return Err("schedule.id is required".into()),
        };
        let channel_id = match obj.get("channel_id") {
            Some(raw) => parse_channel_id(raw).map_err(|err| format!("schedule: {err}"))?,
            None => return Err("schedule.channel_id is required".into()),
        };
        let start_ms = match obj.get("start_ms") {
            Some(raw) => parse_start_ms(raw).map_err(|err| format!("schedule: {err}"))?,
            None => return Err("schedule.start_ms is required".into()),
        };
        let note = parse_note(obj).map_err(|err| format!("schedule: {err}"))?;
        let fired = match obj.get("fired") {
            None | Some(Value::Null) => false,
            Some(Value::Bool(flag)) => *flag,
            Some(_) => return Err("schedule.fired must be a boolean".into()),
        };
        let recurrence = match obj.get("recurrence") {
            None | Some(Value::Null) => "once".to_string(),
            Some(raw) => {
                parse_recurrence_value(raw).map_err(|err| format!("schedule: {err}"))?
            }
        };
        let weekdays = match obj.get("weekdays") {
            None | Some(Value::Null) => Vec::new(),
            Some(raw) => parse_weekdays_value(raw).map_err(|err| format!("schedule: {err}"))?,
        };
        let mut month_day = match obj.get("month_day") {
            None | Some(Value::Null) => None,
            Some(Value::Number(number)) => number
                .as_u64()
                .and_then(|n| u8::try_from(n).ok())
                .filter(|day| (1..=31).contains(day))
                .map(Some)
                .ok_or_else(|| "schedule: month_day must be an integer in 1..=31".to_string())?,
            Some(_) => return Err("schedule: month_day must be an integer in 1..=31".into()),
        };
        let timezone = match obj.get("timezone") {
            None | Some(Value::Null) => None,
            Some(Value::String(text)) => {
                let trimmed = text.trim();
                if trimmed.is_empty() {
                    None
                } else {
                    if trimmed.parse::<Tz>().is_err() {
                        return Err(format!(
                            "schedule: timezone must be a valid IANA timezone name (got '{trimmed}')"
                        ));
                    }
                    Some(trimmed.to_string())
                }
            }
            Some(_) => return Err("schedule: timezone must be a string or null".into()),
        };
        let tz_offset_minutes = match obj.get("tz_offset_minutes") {
            None | Some(Value::Null) => 0i32,
            Some(Value::Number(number)) => number
                .as_i64()
                .and_then(|n| i32::try_from(n).ok())
                .filter(|minutes| (-MAX_TZ_OFFSET_MINUTES..=MAX_TZ_OFFSET_MINUTES).contains(minutes))
                .ok_or_else(|| {
                    format!(
                        "schedule: tz_offset_minutes must be an integer in -{MAX_TZ_OFFSET_MINUTES}..={MAX_TZ_OFFSET_MINUTES}"
                    )
                })?,
            Some(_) => {
                return Err(format!(
                    "schedule: tz_offset_minutes must be an integer in -{MAX_TZ_OFFSET_MINUTES}..={MAX_TZ_OFFSET_MINUTES}"
                ))
            }
        };
        let monthly_mode = match obj.get("monthly_mode") {
            None | Some(Value::Null) => "anchor_day".to_string(),
            Some(raw) => {
                parse_monthly_mode_value(raw).map_err(|err| format!("schedule: {err}"))?
            }
        };
        let ordinal = match obj.get("ordinal") {
            None | Some(Value::Null) => None,
            Some(raw) => Some(parse_ordinal_value(raw).map_err(|err| format!("schedule: {err}"))?),
        };
        if recurrence == "monthly" && monthly_mode == "anchor_day" && month_day.is_none() {
            month_day = Some(local_day_of_month_zoned(
                start_ms,
                timezone.as_deref(),
                tz_offset_minutes,
            ));
        }
        let end_ms = parse_optional_epoch(obj.get("end_ms"), "end_ms")
            .map_err(|err| format!("schedule: {err}"))?;
        let range_start_ms = parse_optional_epoch(obj.get("range_start_ms"), "range_start_ms")
            .map_err(|err| format!("schedule: {err}"))?;
        let range_end_ms = parse_optional_epoch(obj.get("range_end_ms"), "range_end_ms")
            .map_err(|err| format!("schedule: {err}"))?;
        let time_start = parse_optional_clock(obj.get("time_start"), "time_start")
            .map_err(|err| format!("schedule: {err}"))?;
        let time_end = parse_optional_clock(obj.get("time_end"), "time_end")
            .map_err(|err| format!("schedule: {err}"))?;
        let title = parse_optional_title(obj.get("title")).map_err(|err| format!("schedule: {err}"))?;
        let schedule = Self {
            id,
            channel_id,
            start_ms,
            note,
            fired,
            recurrence,
            weekdays,
            month_day,
            timezone,
            monthly_mode,
            ordinal,
            tz_offset_minutes,
            end_ms,
            range_start_ms,
            range_end_ms,
            time_start,
            time_end,
            title,
        };
        schedule
            .validate_event()
            .map_err(|err| format!("schedule: {err}"))?;
        Ok(schedule)
    }

    /// Validate the structured event fields.
    pub fn validate_event(&self) -> Result<(), String> {
        if !matches!(self.recurrence.as_str(), "once" | "daily" | "weekly" | "monthly") {
            return Err(format!(
                "recurrence must be one of once, daily, weekly, monthly (got '{}')",
                self.recurrence
            ));
        }
        if let Some(end_ms) = self.end_ms {
            if end_ms <= self.start_ms {
                return Err("invalid range: end must be after start".into());
            }
        }
        if let (Some(start), Some(end)) = (self.range_start_ms, self.range_end_ms) {
            if end < start {
                return Err("invalid range: range end must not be before range start".into());
            }
        }
        for day in &self.weekdays {
            if *day > 6 {
                return Err("weekdays entries must be integers in 0..=6".into());
            }
        }
        if let Some(day) = self.month_day {
            if !(1..=31).contains(&day) {
                return Err("month_day must be an integer in 1..=31".into());
            }
        }
        if let Some(tz_name) = &self.timezone {
            let trimmed = tz_name.trim();
            if trimmed.is_empty() || trimmed.parse::<Tz>().is_err() {
                return Err(format!(
                    "timezone must be a valid IANA timezone name (got '{tz_name}')"
                ));
            }
            if trimmed != tz_name {
                return Err("timezone must not have leading or trailing whitespace".into());
            }
        }
        if !matches!(
            self.monthly_mode.as_str(),
            "anchor_day" | "nth_weekday" | "all_matching_weekdays"
        ) {
            return Err(format!(
                "monthly_mode must be one of anchor_day, nth_weekday, all_matching_weekdays (got '{}')",
                self.monthly_mode
            ));
        }
        if let Some(ordinal) = self.ordinal {
            let magnitude = i16::from(ordinal).abs();
            if !(1..=5).contains(&magnitude) {
                return Err("ordinal must be an integer in -5..=-1 or 1..=5".into());
            }
        }
        if self.monthly_mode == "nth_weekday" && self.weekdays.len() > 1 {
            return Err("monthly_mode nth_weekday allows at most one weekday".into());
        }
        if self.monthly_mode == "all_matching_weekdays" && self.weekdays.is_empty() {
            return Err("monthly_mode all_matching_weekdays requires at least one weekday".into());
        }
        if !(-MAX_TZ_OFFSET_MINUTES..=MAX_TZ_OFFSET_MINUTES).contains(&self.tz_offset_minutes) {
            return Err(format!(
                "tz_offset_minutes must be an integer in -{MAX_TZ_OFFSET_MINUTES}..={MAX_TZ_OFFSET_MINUTES}"
            ));
        }
        Ok(())
    }

    fn parsed_timezone(&self) -> Option<Tz> {
        self.timezone
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .and_then(|name| name.parse::<Tz>().ok())
    }

    /// Local wall-clock `(day since 1970-01-01 local, time-of-day ms)` for an
    /// epoch-ms instant. Uses the IANA zone when configured, otherwise the fixed
    /// legacy UTC offset.
    fn local_parts_for(&self, ms: u64) -> (i64, u64) {
        if let Some(tz) = self.parsed_timezone() {
            if let Some(parts) = local_parts_in_tz(tz, ms) {
                return parts;
            }
        }
        fixed_local_parts(ms, self.tz_offset_minutes)
    }

    pub fn local_day_of_ms(&self, ms: u64) -> i64 {
        self.local_parts_for(ms).0
    }

    /// Time-of-day (ms since local midnight) at which occurrences start:
    /// `time_start` (local wall clock) when configured, otherwise the local
    /// clock time of `start_ms`.
    fn occurrence_tod_ms(&self) -> u64 {
        if let Some(minutes) = self.time_start.as_deref().and_then(clock_minutes) {
            return u64::from(minutes) * 60_000;
        }
        self.local_parts_for(self.start_ms).1
    }

    fn resolve_local_day(&self, local_day: i64, tod_ms: u64, prefer_latest: bool) -> Option<u64> {
        resolve_local_for_zone(
            self.parsed_timezone(),
            self.tz_offset_minutes,
            local_day,
            tod_ms,
            prefer_latest,
        )
    }

    /// The occurrence on the same local calendar day as `start_ms`, normalized
    /// to the schedule's occurrence time-of-day (returned as UTC epoch ms). On
    /// a fall-back overlap the earliest instant is chosen; a spring-forward
    /// gap resolves to the first valid local instant after the gap.
    pub fn normalized_occurrence_start(&self) -> u64 {
        let (day, local_tod) = self.local_parts_for(self.start_ms);
        let tod = if let Some(minutes) = self.time_start.as_deref().and_then(clock_minutes) {
            u64::from(minutes) * 60_000
        } else {
            local_tod
        };
        self.resolve_local_day(day, tod, false)
            .unwrap_or(self.start_ms)
    }

    /// Inclusive end (UTC epoch ms) of the occurrence's local event-time
    /// window, when `time_end` is configured. A window whose local end is at or
    /// before its start wraps past local midnight (for example 22:00-02:00).
    /// Ambiguous fall-back end times resolve to the later instant so the
    /// window covers repeated local time.
    pub fn window_end_ms(&self, occurrence_start_ms: u64) -> Option<u64> {
        let end_minutes = self.time_end.as_deref().and_then(clock_minutes)?;
        let end_tod = u64::from(end_minutes) * 60_000;
        let (local_day, start_tod) = self.local_parts_for(occurrence_start_ms);
        let end_day = if end_tod > start_tod {
            local_day
        } else {
            local_day.checked_add(1)?
        };
        self.resolve_local_day(end_day, end_tod, true)
    }

    /// Whether a local day number satisfies the recurrence rule and filters.
    ///
    /// Monthly modes:
    /// - `anchor_day`: the anchor day (`month_day`, clamped to month end); a
    ///   non-empty `weekdays` list additionally requires the anchor to fall on
    ///   one of those weekdays.
    /// - `nth_weekday`: the `ordinal`-th (1..=5 or -1..=-5 from month end)
    ///   occurrence of the target weekday (first `weekdays` entry, otherwise
    ///   the start date's weekday) in each month.
    /// - `all_matching_weekdays`: every local day in the month whose weekday
    ///   is listed in `weekdays`.
    pub(crate) fn matches_day(&self, local_day: i64) -> bool {
        let start_day = self.local_parts_for(self.start_ms).0;
        let weekday = weekday_of_local_day(local_day);
        match self.recurrence.as_str() {
            "daily" => self.weekdays.is_empty() || self.weekdays.contains(&weekday),
            "weekly" => {
                if self.weekdays.is_empty() {
                    weekday == weekday_of_local_day(start_day)
                } else {
                    self.weekdays.contains(&weekday)
                }
            }
            "monthly" => {
                let (year, month, dom) = civil_from_days(local_day);
                let dim = days_in_month(year, month);
                if !(1..=dim).contains(&dom) {
                    return false;
                }
                match self.monthly_mode.as_str() {
                    "nth_weekday" => {
                        let target_weekday = self
                            .weekdays
                            .first()
                            .copied()
                            .unwrap_or_else(|| weekday_of_local_day(start_day));
                        if weekday != target_weekday {
                            return false;
                        }
                        let ordinal = i64::from(self.ordinal.unwrap_or(1));
                        if ordinal > 0 {
                            (dom - 1) / 7 + 1 == ordinal
                        } else {
                            (dim - dom) / 7 + 1 == -ordinal
                        }
                    }
                    "all_matching_weekdays" => self.weekdays.contains(&weekday),
                    _ => {
                        let (_, _, sdom) = civil_from_days(start_day);
                        let anchor = self
                            .month_day
                            .map(i64::from)
                            .unwrap_or(sdom.clamp(1, 31));
                        let on_anchor = dom == anchor.min(dim);
                        on_anchor && (self.weekdays.is_empty() || self.weekdays.contains(&weekday))
                    }
                }
            }
            _ => false,
        }
    }

    /// Find the first occurrence at or after (`inclusive`) / strictly after
    /// `from_ms`, honoring recurrence, local weekdays/wall-clock time-of-day,
    /// configured IANA timezone/DST (or legacy fixed offset), monthly modes and
    /// the `range_start_ms` / `range_end_ms` / `end_ms` bounds.
    fn find_occurrence(&self, from_ms: u64, inclusive: bool) -> Option<u64> {
        if self.recurrence == "once" {
            let after_ok = if inclusive {
                self.start_ms >= from_ms
            } else {
                self.start_ms > from_ms
            };
            if !after_ok {
                return None;
            }
            if let Some(rs) = self.range_start_ms {
                if self.start_ms < rs {
                    return None;
                }
            }
            if let Some(end_ms) = self.end_ms {
                if self.start_ms > end_ms {
                    return None;
                }
            }
            if let Some(re) = self.range_end_ms {
                if self.start_ms > re {
                    return None;
                }
            }
            return Some(self.start_ms);
        }
        let tod = self.occurrence_tod_ms();
        let hard_limit = match (self.end_ms, self.range_end_ms) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        };
        let mut local_day = self.local_day_of_ms(from_ms);
        // Searching day by day is exact for all recurrences and handles DST
        // gaps/overlaps because each local day is resolved in the zone. 100
        // years is a safe bound.
        for _ in 0..=36_600 {
            let candidate = match self.resolve_local_day(local_day, tod, false) {
                Some(candidate) => candidate,
                None => {
                    local_day = local_day.checked_add(1)?;
                    continue;
                }
            };
            if let Some(limit) = hard_limit {
                if candidate > limit {
                    return None;
                }
            }
            let after_ok = if inclusive {
                candidate >= from_ms
            } else {
                candidate > from_ms
            };
            if after_ok && self.matches_day(local_day) {
                let range_ok = self
                    .range_start_ms
                    .map_or(true, |start| candidate >= start);
                if range_ok {
                    return Some(candidate);
                }
            }
            local_day = local_day.checked_add(1)?;
        }
        None
    }

    /// Next occurrence strictly after `now_ms` for recurring schedules, or
    /// `None` when the schedule is one-off or its bounds are exhausted.
    pub fn next_occurrence_after(&self, now_ms: u64) -> Option<u64> {
        if self.recurrence == "once" {
            return None;
        }
        self.find_occurrence(now_ms, false)
    }

    /// First occurrence at or after `from_ms`, honoring bounds (used to skip
    /// to `range_start_ms` when a schedule's stored start precedes its range).
    pub fn first_occurrence_at_or_after(&self, from_ms: u64) -> Option<u64> {
        self.find_occurrence(from_ms, true)
    }
}

fn utc_from_ms(ms: u64) -> Option<chrono::DateTime<chrono::Utc>> {
    let signed = i64::try_from(ms).ok()?;
    chrono::DateTime::from_timestamp_millis(signed)
}

fn fixed_local_parts(ms: u64, tz_offset_minutes: i32) -> (i64, u64) {
    let local = i128::from(ms) + i128::from(tz_offset_minutes) * 60_000;
    let day = local.div_euclid(i128::from(DAY_MS)) as i64;
    let tod = local.rem_euclid(i128::from(DAY_MS)) as u64;
    (day, tod)
}

fn local_parts_in_tz(tz: Tz, ms: u64) -> Option<(i64, u64)> {
    let local = utc_from_ms(ms)?.with_timezone(&tz).naive_local();
    let day = days_from_civil(
        i64::from(local.year()),
        i64::from(local.month()),
        i64::from(local.day()),
    );
    let tod = u64::from(local.hour()) * 3_600_000
        + u64::from(local.minute()) * 60_000
        + u64::from(local.second()) * 1_000
        + u64::from(local.nanosecond() / 1_000_000);
    Some((day, tod))
}

/// Resolve a local civil date + time-of-day in `zone` (or legacy fixed offset)
/// to UTC epoch milliseconds. Nonexistent spring-forward times advance to the
/// first valid instant; ambiguous fall-back times choose the earlier instant
/// unless `prefer_latest` is set.
fn resolve_local_for_zone(
    zone: Option<Tz>,
    tz_offset_minutes: i32,
    local_day: i64,
    tod_ms: u64,
    prefer_latest: bool,
) -> Option<u64> {
    let (year, month, day) = civil_from_days(local_day);
    if let Some(tz) = zone {
        let date = chrono::NaiveDate::from_ymd_opt(
            i32::try_from(year).ok()?,
            u32::try_from(month).ok()?,
            u32::try_from(day).ok()?,
        )?;
        let clamped_tod = tod_ms.min(DAY_MS - 1);
        let total_seconds = clamped_tod / 1_000;
        let hour = u32::try_from(total_seconds / 3_600).ok()?;
        let minute = u32::try_from((total_seconds % 3_600) / 60).ok()?;
        let second = u32::try_from(total_seconds % 60).ok()?;
        let milli = u32::try_from(clamped_tod % 1_000).ok()?;
        let naive = date.and_hms_milli_opt(hour, minute, second, milli)?;
        use chrono::{LocalResult, TimeZone};
        let resolved_ms = match tz.from_local_datetime(&naive) {
            LocalResult::Single(dt) => dt.timestamp_millis(),
            LocalResult::Ambiguous(earliest, latest) => {
                if prefer_latest {
                    latest.timestamp_millis()
                } else {
                    earliest.timestamp_millis()
                }
            }
            LocalResult::None => {
                // Spring-forward gap: find the first valid local instant after
                // the nominal wall time (minute granularity).
                let mut probe_date = date;
                let mut probe_minutes = hour * 60 + minute + 1;
                let mut found = None;
                for _ in 0..=(48 * 60) {
                    while probe_minutes >= 24 * 60 {
                        probe_minutes -= 24 * 60;
                        probe_date = probe_date.succ_opt()?;
                    }
                    let probe = probe_date.and_hms_opt(probe_minutes / 60, probe_minutes % 60, 0)?;
                    match tz.from_local_datetime(&probe) {
                        LocalResult::Single(dt) => {
                            found = Some(dt.timestamp_millis());
                            break;
                        }
                        LocalResult::Ambiguous(dt, _) => {
                            found = Some(dt.timestamp_millis());
                            break;
                        }
                        LocalResult::None => probe_minutes += 1,
                    }
                }
                found?
            }
        };
        if resolved_ms < 0 {
            None
        } else {
            u64::try_from(resolved_ms).ok()
        }
    } else {
        let local = i128::from(local_day) * i128::from(DAY_MS) + i128::from(tod_ms.min(DAY_MS - 1));
        let utc = local - i128::from(tz_offset_minutes) * 60_000;
        if utc < 0 || utc > i128::from(u64::MAX) {
            None
        } else {
            Some(utc as u64)
        }
    }
}

/// Parse a monthly mode JSON value (`anchor_day`, `nth_weekday`,
/// `all_matching_weekdays`, with short aliases `anchor`, `nth`, `all`).
pub fn parse_monthly_mode_value(value: &Value) -> Result<String, String> {
    let text = value
        .as_str()
        .ok_or_else(|| "monthly_mode must be a string".to_string())?
        .trim()
        .to_ascii_lowercase();
    match text.as_str() {
        "anchor_day" | "anchor" | "anchor-day" => Ok("anchor_day".into()),
        "nth_weekday" | "nth" | "nth-weekday" => Ok("nth_weekday".into()),
        "all_matching_weekdays" | "all" | "all-weekdays" | "all-matching-weekdays" => {
            Ok("all_matching_weekdays".into())
        }
        _ => Err(format!(
            "monthly_mode must be one of anchor_day, nth_weekday, all_matching_weekdays (got '{text}')"
        )),
    }
}

/// Parse an ordinal JSON value: nonzero integer in -5..=-1 or 1..=5.
pub fn parse_ordinal_value(value: &Value) -> Result<i8, String> {
    let number = value
        .as_i64()
        .ok_or_else(|| "ordinal must be an integer in -5..=-1 or 1..=5".to_string())?;
    if number == 0 || !(-5..=5).contains(&number) {
        return Err("ordinal must be an integer in -5..=-1 or 1..=5".into());
    }
    Ok(number as i8)
}

/// Local wall-clock day-of-month for a timestamp in an IANA timezone when
/// configured, otherwise using the legacy fixed UTC offset.
pub fn local_day_of_month_zoned(
    ms: u64,
    timezone: Option<&str>,
    tz_offset_minutes: i32,
) -> u8 {
    if let Some(tz) = timezone
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .and_then(|name| name.parse::<Tz>().ok())
    {
        if let Some((day, _)) = local_parts_in_tz(tz, ms) {
            let (_, _, dom) = civil_from_days(day);
            return dom.clamp(1, 31) as u8;
        }
    }
    local_day_of_month(ms, tz_offset_minutes)
}

/// Largest accepted local timezone offset magnitude east/west of UTC (minutes).
pub const MAX_TZ_OFFSET_MINUTES: i32 = 840;

/// UTC day-of-month (1..=31) of an epoch-millisecond timestamp.
pub fn utc_day_of_month(ms: u64) -> u8 {
    local_day_of_month(ms, 0)
}

/// Local wall-clock day-of-month (1..=31) of an epoch-millisecond timestamp
/// with a timezone offset east of UTC in minutes.
pub fn local_day_of_month(ms: u64, tz_offset_minutes: i32) -> u8 {
    let local = i128::from(ms) + i128::from(tz_offset_minutes) * 60_000;
    let day = local.div_euclid(i128::from(DAY_MS)) as i64;
    let (_, _, dom) = civil_from_days(day);
    dom.clamp(1, 31) as u8
}

/// Milliseconds in one UTC day.
const DAY_MS: u64 = 86_400_000;

/// Weekday (0 = Sunday .. 6 = Saturday) of a local day number since
/// 1970-01-01 local (a Thursday).
fn weekday_of_local_day(day: i64) -> u8 {
    ((day.rem_euclid(7) + 4) % 7) as u8
}

/// Parse `HH:MM` (24h clock) into minutes since midnight.
fn clock_minutes(text: &str) -> Option<u32> {
    let normalized = normalize_clock(text)?;
    let mut parts = normalized.split(':');
    let hours: u32 = parts.next()?.parse().ok()?;
    let minutes: u32 = parts.next()?.parse().ok()?;
    Some(hours * 60 + minutes)
}

/// Days since 1970-01-01 for a proleptic Gregorian civil date.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Inverse of [`days_from_civil`]: returns `(year, month, day)`.
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 {
                29
            } else {
                28
            }
        }
        _ => 30,
    }
}

/// Advance one occurrence: `+1 day`, `+7 days` or `+1 calendar month` (UTC,
/// clamping the day-of-month to the target month's length).
pub fn advance_occurrence(ms: u64, recurrence: &str) -> Option<u64> {
    const DAY_MS: u64 = 86_400_000;
    match recurrence {
        "daily" | "weekly" => {
            let add = if recurrence == "weekly" { 7 } else { 1 } * DAY_MS;
            ms.checked_add(add)
        }
        "monthly" => {
            let days = (ms / DAY_MS) as i64;
            let rem = ms % DAY_MS;
            let (year, month, day) = civil_from_days(days);
            let (ny, nm) = if month == 12 { (year + 1, 1) } else { (year, month + 1) };
            let nd = day.min(days_in_month(ny, nm));
            let ndays = days_from_civil(ny, nm, nd);
            if ndays < 0 {
                return None;
            }
            (ndays as u64).checked_mul(DAY_MS).and_then(|base| base.checked_add(rem))
        }
        _ => None,
    }
}

/// Normalize a recurrence string (`Once`, `Does Not Repeat`, `Daily`, ...).
pub fn parse_recurrence_text(text: &str) -> Result<String, String> {
    let lower = text.trim().to_ascii_lowercase();
    match lower.as_str() {
        "once" | "does not repeat" | "does_not_repeat" | "none" | "single" | "" => {
            Ok("once".into())
        }
        "daily" | "every day" => Ok("daily".into()),
        "weekly" | "every week" => Ok("weekly".into()),
        "monthly" | "every month" => Ok("monthly".into()),
        _ => Err(format!(
            "recurrence must be one of once, daily, weekly, monthly (got '{text}')"
        )),
    }
}

/// Parse a recurrence JSON value.
pub fn parse_recurrence_value(value: &Value) -> Result<String, String> {
    match value {
        Value::String(text) => parse_recurrence_text(text),
        _ => Err("recurrence must be a string".into()),
    }
}

/// Parse a weekdays JSON value (array of 0..=6 numbers or short/long day names).
pub fn parse_weekdays_value(value: &Value) -> Result<Vec<u8>, String> {
    let items = value
        .as_array()
        .ok_or_else(|| "weekdays must be an array".to_string())?;
    let mut days: Vec<u8> = Vec::new();
    for item in items {
        let day = if let Some(number) = item.as_u64() {
            if number > 6 {
                return Err("weekdays entries must be integers in 0..=6".into());
            }
            number as u8
        } else if let Some(text) = item.as_str() {
            match text.trim().to_ascii_lowercase().as_str() {
                "0" | "sun" | "sunday" => 0,
                "1" | "mon" | "monday" => 1,
                "2" | "tue" | "tues" | "tuesday" => 2,
                "3" | "wed" | "wednesday" => 3,
                "4" | "thu" | "thur" | "thurs" | "thursday" => 4,
                "5" | "fri" | "friday" => 5,
                "6" | "sat" | "saturday" => 6,
                _ => return Err(format!("weekdays entry '{text}' is not a weekday")),
            }
        } else {
            return Err("weekdays entries must be integers in 0..=6 or day names".into());
        };
        days.push(day);
    }
    days.sort_unstable();
    days.dedup();
    Ok(days)
}

/// Parse an optional epoch-millisecond value (`null`/missing -> `None`).
pub fn parse_optional_epoch(value: Option<&Value>, field: &str) -> Result<Option<u64>, String> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(raw) => parse_start_ms(raw)
            .map(Some)
            .map_err(|err| err.replace("start_ms", field)),
    }
}

/// Parse an optional `HH:MM` clock value, returning it normalized to `HH:MM`.
pub fn parse_optional_clock(value: Option<&Value>, field: &str) -> Result<Option<String>, String> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                return Ok(None);
            }
            normalize_clock(trimmed)
                .map(Some)
                .ok_or_else(|| format!("field '{field}' must be a time in HH:MM format"))
        }
        Some(_) => Err(format!("field '{field}' must be a string")),
    }
}

/// Normalize `H:MM` / `HH:MM` (optional `:SS` suffix is ignored) to `HH:MM`.
pub fn normalize_clock(text: &str) -> Option<String> {
    let mut parts = text.split(':');
    let hour: u32 = parts.next()?.trim().parse().ok()?;
    let minute_text = parts.next()?.trim();
    let minute: u32 = minute_text.parse().ok()?;
    if minute_text.len() != 2 || hour > 23 || minute > 59 {
        return None;
    }
    if let Some(seconds) = parts.next() {
        if seconds.len() != 2 || seconds.parse::<u32>().ok().filter(|s| *s <= 59).is_none() {
            return None;
        }
    }
    if parts.next().is_some() {
        return None;
    }
    Some(format!("{hour:02}:{minute:02}"))
}

/// Parse an optional event title (trimmed; empty -> `None`; at most 200 chars).
pub fn parse_optional_title(value: Option<&Value>) -> Result<Option<String>, String> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                return Ok(None);
            }
            if trimmed.chars().count() > 200 {
                return Err("field 'title' must be at most 200 characters".into());
            }
            Ok(Some(trimmed.to_string()))
        }
        Some(_) => Err("field 'title' must be a string".into()),
    }
}

/// Parse a numeric `start_ms` (non-negative integer).
pub fn parse_start_ms(value: &Value) -> Result<u64, String> {
    if let Some(number) = value.as_u64() {
        return Ok(number);
    }
    if let Some(number) = value.as_i64() {
        if number >= 0 {
            return Ok(number as u64);
        }
    }
    Err("field 'start_ms' must be a non-negative integer".into())
}

/// Parse a numeric `channel_id` (positive integer).
pub fn parse_channel_id(value: &Value) -> Result<u32, String> {
    if let Some(number) = value.as_u64() {
        if number == 0 {
            return Err("field 'channel_id' must be a positive integer".into());
        }
        return u32::try_from(number).map_err(|_| "field 'channel_id' is out of range".to_string());
    }
    if let Some(text) = value.as_str() {
        if let Ok(id) = text.trim().parse::<u32>() {
            if id > 0 {
                return Ok(id);
            }
        }
    }
    Err("field 'channel_id' must be a positive integer".into())
}

/// Parse an optional note (string or null).
pub fn parse_note(obj: &Map<String, Value>) -> Result<Option<String>, String> {
    match obj.get("note") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(note)) => {
            let trimmed = note.trim();
            if trimmed.is_empty() {
                Ok(None)
            } else {
                Ok(Some(trimmed.to_string()))
            }
        }
        Some(_) => Err("field 'note' must be a string".into()),
    }
}

/* ------------------------------------------------------------------------- */
/* Settings                                                                  */
/* ------------------------------------------------------------------------- */

/// Built-in defaults for the seven Settings sections.
pub fn default_settings() -> Value {
    json!({
        "network": {
            "interface": "loopback",
            "ws_port": 8083,
            "rest_port": 18000,
        },
        "external_resources": {
            "resources": [],
        },
        "notifications": {
            "email_enabled": false,
            "email": "",
            "snmp_traps": false,
        },
        "thumbnails": {
            "width": 320,
            "height": 180,
            "interval": 10,
        },
        "social_accounts": {
            "accounts": [],
        },
        "audio_descriptions": {
            "descriptions": [],
        },
        "advanced": {
            "log_level": "info",
            "debug": false,
        },
    })
}

fn expect_section<'a>(
    root: &'a Map<String, Value>,
    section: &str,
) -> Result<&'a Map<String, Value>, String> {
    match root.get(section) {
        Some(Value::Object(obj)) => Ok(obj),
        Some(_) => Err(format!("settings.{section} must be a JSON object")),
        None => Err(format!("settings.{section} is required")),
    }
}

fn reject_unknown_fields(
    section: &str,
    obj: &Map<String, Value>,
    allowed: &[&str],
) -> Result<(), String> {
    for key in obj.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(format!(
                "settings.{section}.{key} is not a recognized field"
            ));
        }
    }
    Ok(())
}

fn expect_string<'a>(
    section: &str,
    obj: &'a Map<String, Value>,
    key: &str,
) -> Result<&'a str, String> {
    match obj.get(key) {
        Some(Value::String(value)) => Ok(value),
        Some(_) => Err(format!("settings.{section}.{key} must be a string")),
        None => Err(format!("settings.{section}.{key} is required")),
    }
}

fn expect_bool(section: &str, obj: &Map<String, Value>, key: &str) -> Result<bool, String> {
    match obj.get(key) {
        Some(Value::Bool(value)) => Ok(*value),
        Some(_) => Err(format!("settings.{section}.{key} must be a boolean")),
        None => Err(format!("settings.{section}.{key} is required")),
    }
}

fn expect_u64(
    section: &str,
    obj: &Map<String, Value>,
    key: &str,
    min: u64,
    max: u64,
) -> Result<u64, String> {
    let value = match obj.get(key) {
        Some(Value::Number(number)) => number
            .as_u64()
            .ok_or_else(|| format!("settings.{section}.{key} must be an integer"))?,
        Some(_) => return Err(format!("settings.{section}.{key} must be an integer")),
        None => return Err(format!("settings.{section}.{key} is required")),
    };
    if value < min || value > max {
        return Err(format!(
            "settings.{section}.{key} must be between {min} and {max}"
        ));
    }
    Ok(value)
}

fn validate_string_list(
    section: &str,
    obj: &Map<String, Value>,
    key: &str,
    fields: &[&str],
) -> Result<(), String> {
    let items = match obj.get(key) {
        Some(Value::Array(items)) => items,
        Some(_) => return Err(format!("settings.{section}.{key} must be an array")),
        None => return Err(format!("settings.{section}.{key} is required")),
    };
    for (index, item) in items.iter().enumerate() {
        let entry = item
            .as_object()
            .ok_or_else(|| format!("settings.{section}.{key}[{index}] must be a JSON object"))?;
        reject_unknown_fields(&format!("{section}.{key}[{index}]"), entry, fields)?;
        for field in fields {
            let text = match entry.get(*field) {
                Some(Value::String(text)) => text.trim(),
                Some(_) => {
                    return Err(format!(
                        "settings.{section}.{key}[{index}].{field} must be a string"
                    ))
                }
                None => {
                    return Err(format!(
                        "settings.{section}.{key}[{index}].{field} is required"
                    ))
                }
            };
            if text.is_empty() {
                return Err(format!(
                    "settings.{section}.{key}[{index}].{field} must not be empty"
                ));
            }
        }
    }
    Ok(())
}

/// Validate a complete settings document with all seven tab objects.
pub fn validate_settings(value: &Value) -> Result<(), String> {
    let root = value
        .as_object()
        .ok_or_else(|| "settings must be a JSON object".to_string())?;
    for key in root.keys() {
        if !SETTINGS_SECTIONS.contains(&key.as_str()) {
            return Err(format!("settings.{key} is not a recognized section"));
        }
    }

    // Network
    let network = expect_section(root, "network")?;
    reject_unknown_fields("network", network, &["interface", "ws_port", "rest_port"])?;
    let interface = expect_string("network", network, "interface")?;
    if !matches!(interface, "loopback" | "all") {
        return Err("settings.network.interface must be 'loopback' or 'all'".into());
    }
    expect_u64("network", network, "ws_port", 1, 65535)?;
    expect_u64("network", network, "rest_port", 1, 65535)?;

    // External resources
    let external = expect_section(root, "external_resources")?;
    reject_unknown_fields("external_resources", external, &["resources"])?;
    validate_string_list(
        "external_resources",
        external,
        "resources",
        &["name", "location"],
    )?;

    // Notifications
    let notifications = expect_section(root, "notifications")?;
    reject_unknown_fields(
        "notifications",
        notifications,
        &["email_enabled", "email", "snmp_traps"],
    )?;
    let email_enabled = expect_bool("notifications", notifications, "email_enabled")?;
    let _snmp_traps = expect_bool("notifications", notifications, "snmp_traps")?;
    let email = expect_string("notifications", notifications, "email")?.trim();
    if !email.is_empty() {
        let valid_email = !email.chars().any(|c| c.is_whitespace() || c.is_control())
            && email
                .split_once('@')
                .map(|(local, domain)| {
                    !local.is_empty() && !domain.is_empty() && !domain.contains('@')
                })
                .unwrap_or(false);
        if !valid_email {
            return Err("settings.notifications.email must be a valid email address".into());
        }
    }
    if email_enabled && email.is_empty() {
        return Err(
            "settings.notifications.email is required when email notifications are enabled".into(),
        );
    }

    // Thumbnails
    let thumbnails = expect_section(root, "thumbnails")?;
    reject_unknown_fields("thumbnails", thumbnails, &["width", "height", "interval"])?;
    expect_u64("thumbnails", thumbnails, "width", 16, 7680)?;
    expect_u64("thumbnails", thumbnails, "height", 16, 4320)?;
    expect_u64("thumbnails", thumbnails, "interval", 1, 3600)?;

    // Social accounts
    let social = expect_section(root, "social_accounts")?;
    reject_unknown_fields("social_accounts", social, &["accounts"])?;
    validate_string_list(
        "social_accounts",
        social,
        "accounts",
        &["provider", "account"],
    )?;

    // Audio descriptions
    let audio = expect_section(root, "audio_descriptions")?;
    reject_unknown_fields("audio_descriptions", audio, &["descriptions"])?;
    validate_string_list(
        "audio_descriptions",
        audio,
        "descriptions",
        &["name", "descriptor"],
    )?;

    // Advanced
    let advanced = expect_section(root, "advanced")?;
    reject_unknown_fields("advanced", advanced, &["log_level", "debug"])?;
    let log_level = expect_string("advanced", advanced, "log_level")?;
    if !matches!(log_level, "debug" | "info" | "warn" | "error") {
        return Err("settings.advanced.log_level must be one of debug, info, warn, error".into());
    }
    expect_bool("advanced", advanced, "debug")?;

    Ok(())
}

/// Deep-merge a partial settings patch (per section, one level deep) into the
/// current document, then validate the merged result.
pub fn merge_settings(current: &Value, patch: &Value) -> Result<Value, String> {
    let patch_obj = patch
        .as_object()
        .ok_or_else(|| "settings patch must be a JSON object".to_string())?;
    let mut merged = current.clone();
    let root = merged
        .as_object_mut()
        .ok_or_else(|| "current settings must be a JSON object".to_string())?;
    for (section, value) in patch_obj {
        if !SETTINGS_SECTIONS.contains(&section.as_str()) {
            return Err(format!("settings.{section} is not a recognized section"));
        }
        let section_patch = value
            .as_object()
            .ok_or_else(|| format!("settings.{section} must be a JSON object"))?;
        let target = root
            .get_mut(section)
            .and_then(Value::as_object_mut)
            .ok_or_else(|| format!("settings.{section} is not present in the current settings"))?;
        for (field, field_value) in section_patch {
            target.insert(field.clone(), field_value.clone());
        }
    }
    validate_settings(&merged)?;
    Ok(merged)
}

/* ------------------------------------------------------------------------- */
/* Assets + base64                                                           */
/* ------------------------------------------------------------------------- */

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetInfo {
    pub name: String,
    pub size: u64,
}

impl AssetInfo {
    pub fn to_json(&self) -> Value {
        json!({ "name": self.name, "size": self.size })
    }
}

/// Validate an asset file name: non-empty, at most 128 chars, ASCII
/// alphanumerics plus `.`, `_`, `-`, and never `.` or `..`.
pub fn validate_asset_name(name: &str) -> Result<String, String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("asset name must not be empty".into());
    }
    if trimmed.len() > 128 {
        return Err("asset name must be at most 128 characters".into());
    }
    if trimmed == "." || trimmed == ".." {
        return Err("asset name is not allowed".into());
    }
    if !trimmed
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
    {
        return Err("asset name may only contain ASCII letters, digits, '.', '_' and '-'".into());
    }
    Ok(trimmed.to_string())
}

pub fn assets_dir() -> PathBuf {
    PathBuf::from(ASSET_DIR)
}

/// List stored asset files in `data/assets/` sorted by name. A missing
/// directory is treated as an empty asset library.
pub fn list_assets() -> Result<Vec<AssetInfo>, String> {
    let dir = assets_dir();
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let entries =
        fs::read_dir(&dir).map_err(|err| format!("cannot read {}: {err}", dir.display()))?;
    let mut assets = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|err| format!("cannot read asset directory entry: {err}"))?;
        let metadata = entry
            .metadata()
            .map_err(|err| format!("cannot inspect asset entry: {err}"))?;
        if !metadata.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if validate_asset_name(&name).is_err() {
            continue;
        }
        assets.push(AssetInfo {
            name,
            size: metadata.len(),
        });
    }
    assets.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(assets)
}

/// Write a decoded asset to `data/assets/<name>`.
pub fn write_asset(name: &str, bytes: &[u8]) -> Result<AssetInfo, String> {
    let name = validate_asset_name(name)?;
    if bytes.len() > ASSET_MAX_BYTES {
        return Err(format!(
            "asset exceeds the maximum decoded size of {ASSET_MAX_BYTES} bytes"
        ));
    }
    let dir = assets_dir();
    fs::create_dir_all(&dir).map_err(|err| format!("cannot create {}: {err}", dir.display()))?;
    let path = dir.join(&name);
    fs::write(&path, bytes).map_err(|err| format!("cannot write {}: {err}", path.display()))?;
    Ok(AssetInfo {
        name,
        size: bytes.len() as u64,
    })
}

/// Delete an asset from `data/assets/`. Returns `Ok(true)` when a file was
/// removed and `Ok(false)` when it did not exist.
pub fn delete_asset(name: &str) -> Result<bool, String> {
    let name = validate_asset_name(name)?;
    let path = assets_dir().join(&name);
    if !path.exists() {
        return Ok(false);
    }
    fs::remove_file(&path).map_err(|err| format!("cannot remove {}: {err}", path.display()))?;
    Ok(true)
}

fn base64_value(byte: u8) -> Option<u8> {
    match byte {
        b'A'..=b'Z' => Some(byte - b'A'),
        b'a'..=b'z' => Some(byte - b'a' + 26),
        b'0'..=b'9' => Some(byte - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

/// Standard base64 decoder (RFC 4648 alphabet). ASCII whitespace is ignored;
/// padding is optional. Rejects invalid characters and malformed padding.
pub fn decode_base64(input: &str) -> Result<Vec<u8>, String> {
    let mut cleaned: Vec<u8> = Vec::with_capacity(input.len());
    for byte in input.bytes() {
        if byte.is_ascii_whitespace() {
            continue;
        }
        cleaned.push(byte);
    }
    let mut padding = 0usize;
    while cleaned.last() == Some(&b'=') {
        cleaned.pop();
        padding += 1;
    }
    if padding > 2 {
        return Err("invalid base64 padding".into());
    }
    if cleaned.iter().any(|byte| *byte == b'=') {
        return Err("invalid base64 padding".into());
    }
    let remainder = cleaned.len() % 4;
    if remainder == 1 {
        return Err("invalid base64 length".into());
    }
    match (padding, remainder) {
        (0, 0 | 2 | 3) => {}
        (1, 3) => {}
        (2, 2) => {}
        _ => return Err("invalid base64 padding".into()),
    }

    let mut out = Vec::with_capacity(cleaned.len() / 4 * 3 + 2);
    let mut accumulator: u32 = 0;
    let mut bits: u32 = 0;
    for byte in cleaned {
        let value = base64_value(byte).ok_or_else(|| "invalid base64 character".to_string())?;
        accumulator = (accumulator << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((accumulator >> bits) & 0xFF) as u8);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_decodes_standard_vectors_and_rejects_malformed_input() {
        assert_eq!(decode_base64("").unwrap(), b"");
        assert_eq!(decode_base64("Zg==").unwrap(), b"f");
        assert_eq!(decode_base64("Zm8=").unwrap(), b"fo");
        assert_eq!(decode_base64("Zm9v").unwrap(), b"foo");
        assert_eq!(decode_base64("Zm9vYmFy").unwrap(), b"foobar");
        assert_eq!(decode_base64("Zg").unwrap(), b"f");
        assert_eq!(decode_base64("Zm8").unwrap(), b"fo");
        assert_eq!(decode_base64("Zm9v\nYmFy").unwrap(), b"foobar");
        assert_eq!(decode_base64("AP+A").unwrap(), vec![0x00, 0xff, 0x80]);

        for bad in ["A", "Zg=", "Zg===", "Z=g=", "****", "Zm9v!", "===="] {
            assert!(decode_base64(bad).is_err(), "{bad:?} should be rejected");
        }
    }

    #[test]
    fn source_store_crud_and_validation() {
        let mut store = SourceStore::new();
        assert!(store.is_empty());
        assert!(matches!(
            store.create(" ", "SDI", "", None),
            Err(StoreError::Invalid(_))
        ));
        assert!(matches!(
            store.create("Cam", "HDMI", "", None),
            Err(StoreError::Invalid(_))
        ));
        let id = store
            .create(
                " Camera 1 ",
                "sdi",
                " sdi://1 ",
                Some(json!({"channel": 1})),
            )
            .unwrap();
        assert_eq!(id, 1);
        let source = store.get(1).unwrap();
        assert_eq!(source.name, "Camera 1");
        assert_eq!(source.kind, "SDI");
        assert_eq!(source.url, "sdi://1");
        assert_eq!(source.config["channel"], 1);
        let updated = store
            .update(
                1,
                SourcePatch {
                    name: None,
                    kind: Some("rtmp".into()),
                    url: Some("rtmp://example.test/live".into()),
                    config: None,
                },
            )
            .unwrap();
        assert_eq!(updated.kind, "RTMP");
        assert_eq!(updated.url, "rtmp://example.test/live");
        assert_eq!(store.remove(1).unwrap().id, 1);
        assert!(store.is_empty());
        assert!(matches!(store.remove(1), Err(StoreError::NotFound(_))));
    }

    #[test]
    fn program_store_crud_and_validation() {
        let mut store = ProgramStore::new();
        assert!(matches!(
            store.create("", "", vec![]),
            Err(StoreError::Invalid(_))
        ));
        let id = store
            .create(" News ", " Evening bulletin ", vec![json!("1080p")])
            .unwrap();
        let program = store.get(id).unwrap();
        assert_eq!(program.name, "News");
        assert_eq!(program.description, "Evening bulletin");
        assert_eq!(program.renditions[0], "1080p");
        let updated = store
            .update(
                id,
                ProgramPatch {
                    renditions: Some(vec![json!("720p")]),
                    ..ProgramPatch::default()
                },
            )
            .unwrap();
        assert_eq!(updated.renditions, vec![json!("720p")]);
        store.remove(id).unwrap();
        assert!(matches!(store.remove(id), Err(StoreError::NotFound(_))));
    }

    #[test]
    fn settings_defaults_merge_and_validation() {
        let defaults = default_settings();
        assert!(validate_settings(&defaults).is_ok());
        for section in SETTINGS_SECTIONS {
            assert!(defaults[section].is_object(), "{section}");
        }

        let merged = merge_settings(
            &defaults,
            &json!({"network": {"ws_port": 9001}, "thumbnails": {"width": 640}}),
        )
        .unwrap();
        assert_eq!(merged["network"]["ws_port"], 9001);
        assert_eq!(merged["network"]["rest_port"], 18000);
        assert_eq!(merged["thumbnails"]["width"], 640);
        assert_eq!(merged["thumbnails"]["height"], 180);

        assert!(merge_settings(&defaults, &json!({"network": {"ws_port": 0}})).is_err());
        assert!(merge_settings(&defaults, &json!({"network": {"bogus": 1}})).is_err());
        assert!(merge_settings(&defaults, &json!({"bogus": {}})).is_err());
        assert!(merge_settings(
            &defaults,
            &json!({"notifications": {"email_enabled": true, "email": ""}})
        )
        .is_err());
        assert!(merge_settings(
            &defaults,
            &json!({"notifications": {"email_enabled": true, "email": "ops@example.test"}})
        )
        .is_ok());
        assert!(merge_settings(
            &defaults,
            &json!({"social_accounts": {"accounts": [{"provider": "x", "account": "y"}]}})
        )
        .is_ok());
        assert!(merge_settings(
            &defaults,
            &json!({"audio_descriptions": {"descriptions": [{"name": "en", "descriptor": "main"}]}})
        )
        .is_ok());
        assert!(merge_settings(&defaults, &json!([])).is_err());
    }

    #[test]
    fn asset_name_validation_rejects_path_traversal() {
        assert_eq!(validate_asset_name(" logo.png ").unwrap(), "logo.png");
        assert_eq!(validate_asset_name("a_b-c.1").unwrap(), "a_b-c.1");
        for bad in [
            "",
            " ",
            "..",
            ".",
            "a/b",
            "a\\b",
            "../x",
            "a b",
            "x\0y",
            &"a".repeat(129),
        ] {
            assert!(
                validate_asset_name(bad).is_err(),
                "{bad:?} should be rejected"
            );
        }
    }
}
