//! Caption cue state and WebVTT / SubRip (SRT) / inline parsers.
//!
//! Channels can carry a list of [`CaptionCue`]s (`start_ms`, `end_ms`, `text`)
//! persisted in the JSON state file. `parse_captions` accepts:
//! - **WebVTT** (`WEBVTT` header, `HH:MM:SS.mmm --> HH:MM:SS.mmm` cues, `NOTE`
//!   blocks ignored, `<voice>`/`<i>` style tags and a few entities cleaned);
//! - **SRT** (numeric cue index lines, `HH:MM:SS,mmm --> HH:MM:SS,mmm` cues);
//! - **inline** plain lines (each non-empty line becomes a 3-second cue, or
//!   `start_ms|end_ms|text` for explicit millisecond timing);
//! - **cues JSON** (`[{"start_ms":0,"end_ms":3000,"text":"..."}]` or
//!   `{"cues":[...]}`).

use serde_json::{json, Value};

/// Maximum number of cues stored on one channel.
pub const MAX_CUES: usize = 500;
/// Maximum characters in one cue text.
pub const MAX_CUE_TEXT_CHARS: usize = 500;
/// Maximum caption document size accepted by the parser.
pub const MAX_CAPTION_BYTES: usize = 512 * 1024;

/// One timed caption cue, optionally carrying WebVTT positioning/region and
/// voice metadata used by the preview overlay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptionCue {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
    /// Raw/merged WebVTT cue settings (for example `align:start position:10% line:80%`).
    pub settings: Option<String>,
    /// WebVTT region identifier (`region:<id>`) when the cue references one.
    pub region: Option<String>,
    /// WebVTT voice/speaker from a leading `<v Name>` tag.
    pub speaker: Option<String>,
    /// Sanitized WebVTT STYLE subset (`color`, `background-color`,
    /// `text-align`, `position`) applied by the preview overlay.
    pub style: Option<String>,
}

impl CaptionCue {
    /// Construct and validate a cue without extra WebVTT metadata.
    pub fn new(start_ms: u64, end_ms: u64, text: &str) -> Result<Self, String> {
        let cue = Self {
            start_ms,
            end_ms,
            text: text.trim().to_string(),
            settings: None,
            region: None,
            speaker: None,
            style: None,
        };
        cue.validate()?;
        Ok(cue)
    }

    /// Attach optional WebVTT metadata (empty strings are normalized to `None`).
    pub fn with_webvtt_meta(
        mut self,
        settings: Option<String>,
        region: Option<String>,
        speaker: Option<String>,
    ) -> Self {
        let clean = |value: Option<String>| -> Option<String> {
            value
                .map(|text| text.trim().to_string())
                .filter(|text| !text.is_empty())
        };
        self.settings = clean(settings);
        self.region = clean(region);
        self.speaker = clean(speaker);
        self
    }

    /// Attach sanitized WebVTT style declarations. Unsafe or unsupported
    /// declarations are dropped; an input with no safe declarations becomes
    /// `None`.
    pub fn with_style(mut self, style: Option<String>) -> Self {
        self.style = style.and_then(|raw| sanitize_cue_style(&raw));
        self
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.end_ms <= self.start_ms {
            return Err(format!(
                "caption cue end_ms ({}) must be greater than start_ms ({})",
                self.end_ms, self.start_ms
            ));
        }
        if self.text.trim().is_empty() {
            return Err("caption cue text must not be empty".into());
        }
        if self.text.chars().count() > MAX_CUE_TEXT_CHARS {
            return Err(format!(
                "caption cue text must be at most {MAX_CUE_TEXT_CHARS} characters"
            ));
        }
        if let Some(style) = &self.style {
            if sanitize_cue_style(style).is_none() {
                return Err("caption cue style contains unsupported or unsafe declarations".into());
            }
        }
        Ok(())
    }

    pub fn to_json(&self) -> Value {
        json!({
            "start_ms": self.start_ms,
            "end_ms": self.end_ms,
            "text": self.text,
            "settings": self.settings,
            "region": self.region,
            "speaker": self.speaker,
            "style": self.style,
        })
    }

    pub fn from_json(value: &Value) -> Result<Self, String> {
        let obj = value
            .as_object()
            .ok_or_else(|| "caption cue must be a JSON object".to_string())?;
        let start_ms = obj
            .get("start_ms")
            .and_then(Value::as_u64)
            .ok_or_else(|| "caption cue.start_ms must be a non-negative integer".to_string())?;
        let end_ms = obj
            .get("end_ms")
            .and_then(Value::as_u64)
            .ok_or_else(|| "caption cue.end_ms must be a non-negative integer".to_string())?;
        let text = match obj.get("text") {
            Some(Value::String(text)) => text.clone(),
            _ => return Err("caption cue.text must be a string".into()),
        };
        let optional_text = |key: &str| -> Result<Option<String>, String> {
            match obj.get(key) {
                None | Some(Value::Null) => Ok(None),
                Some(Value::String(text)) => {
                    let trimmed = text.trim();
                    Ok(if trimmed.is_empty() {
                        None
                    } else {
                        Some(trimmed.to_string())
                    })
                }
                Some(_) => Err(format!("caption cue.{key} must be a string or null")),
            }
        };
        let settings = optional_text("settings")?;
        let region = optional_text("region")?;
        let speaker = optional_text("speaker")?;
        let style_raw = optional_text("style")?;
        let style_was_some = style_raw.is_some();
        let cue_style = style_raw.and_then(|raw| sanitize_cue_style(&raw));
        let mut cue = Self::new(start_ms, end_ms, &text)?;
        cue.settings = settings;
        cue.region = region;
        cue.speaker = speaker;
        cue.style = cue_style;
        if cue.style.is_none() && style_was_some {
            return Err("caption cue.style contains unsupported or unsafe declarations".into());
        }
        Ok(cue)
    }
}

/// Cues as a JSON array.
pub fn cues_to_json(cues: &[CaptionCue]) -> Value {
    Value::Array(cues.iter().map(CaptionCue::to_json).collect())
}

/// Parse a JSON array (or channel-style `{"caption_cues":[...]}` wrapper).
pub fn cues_from_json(value: &Value) -> Result<Vec<CaptionCue>, String> {
    let items = match value {
        Value::Array(items) => items,
        Value::Object(obj) => obj
            .get("caption_cues")
            .or_else(|| obj.get("cues"))
            .and_then(Value::as_array)
            .ok_or_else(|| "expected a caption cue array".to_string())?,
        _ => return Err("caption cues must be a JSON array".into()),
    };
    if items.len() > MAX_CUES {
        return Err(format!("at most {MAX_CUES} caption cues are allowed"));
    }
    let mut cues = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let cue = CaptionCue::from_json(item)
            .map_err(|err| format!("caption_cues[{index}]: {err}"))?;
        cues.push(cue);
    }
    Ok(cues)
}

/// Validate, sort by start time and bound a list of cues.
pub fn validate_cues(mut cues: Vec<CaptionCue>) -> Result<Vec<CaptionCue>, String> {
    if cues.is_empty() {
        return Err("no caption cues found".into());
    }
    if cues.len() > MAX_CUES {
        return Err(format!("at most {MAX_CUES} caption cues are allowed"));
    }
    cues.sort_by_key(|cue| (cue.start_ms, cue.end_ms));
    for (index, cue) in cues.iter().enumerate() {
        cue.validate()
            .map_err(|err| format!("caption cue {}: {err}", index + 1))?;
    }
    Ok(cues)
}

/// Parse caption content in the given format (`vtt`, `srt`, `inline`, `cues`)
/// or auto-detect when `format` is `None`/empty.
pub fn parse_captions(content: &str, format: Option<&str>) -> Result<Vec<CaptionCue>, String> {
    if content.len() > MAX_CAPTION_BYTES {
        return Err(format!(
            "caption content exceeds the {MAX_CAPTION_BYTES} byte limit"
        ));
    }
    let text = content
        .strip_prefix('\u{feff}')
        .unwrap_or(content)
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err("caption content is empty".into());
    }
    let fmt = format
        .map(|value| value.trim().to_ascii_lowercase())
        .filter(|value| !value.is_empty());
    let cues = match fmt.as_deref() {
        Some("vtt") | Some("webvtt") | Some("text/vtt") => parse_timed(trimmed, true)?,
        Some("srt") | Some("subrip") | Some("application/x-subrip") | Some("text/srt") => {
            parse_timed(trimmed, false)?
        }
        Some("inline") | Some("text") | Some("text/plain") | Some("plain") => parse_inline(trimmed)?,
        Some("scc") | Some("scenarist") | Some("cea608") | Some("cea-608") => parse_scc(trimmed)?,
        Some("cues") | Some("json") => {
            let value: Value = serde_json::from_str(trimmed)
                .map_err(|err| format!("invalid caption cues JSON: {err}"))?;
            cues_from_json(&value)?
        }
        Some(other) => {
            return Err(format!(
                "unsupported caption format '{other}' (use vtt, srt, inline or cues)"
            ))
        }
        None => {
            let upper = trimmed.to_ascii_uppercase();
            if upper.starts_with("SCENARIST_SCC") {
                parse_scc(trimmed)?
            } else if upper.starts_with("WEBVTT") {
                parse_timed(trimmed, true)?
            } else if trimmed.contains("-->") {
                parse_timed(trimmed, false)?
            } else if trimmed.starts_with('[') || trimmed.starts_with('{') {
                match serde_json::from_str::<Value>(trimmed) {
                    Ok(value) if value.is_array() || value.get("cues").is_some() || value.get("caption_cues").is_some() => {
                        cues_from_json(&value)?
                    }
                    _ => parse_inline(trimmed)?,
                }
            } else {
                parse_inline(trimmed)?
            }
        }
    };
    validate_cues(cues)
}

fn parse_inline(text: &str) -> Result<Vec<CaptionCue>, String> {
    let mut cues = Vec::new();
    let mut index = 0usize;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let mut parts = line.splitn(3, '|');
        let first = parts.next().unwrap_or("").trim();
        let second = parts.next().map(str::trim);
        let third = parts.next().map(str::trim);
        let (start_ms, end_ms, raw_text) = match (second, third) {
            (Some(second), Some(third))
                if first.chars().all(|c| c.is_ascii_digit())
                    && !first.is_empty()
                    && second.chars().all(|c| c.is_ascii_digit())
                    && !second.is_empty() =>
            {
                let start: u64 = first
                    .parse()
                    .map_err(|_| format!("invalid inline cue start '{first}'"))?;
                let end: u64 = second
                    .parse()
                    .map_err(|_| format!("invalid inline cue end '{second}'"))?;
                (start, end, third.to_string())
            }
            _ => {
                let start = index as u64 * 3000;
                (start, start + 3000, line.to_string())
            }
        };
        let cleaned = clean_caption_text(&raw_text);
        if cleaned.is_empty() {
            continue;
        }
        cues.push(CaptionCue {
            start_ms,
            end_ms,
            text: cleaned,
            settings: None,
            region: None,
            speaker: None,
            style: None,
        });
        index += 1;
    }
    if cues.is_empty() {
        return Err("no caption cues found".into());
    }
    Ok(cues)
}

fn parse_timed(text: &str, webvtt: bool) -> Result<Vec<CaptionCue>, String> {
    let regions = if webvtt {
        parse_vtt_regions(text)
    } else {
        std::collections::HashMap::new()
    };
    let (default_style, class_styles) = if webvtt {
        parse_vtt_style_blocks(text)
    } else {
        (None, std::collections::HashMap::new())
    };
    let mut cues = Vec::new();
    for block in text.split("\n\n") {
        let block = block.trim();
        if block.is_empty() {
            continue;
        }
        let lines: Vec<&str> = block.lines().collect();
        let first = lines[0].trim();
        if webvtt
            && (first.starts_with("WEBVTT")
                || first.starts_with("NOTE")
                || first.starts_with("STYLE")
                || first.starts_with("REGION"))
        {
            continue;
        }
        let Some(timing_index) = lines.iter().position(|line| line.contains("-->")) else {
            continue;
        };
        let (start_ms, end_ms, raw_settings) = parse_timing_line(lines[timing_index])?;
        if timing_index + 1 >= lines.len() {
            continue;
        }
        let raw_text = lines[timing_index + 1..].join("\n");
        let speaker = extract_vtt_speaker(&raw_text);
        let mut cue_style = default_style.clone();
        if webvtt {
            for class in extract_vtt_classes(&raw_text) {
                if let Some(class_style) = class_styles.get(&class) {
                    merge_safe_style(&mut cue_style, class_style);
                }
            }
        }
        let cleaned = clean_caption_text(&raw_text);
        if cleaned.is_empty() {
            continue;
        }
        // Merge WebVTT region defaults and cue settings (cue settings come last
        // so they override region defaults when both specify the same key).
        let mut settings = raw_settings.trim().to_string();
        let region_id: Option<String> = settings.split_whitespace().find_map(|token| {
            token
                .strip_prefix("region:")
                .map(str::trim)
                .filter(|id| !id.is_empty())
                .map(str::to_string)
        });
        if let Some(id) = &region_id {
            if let Some(region_def) = regions.get(id) {
                if !region_def.is_empty() {
                    settings = format!("{region_def} {settings}");
                }
            }
        }
        let cue = CaptionCue::new(start_ms, end_ms, &cleaned)?;
        cues.push(
            cue.with_webvtt_meta(
                if settings.trim().is_empty() {
                    None
                } else {
                    Some(settings)
                },
                region_id,
                speaker,
            )
            .with_style(cue_style),
        );
    }
    if cues.is_empty() {
        return Err("no caption cues found".into());
    }
    Ok(cues)
}

/// Parse WebVTT `REGION` blocks into `id -> settings` (for cue inheritance).
fn parse_vtt_regions(text: &str) -> std::collections::HashMap<String, String> {
    let mut regions = std::collections::HashMap::new();
    for block in text.split("\n\n") {
        let block = block.trim();
        let mut lines = block.lines();
        let Some(first) = lines.next() else { continue };
        if !first.trim().starts_with("REGION") {
            continue;
        }
        let mut id: Option<String> = None;
        let mut settings: Vec<String> = Vec::new();
        for line in lines {
            let line = line.trim();
            if let Some(value) = line.strip_prefix("id:") {
                let value = value.trim();
                if !value.is_empty() {
                    id = Some(value.to_string());
                }
            } else if !line.is_empty() {
                settings.push(line.to_string());
            }
        }
        if let Some(id) = id {
            regions.insert(id, settings.join(" "));
        }
    }
    regions
}

/// Extract the speaker from a leading/embedded `<v Name>` or `<v.class Name>` tag.
fn extract_vtt_speaker(raw: &str) -> Option<String> {
    let start = raw.find("<v")?;
    let after = &raw[start + 2..];
    let end = after.find('>')?;
    let inner = after[..end].trim();
    let mut tokens = inner.split_whitespace();
    let first = tokens.next()?;
    let speaker = if first.starts_with('.') {
        tokens.next()?
    } else {
        first
    };
    if speaker.is_empty() {
        None
    } else {
        Some(speaker.to_string())
    }
}

fn parse_timing_line(line: &str) -> Result<(u64, u64, String), String> {
    let mut sides = line.splitn(2, "-->");
    let left = sides
        .next()
        .ok_or_else(|| "caption timing line is missing '-->'".to_string())?
        .trim();
    let right = sides
        .next()
        .ok_or_else(|| "caption timing line is missing end time".to_string())?
        .trim();
    let start_ms = parse_timestamp(left.trim_start_matches(|c: char| !c.is_ascii_digit()))
        .ok_or_else(|| format!("invalid caption start timestamp '{left}'"))?;
    let end_token = right.split_whitespace().next().unwrap_or("");
    let end_ms = parse_timestamp(end_token)
        .ok_or_else(|| format!("invalid caption end timestamp '{end_token}'"))?;
    let settings = if right.len() > end_token.len() {
        right[end_token.len()..].trim().to_string()
    } else {
        String::new()
    };
    Ok((start_ms, end_ms, settings))
}

/// Parse Scenarist Closed Caption (`.scc`) content: timestamped hex words with
/// CEA-608 odd parity. Supports pop-on memory (RCL text -> EOC swap -> EDM
/// erase), roll-up/direct captioning (RDC/RU2..4, CR newline, EDM), backspace,
/// mid-row colors, background attributes, special North American characters and
/// extended Spanish/French and Portuguese/German/Danish character sets.
fn parse_scc(text: &str) -> Result<Vec<CaptionCue>, String> {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Mode {
        PopOn,
        RollUp,
    }
    #[derive(Debug, Clone, Default)]
    struct Memory {
        text: String,
        color: Option<&'static str>,
        background: Option<&'static str>,
    }
    fn style_of(memory: &Memory) -> Option<String> {
        let mut parts = Vec::new();
        if let Some(color) = memory.color {
            parts.push(format!("color:{color}"));
        }
        if let Some(background) = memory.background {
            parts.push(format!("background-color:{background}"));
        }
        if parts.is_empty() {
            None
        } else {
            Some(parts.join(";"))
        }
    }
    fn flush(memory: &mut Memory, start: &mut Option<u64>, end_ms: u64, cues: &mut Vec<CaptionCue>) {
        let cleaned = memory.text.trim().to_string();
        let style = style_of(memory);
        memory.text.clear();
        memory.color = None;
        memory.background = None;
        if let Some(begin) = start.take() {
            if !cleaned.is_empty() {
                let end = if end_ms > begin { end_ms } else { begin + 1000 };
                if let Ok(cue) = CaptionCue::new(begin, end, &cleaned) {
                    cues.push(cue.with_style(style));
                }
            }
        }
    }
    fn target<'a>(mode: Mode, displayed: &'a mut Memory, nondisplayed: &'a mut Memory) -> &'a mut Memory {
        if mode == Mode::PopOn {
            nondisplayed
        } else {
            displayed
        }
    }
    fn append_char(
        mode: Mode,
        displayed: &mut Memory,
        nondisplayed: &mut Memory,
        displayed_start: &mut Option<u64>,
        ts: u64,
        ch: char,
    ) {
        if ch == '\0' {
            return;
        }
        if mode == Mode::PopOn {
            nondisplayed.text.push(ch);
        } else {
            displayed_start.get_or_insert(ts);
            displayed.text.push(ch);
        }
    }

    let mut cues: Vec<CaptionCue> = Vec::new();
    let mut displayed = Memory::default();
    let mut nondisplayed = Memory::default();
    let mut displayed_start: Option<u64> = None;
    let mut mode = Mode::PopOn;
    let mut last_ts: u64 = 0;
    let mut saw_data = false;

    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.to_ascii_uppercase().starts_with("SCENARIST_SCC") {
            continue;
        }
        let mut split = line.splitn(2, char::is_whitespace);
        let Some(ts_text) = split.next() else { continue };
        let Some(data_text) = split.next() else { continue };
        let ts = parse_scc_timestamp(ts_text)
            .ok_or_else(|| format!("invalid SCC timestamp '{ts_text}'"))?;
        last_ts = ts;
        saw_data = true;
        for word in data_text.split_whitespace() {
            if word.len() != 4 || !word.chars().all(|c| c.is_ascii_hexdigit()) {
                return Err(format!("invalid SCC word '{word}'"));
            }
            let value = u16::from_str_radix(word, 16)
                .map_err(|_| format!("invalid SCC word '{word}'"))?;
            let b1 = ((value >> 8) as u8) & 0x7F;
            let b2 = (value as u8) & 0x7F;

            // CEA-608 control codes (channel 1: 0x14/0x15, channel 2: 0x1C/0x1D).
            if (b1 == 0x14 || b1 == 0x1C || b1 == 0x15 || b1 == 0x1D)
                && (0x20..=0x2F).contains(&b2)
            {
                if b1 == 0x14 || b1 == 0x1C {
                    match b2 {
                        0x20 => mode = Mode::PopOn, // RCL Resume Caption Loading
                        0x21 => {
                            let mem = target(mode, &mut displayed, &mut nondisplayed);
                            mem.text.pop();
                        }
                        0x25..=0x27 => mode = Mode::RollUp, // RU2/RU3/RU4
                        0x29 => mode = Mode::RollUp,        // RDC Resume Direct Captioning
                        0x2A | 0x2B => {}                  // TR / RTD text restart
                        0x2C => flush(&mut displayed, &mut displayed_start, ts, &mut cues), // EDM
                        0x2D => match mode {
                            Mode::PopOn => nondisplayed.text.push('\n'),
                            Mode::RollUp => {
                                if displayed_start.is_some() {
                                    displayed.text.push('\n');
                                }
                            }
                        }, // CR
                        0x2E => {
                            // ENM Erase Non-displayed Memory
                            nondisplayed.text.clear();
                            nondisplayed.color = None;
                            nondisplayed.background = None;
                        }
                        0x2F => {
                            // EOC End of Caption: display non-displayed memory.
                            flush(&mut displayed, &mut displayed_start, ts, &mut cues);
                            std::mem::swap(&mut displayed, &mut nondisplayed);
                            displayed_start = if displayed.text.trim().is_empty() {
                                None
                            } else {
                                Some(ts)
                            };
                        }
                        _ => {}
                    }
                }
                continue;
            }

            // Extended characters: 0x12/0x1A (Spanish/French) and
            // 0x13/0x1B (Portuguese/German/Danish) + 0x20..=0x3F.
            if matches!(b1, 0x12 | 0x1A | 0x13 | 0x1B) && (0x20..=0x3F).contains(&b2) {
                let table = if b1 == 0x12 || b1 == 0x1A { 0 } else { 1 };
                if let Some(ch) = cea608_extended_char(table, b2) {
                    append_char(mode, &mut displayed, &mut nondisplayed, &mut displayed_start, ts, ch);
                }
                continue;
            }

            // Mid-row codes: 0x11/0x19 + 0x20..=0x2F (colors/indent/italics).
            if (b1 == 0x11 || b1 == 0x19) && (0x20..=0x2F).contains(&b2) {
                if let Some(color) = cea608_midrow_color(b2) {
                    target(mode, &mut displayed, &mut nondisplayed).color = color;
                }
                continue;
            }

            // Background attributes: 0x10/0x18 + 0x20..=0x2F.
            if (b1 == 0x10 || b1 == 0x18) && (0x20..=0x2F).contains(&b2) {
                if let Some(background) = cea608_background_color(b2) {
                    target(mode, &mut displayed, &mut nondisplayed).background = background;
                }
                continue;
            }

            // Special North American characters: 0x11/0x19 + 0x30..=0x3F.
            if (b1 == 0x11 || b1 == 0x19) && (0x30..=0x3F).contains(&b2) {
                if let Some(ch) = cea608_special_char(b2) {
                    append_char(mode, &mut displayed, &mut nondisplayed, &mut displayed_start, ts, ch);
                }
                continue;
            }

            // PAC (Preamble Address Code) and tabs/indent carry no text here.
            if (0x10..=0x1F).contains(&b1) && ((0x20..=0x2F).contains(&b2) || (0x40..=0x7F).contains(&b2)) {
                continue;
            }

            // Basic characters (two 7-bit bytes per word).
            for byte in [b1, b2] {
                if byte >= 0x20 {
                    let ch = cea608_basic_char(byte);
                    append_char(mode, &mut displayed, &mut nondisplayed, &mut displayed_start, ts, ch);
                }
            }
        }
    }

    let tail_end = if last_ts > 0 { last_ts + 3000 } else { 3000 };
    flush(&mut displayed, &mut displayed_start, tail_end, &mut cues);
    if !saw_data || cues.is_empty() {
        return Err("no caption cues found".into());
    }
    Ok(cues)
}

/// Parse an SCC timestamp `HH:MM:SS:FF` (or drop-frame `HH:MM:SS;FF`) at 30 fps.
fn parse_scc_timestamp(text: &str) -> Option<u64> {
    let normalized = text.trim().replace(';', ":");
    let parts: Vec<&str> = normalized.split(':').collect();
    if parts.len() != 4 {
        return None;
    }
    let hours: u64 = parts[0].parse().ok()?;
    let minutes: u64 = parts[1].parse().ok()?;
    let seconds: u64 = parts[2].parse().ok()?;
    let frames: u64 = parts[3].parse().ok()?;
    if minutes >= 60 || seconds >= 60 || frames >= 60 {
        return None;
    }
    Some((hours * 3600 + minutes * 60 + seconds) * 1000 + frames * 1000 / 30)
}

/// CEA-608 basic character set (printable 0x20..=0x7F with the ten special
/// positions defined by the standard).
fn cea608_basic_char(byte: u8) -> char {
    match byte {
        0x2A => 'á',
        0x5C => 'é',
        0x5E => 'í',
        0x5F => 'ó',
        0x60 => 'ú',
        0x7B => 'ç',
        0x7C => '÷',
        0x7D => 'Ñ',
        0x7E => 'ñ',
        0x7F => '█',
        b if (0x20..=0x7E).contains(&b) => b as char,
        _ => '\0',
    }
}

/// CEA-608 special North American character set (second byte 0x30..=0x3F).
fn cea608_special_char(byte: u8) -> Option<char> {
    Some(match byte {
        0x30 => '®',
        0x31 => '°',
        0x32 => '½',
        0x33 => '¿',
        0x34 => '™',
        0x35 => '¢',
        0x36 => '£',
        0x37 => '♪',
        0x38 => 'à',
        0x39 => '\u{00A0}',
        0x3A => 'è',
        0x3B => 'â',
        0x3C => 'ê',
        0x3D => 'î',
        0x3E => 'ô',
        0x3F => 'û',
        _ => return None,
    })
}

/// CEA-608 extended character sets: table 0 = Spanish/French (0x12/0x1A),
/// table 1 = Portuguese/German/Danish (0x13/0x1B); byte range 0x20..=0x3F.
fn cea608_extended_char(table: u8, byte: u8) -> Option<char> {
    if !(0x20..=0x3F).contains(&byte) {
        return None;
    }
    const SPANISH_FRENCH: [char; 32] = [
        'Á', 'É', 'Ó', 'Ú', 'Ü', 'ü', '‘', '¡', '*', '’', '—', '©', '℠', '•', '“', '”', 'À',
        'Â', 'Ç', 'È', 'Ê', 'Ë', 'ë', 'Î', 'Ï', 'ï', 'Ô', 'Ù', 'ù', 'Û', '«', '»',
    ];
    const PORTUGUESE_GERMAN: [char; 32] = [
        'Ã', 'ã', 'Í', 'Ì', 'ì', 'Ò', 'ò', 'Õ', 'õ', '{', '}', '\\', '^', '_', '|', '~', 'Ä',
        'ä', 'Ö', 'ö', 'ß', '¥', '¤', '│', 'Å', 'å', 'Ø', 'ø', '┌', '┐', '└', '┘',
    ];
    let index = usize::from(byte - 0x20);
    Some(if table == 0 {
        SPANISH_FRENCH[index]
    } else {
        PORTUGUESE_GERMAN[index]
    })
}

fn cea608_midrow_color(byte: u8) -> Option<Option<&'static str>> {
    match byte {
        0x20 | 0x27 => Some(None),
        0x21 => Some(Some("#00ff00")),
        0x22 => Some(Some("#0000ff")),
        0x23 => Some(Some("#00ffff")),
        0x24 => Some(Some("#ff0000")),
        0x25 => Some(Some("#ffff00")),
        0x26 => Some(Some("#ff00ff")),
        _ => None,
    }
}

fn cea608_background_color(byte: u8) -> Option<Option<&'static str>> {
    match byte {
        0x20 => Some(Some("#ffffff")),
        0x21 => Some(Some("#00ff00")),
        0x22 => Some(Some("#0000ff")),
        0x23 => Some(Some("#00ffff")),
        0x24 => Some(Some("#ff0000")),
        0x25 => Some(Some("#ffff00")),
        0x26 => Some(Some("#ff00ff")),
        0x27 => Some(Some("#000000")),
        0x28..=0x2F => Some(None),
        _ => None,
    }
}

fn cea608_encode_basic(ch: char) -> Option<u8> {
    (0x20u8..=0x7F).find(|&byte| cea608_basic_char(byte) == ch)
}

fn cea608_encode_special(ch: char) -> Option<u8> {
    (0x30u8..=0x3F).find(|&byte| cea608_special_char(byte) == Some(ch))
}

fn cea608_encode_extended(ch: char) -> Option<(u8, u8)> {
    for table in 0u8..2 {
        for byte in 0x20u8..=0x3F {
            if cea608_extended_char(table, byte) == Some(ch) {
                return Some((if table == 0 { 0x12 } else { 0x13 }, byte));
            }
        }
    }
    None
}

fn cea608_color_code(hex: &str) -> Option<u8> {
    match hex.trim().to_ascii_lowercase().as_str() {
        "#ffffff" | "white" => Some(0x20),
        "#00ff00" | "lime" | "green" => Some(0x21),
        "#0000ff" | "blue" => Some(0x22),
        "#00ffff" | "cyan" | "aqua" => Some(0x23),
        "#ff0000" | "red" => Some(0x24),
        "#ffff00" | "yellow" => Some(0x25),
        "#ff00ff" | "magenta" | "fuchsia" => Some(0x26),
        _ => None,
    }
}

fn cea608_background_code(hex: &str) -> Option<u8> {
    match hex.trim().to_ascii_lowercase().as_str() {
        "#ffffff" | "white" => Some(0x20),
        "#00ff00" | "lime" | "green" => Some(0x21),
        "#0000ff" | "blue" => Some(0x22),
        "#00ffff" | "cyan" | "aqua" => Some(0x23),
        "#ff0000" | "red" => Some(0x24),
        "#ffff00" | "yellow" => Some(0x25),
        "#ff00ff" | "magenta" | "fuchsia" => Some(0x26),
        "#000000" | "black" => Some(0x27),
        _ => None,
    }
}

fn cea608_style_declaration(style: &str, key: &str) -> Option<String> {
    style.split(';').find_map(|part| {
        let (name, value) = part.split_once(':')?;
        if name.trim() == key {
            Some(value.trim().to_string())
        } else {
            None
        }
    })
}

fn cea608_with_parity(byte: u8) -> u8 {
    let clean = byte & 0x7F;
    if clean.count_ones() % 2 == 0 {
        clean | 0x80
    } else {
        clean
    }
}

fn cea608_word(first: u8, second: u8) -> u16 {
    (u16::from(cea608_with_parity(first)) << 8) | u16::from(cea608_with_parity(second))
}

fn cea608_push_byte(pending: &mut Option<u8>, byte: u8, words: &mut Vec<u16>) {
    if let Some(first) = pending.take() {
        words.push(cea608_word(first, byte));
    } else {
        *pending = Some(byte);
    }
}

fn cea608_flush_pending(pending: &mut Option<u8>, words: &mut Vec<u16>) {
    if let Some(first) = pending.take() {
        words.push(cea608_word(first, 0x00));
    }
}

fn cea608_push_control(pending: &mut Option<u8>, first: u8, second: u8, words: &mut Vec<u16>) {
    cea608_flush_pending(pending, words);
    words.push(cea608_word(first, second));
}

fn cea608_encode_text(text: &str, words: &mut Vec<u16>) {
    let mut pending: Option<u8> = None;
    for ch in text.chars() {
        if ch == '\n' || ch == '\r' {
            cea608_push_control(&mut pending, 0x14, 0x2D, words);
            continue;
        }
        if let Some(byte) = cea608_encode_basic(ch) {
            cea608_push_byte(&mut pending, byte, words);
        } else if let Some(byte) = cea608_encode_special(ch) {
            cea608_push_control(&mut pending, 0x11, byte, words);
        } else if let Some((first, second)) = cea608_encode_extended(ch) {
            cea608_push_control(&mut pending, first, second, words);
        } else if let Some(byte) = cea608_encode_basic('?') {
            cea608_push_byte(&mut pending, byte, words);
        }
    }
    cea608_flush_pending(&mut pending, words);
}

fn cea608_frame_from_ms(ms: u64) -> u64 {
    ((ms as f64) * 30.0 / 1000.0).round() as u64
}

fn format_scc_frame(frame: u64) -> String {
    let total_seconds = frame / 30;
    let frames = frame % 30;
    let hours = total_seconds / 3600;
    let minutes = (total_seconds % 3600) / 60;
    let seconds = total_seconds % 60;
    format!("{hours:02}:{minutes:02}:{seconds:02}:{frames:02}")
}

/// Export caption cues as CEA-608 in Scenarist SCC format (pop-on memory:
/// RCL + color/background + text + EOC at the cue start frame, EDM at the cue
/// end frame). Basic characters, special North American characters, extended
/// characters, newlines and the safe style color/background subset are encoded.
pub fn export_scc(cues: &[CaptionCue]) -> String {
    let mut out = String::from("Scenarist_SCC V1.0\n\n");
    for cue in cues {
        let start_frame = cea608_frame_from_ms(cue.start_ms);
        let mut end_frame = cea608_frame_from_ms(cue.end_ms);
        if end_frame <= start_frame {
            end_frame = start_frame + 1;
        }
        let mut words: Vec<u16> = Vec::new();
        words.push(cea608_word(0x14, 0x20)); // RCL
        words.push(cea608_word(0x14, 0x20));
        if let Some(style) = &cue.style {
            if let Some(color) = cea608_style_declaration(style, "color") {
                if let Some(code) = cea608_color_code(&color) {
                    words.push(cea608_word(0x11, code));
                }
            }
            if let Some(background) = cea608_style_declaration(style, "background-color") {
                if let Some(code) = cea608_background_code(&background) {
                    words.push(cea608_word(0x10, code));
                }
            }
        }
        cea608_encode_text(&cue.text, &mut words);
        words.push(cea608_word(0x14, 0x2F)); // EOC
        let word_text: Vec<String> = words.iter().map(|word| format!("{word:04x}")).collect();
        out.push_str(&format!(
            "{}\t{}\n",
            format_scc_frame(start_frame),
            word_text.join(" ")
        ));
        out.push_str(&format!(
            "{}\t{:04x}\n\n",
            format_scc_frame(end_frame),
            cea608_word(0x14, 0x2C) // EDM
        ));
    }
    out
}

/// Alias for [`export_scc`]: CEA-608 closed captions are distributed in SCC.
pub fn export_cea608(cues: &[CaptionCue]) -> String {
    export_scc(cues)
}

fn format_vtt_timestamp(ms: u64) -> String {
    let hours = ms / 3_600_000;
    let minutes = (ms % 3_600_000) / 60_000;
    let seconds = (ms % 60_000) / 1000;
    let millis = ms % 1000;
    format!("{hours:02}:{minutes:02}:{seconds:02}.{millis:03}")
}

fn format_srt_timestamp(ms: u64) -> String {
    let hours = ms / 3_600_000;
    let minutes = (ms % 3_600_000) / 60_000;
    let seconds = (ms % 60_000) / 1000;
    let millis = ms % 1000;
    format!("{hours:02}:{minutes:02}:{seconds:02},{millis:03}")
}

/// Export cues as WebVTT (cue settings retained; sanitized style color/position
/// is emitted as inline safe settings where possible).
pub fn export_webvtt(cues: &[CaptionCue]) -> String {
    let mut out = String::from("WEBVTT\n\n");
    for cue in cues {
        out.push_str(&format!(
            "{} --> {}",
            format_vtt_timestamp(cue.start_ms),
            format_vtt_timestamp(cue.end_ms)
        ));
        let mut extra_position: Option<String> = None;
        if let Some(style) = &cue.style {
            extra_position = cea608_style_declaration(style, "position");
        }
        let mut settings_tokens: Vec<String> = Vec::new();
        if let Some(settings) = &cue.settings {
            for token in settings.split_whitespace() {
                // A sanitized cue `position` overrides the cue-setting position
                // so exported WebVTT never carries duplicate `position:` tokens.
                if extra_position.is_some() && token.to_ascii_lowercase().starts_with("position:") {
                    continue;
                }
                settings_tokens.push(token.to_string());
            }
        }
        if let Some(position) = extra_position {
            settings_tokens.push(format!("position:{position}"));
        }
        if !settings_tokens.is_empty() {
            out.push(' ');
            out.push_str(&settings_tokens.join(" "));
        }
        out.push('\n');
        if let Some(speaker) = &cue.speaker {
            out.push_str(&format!("<v {speaker}>"));
        }
        out.push_str(&cue.text);
        if cue.speaker.is_some() {
            out.push_str("</v>");
        }
        out.push_str("\n\n");
    }
    out
}

/// Export cues as SubRip SRT.
pub fn export_srt(cues: &[CaptionCue]) -> String {
    let mut out = String::new();
    for (index, cue) in cues.iter().enumerate() {
        out.push_str(&format!(
            "{}\n{} --> {}\n{}\n\n",
            index + 1,
            format_srt_timestamp(cue.start_ms),
            format_srt_timestamp(cue.end_ms),
            cue.text
        ));
    }
    out
}

/// Parse `HH:MM:SS.mmm`, `HH:MM:SS,mmm`, `MM:SS.mmm` or `MM:SS,mmm` to ms.
pub fn parse_timestamp(text: &str) -> Option<u64> {
    let trimmed = text.trim();
    let parts: Vec<&str> = trimmed.split(':').collect();
    let (hours, minutes, seconds) = match parts.as_slice() {
        [h, m, s] => (h.parse::<u64>().ok()?, m.parse::<u64>().ok()?, *s),
        [m, s] => (0u64, m.parse::<u64>().ok()?, *s),
        _ => return None,
    };
    if minutes >= 60 {
        return None;
    }
    let (sec_text, frac_text) = match seconds.find(|c| c == '.' || c == ',') {
        Some(pos) => (&seconds[..pos], Some(&seconds[pos + 1..])),
        None => (seconds, None),
    };
    let secs: u64 = sec_text.parse().ok()?;
    if secs >= 60 {
        return None;
    }
    let millis = match frac_text {
        None => 0u64,
        Some(frac) => {
            if frac.is_empty() || frac.len() > 3 || !frac.chars().all(|c| c.is_ascii_digit()) {
                return None;
            }
            let mut value: u64 = frac.parse().ok()?;
            for _ in frac.len()..3 {
                value *= 10;
            }
            value
        }
    };
    Some((hours * 3600 + minutes * 60 + secs) * 1000 + millis)
}

/// Strip simple WebVTT markup tags and decode a few common entities.
fn clean_caption_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut in_tag = false;
    for ch in raw.chars() {
        if in_tag {
            if ch == '>' {
                in_tag = false;
            }
            continue;
        }
        if ch == '<' {
            in_tag = true;
            continue;
        }
        out.push(ch);
    }
    let decoded = out
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&nbsp;", " ")
        .replace("&lrm;", "")
        .replace("&rlm;", "");
    let cleaned: Vec<String> = decoded
        .lines()
        .map(|line| line.trim().to_string())
        .filter(|line| !line.is_empty())
        .collect();
    cleaned.join("\n")
}

/// Sanitize WebVTT STYLE/cue style declarations to the safe overlay subset
/// (`color`, `background-color`/`background`, `text-align`, `position`).
/// Colors accept hex, named safe colors, or numeric `rgb/rgba/hsl/hsla()`;
/// `url(...)`, `var(...)`, `expression(...)`, HTML/CSS control characters and
/// all other properties are dropped. Returns `None` when nothing safe remains.
pub fn sanitize_cue_style(raw: &str) -> Option<String> {
    let mut declarations: Vec<(String, String)> = Vec::new();
    for part in raw.split(';') {
        let Some((key, value)) = part.split_once(':') else {
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        let value = value.trim();
        let sanitized = match key.as_str() {
            "color" => sanitize_css_color(value)
                .map(|color| ("color".to_string(), color)),
            "background-color" | "background" => sanitize_css_color(value)
                .map(|color| ("background-color".to_string(), color)),
            "text-align" => {
                let lower = value.to_ascii_lowercase();
                matches!(
                    lower.as_str(),
                    "left" | "center" | "right" | "start" | "end" | "justify"
                )
                .then(|| ("text-align".to_string(), lower))
            }
            "position" => sanitize_css_position(value)
                .map(|position| ("position".to_string(), position)),
            _ => None,
        };
        if let Some((key, value)) = sanitized {
            if let Some(existing) = declarations.iter_mut().find(|(k, _)| *k == key) {
                existing.1 = value;
            } else {
                declarations.push((key, value));
            }
        }
    }
    if declarations.is_empty() {
        return None;
    }
    Some(
        declarations
            .into_iter()
            .map(|(key, value)| format!("{key}:{value}"))
            .collect::<Vec<_>>()
            .join(";"),
    )
}

fn sanitize_css_color(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.len() > 96 {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    const NAMED: &[&str] = &[
        "black", "white", "red", "green", "blue", "yellow", "cyan", "magenta", "gray", "grey",
        "orange", "lime", "aqua", "navy", "teal", "maroon", "olive", "purple", "silver", "fuchsia",
        "transparent",
    ];
    if NAMED.contains(&lower.as_str()) {
        return Some(lower);
    }
    if let Some(hex) = lower.strip_prefix('#') {
        if matches!(hex.len(), 3 | 4 | 6 | 8) && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Some(format!("#{hex}"));
        }
        return None;
    }
    let open = lower.find('(')?;
    if !lower.ends_with(')') {
        return None;
    }
    let name = &lower[..open];
    if !matches!(name, "rgb" | "rgba" | "hsl" | "hsla") {
        return None;
    }
    let args = &lower[open + 1..lower.len() - 1];
    if args.is_empty()
        || !args.bytes().all(|b| {
            b.is_ascii_digit() || matches!(b, b'.' | b',' | b'%' | b'/' | b' ' | b'\t')
        })
        || !args.bytes().any(|b| b.is_ascii_digit())
    {
        return None;
    }
    let normalized_args = args.split_whitespace().collect::<Vec<_>>().join(" ");
    Some(format!("{name}({normalized_args})"))
}

fn sanitize_css_position(value: &str) -> Option<String> {
    let trimmed = value.trim();
    let trimmed = trimmed.strip_suffix('%').unwrap_or(trimmed).trim();
    if trimmed.is_empty()
        || trimmed.len() > 8
        || !trimmed.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        || trimmed.matches('.').count() > 1
    {
        return None;
    }
    let number: f64 = trimmed.parse().ok()?;
    if !number.is_finite() || !(0.0..=100.0).contains(&number) {
        return None;
    }
    Some(format!("{trimmed}%"))
}

fn merge_safe_style(existing: &mut Option<String>, addition: &str) {
    let combined = match existing {
        Some(current) if !current.trim().is_empty() => format!("{current};{addition}"),
        _ => addition.to_string(),
    };
    if let Some(clean) = sanitize_cue_style(&combined) {
        *existing = Some(clean);
    }
}

/// Parse WebVTT `STYLE` blocks, accepting only `::cue { ... }` (default) and
/// `::cue(.class) { ... }` rules whose declarations survive the safe subset.
fn parse_vtt_style_blocks(
    text: &str,
) -> (Option<String>, std::collections::HashMap<String, String>) {
    let mut default_style: Option<String> = None;
    let mut classes: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    for block in text.split("\n\n") {
        let block = block.trim();
        let mut lines = block.lines();
        let Some(first) = lines.next() else { continue };
        if !first.trim().starts_with("STYLE") {
            continue;
        }
        let css = lines.collect::<Vec<_>>().join(" ");
        let mut rest = css.as_str();
        while let Some(open) = rest.find('{') {
            let selector = rest[..open].trim();
            let Some(close_rel) = rest[open + 1..].find('}') else { break };
            let body = &rest[open + 1..open + 1 + close_rel];
            rest = &rest[open + 1 + close_rel + 1..];
            let selector = selector.split_whitespace().collect::<Vec<_>>().join(" ");
            if selector == "::cue" || selector == "::cue(*)" {
                merge_safe_style(&mut default_style, body);
            } else if let Some(inner) = selector
                .strip_prefix("::cue(")
                .and_then(|value| value.strip_suffix(')'))
            {
                let class = inner.trim().trim_start_matches('.').trim();
                if !class.is_empty()
                    && class
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                {
                    if let Some(clean) = sanitize_cue_style(body) {
                        let entry = classes.entry(class.to_string()).or_default();
                        let combined = if entry.is_empty() {
                            clean
                        } else {
                            format!("{entry};{clean}")
                        };
                        if let Some(merged) = sanitize_cue_style(&combined) {
                            *entry = merged;
                        }
                    }
                }
            }
        }
    }
    (default_style, classes)
}

/// Extract WebVTT cue class names from tags like `<c.red>`, `<c.red.bold>` or
/// `<c.red>` opening tags in raw cue payload text.
fn extract_vtt_classes(raw: &str) -> Vec<String> {
    let mut classes = Vec::new();
    let mut rest = raw;
    while let Some(pos) = rest.find("<c") {
        let after = &rest[pos + 2..];
        let Some(end) = after.find('>') else { break };
        let tag = after[..end].trim();
        let tokens = if let Some(spec) = tag.strip_prefix('.') {
            spec.split(['.', ' ', '\t']).collect::<Vec<_>>()
        } else if let Some(rest_tag) = tag.strip_prefix(' ') {
            rest_tag.split(['.', ' ', '\t']).collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        for token in tokens {
            let class = token.trim();
            if !class.is_empty()
                && class
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                && !classes.iter().any(|existing| existing == class)
            {
                classes.push(class.to_string());
            }
        }
        rest = &after[end + 1..];
    }
    classes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_webvtt_with_header_note_tags_and_entities() {
        let vtt = "WEBVTT - Evening News\n\nNOTE This is a comment\nignored\n\nintro\n00:00:01.000 --> 00:00:04.500 align:start\n<v Anchor>Hello &amp; welcome</v>\n\n00:01:05.250 --> 00:01:08.000\nLine one\n<i>Line two</i>\n";
        let cues = parse_captions(vtt, Some("vtt")).unwrap();
        assert_eq!(cues.len(), 2);
        assert_eq!(cues[0].start_ms, 1000);
        assert_eq!(cues[0].end_ms, 4500);
        assert_eq!(cues[0].text, "Hello & welcome");
        assert_eq!(cues[1].start_ms, 65250);
        assert_eq!(cues[1].end_ms, 68000);
        assert_eq!(cues[1].text, "Line one\nLine two");
        // Auto-detection also identifies WebVTT.
        let auto = parse_captions(vtt, None).unwrap();
        assert_eq!(auto, cues);
    }

    #[test]
    fn parses_srt_indexes_and_comma_timestamps() {
        let srt = "1\r\n00:00:00,500 --> 00:00:02,000\r\nFirst caption\r\n\r\n2\r\n00:00:02,250 --> 00:00:05,125\r\nSecond caption\r\nwith two lines\r\n";
        let cues = parse_captions(srt, Some("srt")).unwrap();
        assert_eq!(cues.len(), 2);
        assert_eq!((cues[0].start_ms, cues[0].end_ms), (500, 2000));
        assert_eq!(cues[0].text, "First caption");
        assert_eq!((cues[1].start_ms, cues[1].end_ms), (2250, 5125));
        assert_eq!(cues[1].text, "Second caption\nwith two lines");
        // Auto-detect timed content without a WEBVTT header.
        assert_eq!(parse_captions(srt, None).unwrap(), cues);
    }

    #[test]
    fn parses_inline_lines_and_explicit_millisecond_cues() {
        let inline = "Welcome to the show\n\n  Second line  \nThird line\n";
        let cues = parse_captions(inline, Some("inline")).unwrap();
        assert_eq!(cues.len(), 3);
        assert_eq!((cues[0].start_ms, cues[0].end_ms, cues[0].text.as_str()), (0, 3000, "Welcome to the show"));
        assert_eq!((cues[1].start_ms, cues[1].end_ms, cues[1].text.as_str()), (3000, 6000, "Second line"));
        assert_eq!((cues[2].start_ms, cues[2].end_ms, cues[2].text.as_str()), (6000, 9000, "Third line"));

        let explicit = "0|1500|Breaking news\n2000|4200|Weather & traffic";
        let cues = parse_captions(explicit, None).unwrap();
        assert_eq!(cues.len(), 2);
        assert_eq!((cues[0].start_ms, cues[0].end_ms), (0, 1500));
        assert_eq!(cues[1].start_ms, 2000);
        assert_eq!(cues[1].end_ms, 4200);
        assert_eq!(cues[1].text, "Weather & traffic");
        // Unsorted input is sorted by start time.
        let unsorted = "5000|6000|Later\n1000|2000|Earlier";
        let cues = parse_captions(unsorted, Some("inline")).unwrap();
        assert_eq!(cues[0].text, "Earlier");
        assert_eq!(cues[1].text, "Later");
    }

    #[test]
    fn parses_json_cues_and_validates_errors() {
        let json_cues = r#"[{"start_ms":0,"end_ms":2000,"text":"One"},{"start_ms":2000,"end_ms":4000,"text":" Two "}]"#;
        let cues = parse_captions(json_cues, Some("cues")).unwrap();
        assert_eq!(cues.len(), 2);
        assert_eq!(cues[1].text, "Two");
        let wrapped = r#"{"caption_cues":[{"start_ms":10,"end_ms":20,"text":"x"}]}"#;
        assert_eq!(parse_captions(wrapped, None).unwrap()[0].text, "x");

        assert!(parse_captions("   ", None).is_err());
        assert!(parse_captions("00:00:05.000 --> 00:00:02.000\nBackwards", Some("vtt")).is_err());
        assert!(parse_captions("00:00:00.000 --> 00:00:02.000\n\n", Some("vtt")).is_err());
        assert!(parse_captions("no cues", Some("bogus")).unwrap_err().contains("unsupported"));
        assert!(parse_captions(r#"[{"start_ms":5,"end_ms":5,"text":"x"}]"#, Some("cues")).is_err());
        assert!(parse_captions(r#"[{"start_ms":0,"end_ms":5,"text":"  "}]"#, Some("cues")).is_err());
        let too_many = (0..=MAX_CUES)
            .map(|i| format!("{}|{}|Cue {i}", i * 1000, i * 1000 + 500))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(parse_captions(&too_many, Some("inline")).unwrap_err().contains("at most"));
        assert_eq!(parse_timestamp("01:02:03,400"), Some(3_723_400));
        assert_eq!(parse_timestamp("02:03.500"), Some(123_500));
        assert_eq!(parse_timestamp("bad"), None);
    }

    #[test]
    fn cue_json_round_trip_and_validation() {
        let cue = CaptionCue::new(100, 900, " Hello ").unwrap();
        assert_eq!(cue.text, "Hello");
        assert_eq!(CaptionCue::from_json(&cue.to_json()).unwrap(), cue);
        let restored = cues_from_json(&cues_to_json(&[cue.clone()])).unwrap();
        assert_eq!(restored, vec![cue.clone()]);
        assert!(CaptionCue::new(900, 900, "x").is_err());
        assert!(CaptionCue::new(0, 10, "   ").is_err());
        assert!(cues_from_json(&json!([{"start_ms":0,"end_ms":10}])).is_err());
        assert!(cues_from_json(&json!("nope")).is_err());
    }

    #[test]
    fn webvtt_regions_settings_and_voice_are_preserved() {
        let vtt = "WEBVTT\n\nREGION\nid:top\nwidth:40%\nlines:2\nregionanchor:0%,0%\nviewportanchor:10%,10%\nalign:left\n\nSTYLE\n::cue { color: lime; }\n\n00:00:01.000 --> 00:00:03.000 align:start position:15% line:80% size:60% region:top\n<v.loud Alice>Hello there</v>\n\n00:00:04.000 --> 00:00:05.000 line:20%\n<v Bob>Second &amp; last\n";
        let cues = parse_captions(vtt, Some("vtt")).unwrap();
        assert_eq!(cues.len(), 2);
        let first = &cues[0];
        assert_eq!(first.text, "Hello there");
        assert_eq!(first.speaker.as_deref(), Some("Alice"));
        assert_eq!(first.region.as_deref(), Some("top"));
        let settings = first.settings.as_deref().unwrap();
        assert!(settings.contains("width:40%"), "{settings}");
        assert!(settings.contains("viewportanchor:10%,10%"), "{settings}");
        assert!(settings.contains("align:start"), "{settings}");
        assert!(settings.contains("position:15%"), "{settings}");
        assert!(settings.contains("line:80%"), "{settings}");
        assert!(settings.contains("region:top"), "{settings}");
        let second = &cues[1];
        assert_eq!(second.text, "Second & last");
        assert_eq!(second.speaker.as_deref(), Some("Bob"));
        assert_eq!(second.region, None);
        assert_eq!(second.settings.as_deref(), Some("line:20%"));
        // Metadata survives the JSON round-trip.
        let restored = cues_from_json(&cues_to_json(&cues)).unwrap();
        assert_eq!(restored, cues);
        assert_eq!(restored[0].speaker.as_deref(), Some("Alice"));
        assert_eq!(restored[0].region.as_deref(), Some("top"));
        // Plain cues without settings keep null metadata.
        let plain = parse_captions("00:00:00.000 --> 00:00:01.000\nPlain", Some("vtt")).unwrap();
        assert_eq!(plain[0].settings, None);
        assert_eq!(plain[0].speaker, None);
        assert!(plain[0].to_json()["settings"].is_null());
    }

    fn scc_hex_word(first: u8, second: u8) -> String {
        format!("{:04x}", cea608_word(first, second))
    }

    fn scc_hex_text(text: &str) -> Vec<String> {
        let mut words = Vec::new();
        cea608_encode_text(text, &mut words);
        words.iter().map(|word| format!("{word:04x}")).collect()
    }

    fn scc_document(events: &[(u64, Vec<String>)]) -> String {
        let mut out = String::from("Scenarist_SCC V1.0\n\n");
        for (ms, words) in events {
            out.push_str(&format!("{}\t{}\n", format_scc_frame(cea608_frame_from_ms(*ms)), words.join(" ")));
        }
        out
    }

    fn words(items: &[Vec<String>]) -> Vec<String> {
        items.iter().flatten().cloned().collect()
    }

    #[test]
    fn parses_scc_popon_rollup_colors_extended_chars_and_backspace() {
        // Pop-on: load "HELLO WORLD" in non-displayed memory, EOC displays it at
        // 1s, EDM at 4s closes the cue. Then "AB" + backspace (drops B) + special
        // 0x37 (?) + CR + "OK" displayed at 4s and erased at 7s.
        let rcl = scc_hex_word(0x14, 0x20);
        let eoc = scc_hex_word(0x14, 0x2F);
        let edm = scc_hex_word(0x14, 0x2C);
        let bs = scc_hex_word(0x14, 0x21);
        let cr = scc_hex_word(0x14, 0x2D);
        let special_music = scc_hex_word(0x11, 0x37);
        let scc = scc_document(&[
            (1000, words(&[
                vec![rcl.clone(), rcl.clone()],
                scc_hex_text("HELLO WORLD"),
                vec![eoc.clone()],
            ])),
            (4000, words(&[
                vec![edm.clone(), rcl.clone()],
                scc_hex_text("AB"),
                vec![bs, special_music, cr.clone()],
                scc_hex_text("OK"),
                vec![eoc.clone()],
            ])),
            (7000, vec![edm.clone()]),
        ]);
        let cues = parse_captions(&scc, Some("scc")).unwrap();
        assert_eq!(cues.len(), 2, "{cues:?}");
        assert_eq!(cues[0].start_ms, 1000);
        assert_eq!(cues[0].end_ms, 4000);
        assert_eq!(cues[0].text, "HELLO WORLD");
        assert_eq!(cues[1].start_ms, 4000);
        assert_eq!(cues[1].end_ms, 7000);
        // 0x37 in the CEA-608 special North American set is the music note.
        assert_eq!(cues[1].text, "A♪\nOK");
        // Auto-detect by header.
        let auto = parse_captions(&scc, None).unwrap();
        assert_eq!(auto, cues);

        // Mid-row color (yellow 0x25) + background attribute + extended chars:
        // 0x12 0x20 = ? (Spanish/French), 0x13 0x34 = ? (Portuguese/German).
        let yellow = scc_hex_word(0x11, 0x25);
        let blue_bg = scc_hex_word(0x10, 0x22);
        let ext_spanish = scc_hex_word(0x12, 0x20);
        let ext_german = scc_hex_word(0x13, 0x34);
        let styled = scc_document(&[
            (1000, words(&[
                vec![rcl.clone(), yellow, blue_bg],
                vec![ext_spanish, ext_german],
                scc_hex_text(" HI"),
                vec![eoc.clone()],
            ])),
            (3000, vec![edm.clone()]),
        ]);
        let styled_cues = parse_captions(&styled, Some("scc")).unwrap();
        assert_eq!(styled_cues.len(), 1);
        // 0x12 0x20 = Á (Spanish/French), 0x13 0x34 = ß (Portuguese/German/Danish).
        assert_eq!(styled_cues[0].text, "Áß HI");
        assert_eq!(
            styled_cues[0].style.as_deref(),
            Some("color:#ffff00;background-color:#0000ff")
        );

        // Roll-up/direct mode: RDC + text + CR + second line + EDM -> one cue
        // with both lines.
        let rdc = scc_hex_word(0x14, 0x29);
        let rollup = scc_document(&[
            (1000, words(&[
                vec![rdc],
                scc_hex_text("LINE1"),
                vec![cr],
                scc_hex_text("LINE2"),
            ])),
            (4000, vec![edm.clone()]),
        ]);
        let roll_cues = parse_captions(&rollup, Some("scc")).unwrap();
        assert_eq!(roll_cues.len(), 1);
        assert_eq!(roll_cues[0].start_ms, 1000);
        assert_eq!(roll_cues[0].end_ms, 4000);
        assert_eq!(roll_cues[0].text, "LINE1\nLINE2");

        // Errors: invalid timestamps/words or no displayable cues.
        assert!(parse_captions("Scenarist_SCC V1.0\n\nbad\t9420\n", Some("scc")).is_err());
        assert!(parse_captions("Scenarist_SCC V1.0\n\n00:00:01:00\tzzzz\n", Some("scc")).is_err());
        assert!(parse_captions("Scenarist_SCC V1.0\n\n00:00:01:00\t9420\n", Some("scc")).is_err());
        assert_eq!(cea608_basic_char(0x2A), 'á');
        assert_eq!(cea608_basic_char(0x41), 'A');
        assert_eq!(cea608_special_char(0x37), Some('♪'));
    }

    #[test]
    fn scc_export_roundtrips_text_colors_special_and_extended_chars() {
        let mut first = CaptionCue::new(1000, 4000, "HELLO WORLD").unwrap();
        first.style = Some("color:#ffff00;background-color:#0000ff".into());
        let mut second = CaptionCue::new(4000, 7000, "A♪\nÁß Café").unwrap();
        second.style = Some("color:#ff0000".into());
        let cues = vec![first, second];
        let exported = export_scc(&cues);
        assert!(exported.starts_with("Scenarist_SCC V1.0\n\n"));
        assert!(exported.contains("00:00:01:00\t"));
        assert!(exported.contains("00:00:04:00\t"));
        let reparsed = parse_captions(&exported, Some("scc")).unwrap();
        assert_eq!(reparsed.len(), 2, "{reparsed:?}\n{exported}");
        assert_eq!(reparsed[0].start_ms, 1000);
        assert_eq!(reparsed[0].end_ms, 4000);
        assert_eq!(reparsed[0].text, "HELLO WORLD");
        assert_eq!(
            reparsed[0].style.as_deref(),
            Some("color:#ffff00;background-color:#0000ff")
        );
        assert_eq!(reparsed[1].start_ms, 4000);
        assert_eq!(reparsed[1].end_ms, 7000);
        assert_eq!(reparsed[1].text, "A♪\nÁß Café");
        assert_eq!(reparsed[1].style.as_deref(), Some("color:#ff0000"));
        assert_eq!(export_cea608(&cues), exported);
        // WebVTT / SRT exporters keep text and settings.
        let mut vtt_cue = CaptionCue::new(500, 1500, "Export me").unwrap();
        vtt_cue.settings = Some("align:center position:40%".into());
        vtt_cue.speaker = Some("Alice".into());
        vtt_cue.style = Some("position:60%".into());
        let vtt = export_webvtt(&[vtt_cue.clone()]);
        assert!(vtt.starts_with("WEBVTT\n\n"));
        // The sanitized cue `position` overrides the cue-setting position so the
        // exported WebVTT has one authoritative `position:` value.
        assert!(vtt.contains("00:00:00.500 --> 00:00:01.500 align:center position:60%"), "{vtt}");
        assert!(!vtt.contains("position:40%"), "{vtt}");
        assert!(vtt.contains("<v Alice>Export me</v>"));
        assert!(vtt.contains("position:60%"));
        let reparsed_vtt = parse_captions(&vtt, Some("vtt")).unwrap();
        assert_eq!(reparsed_vtt[0].text, "Export me");
        assert_eq!(reparsed_vtt[0].speaker.as_deref(), Some("Alice"));
        let srt = export_srt(&[vtt_cue]);
        assert!(srt.starts_with("1\n00:00:00,500 --> 00:00:01,500\nExport me\n"));
    }

    #[test]
    fn webvtt_style_subset_is_sanitized_and_applied_with_xss_safety() {
        // Dangerous declarations/properties/selectors are dropped; only the
        // allow-listed color/background/text-align/position values survive.
        assert_eq!(
            sanitize_cue_style("color: yellow; background-color: rgba(0,0,0,0.8); text-align: center; position: 50%"),
            Some("color:yellow;background-color:rgba(0,0,0,0.8);text-align:center;position:50%".into())
        );
        assert_eq!(
            sanitize_cue_style("color:red; background: url(javascript:alert(1))"),
            Some("color:red".into())
        );
        assert_eq!(sanitize_cue_style("color: expression(alert(1))"), None);
        assert_eq!(sanitize_cue_style("background: var(--evil)"), None);
        assert_eq!(sanitize_cue_style("position: 200%"), None);
        assert_eq!(sanitize_cue_style("behavior: url(x.htc)"), None);
        assert_eq!(sanitize_cue_style("color: #ABCDEF"), Some("color:#abcdef".into()));
        assert_eq!(
            sanitize_cue_style("color: rgb(255, 0, 0)"),
            Some("color:rgb(255, 0, 0)".into())
        );

        let vtt = "WEBVTT\n\nSTYLE\n::cue { color: yellow; background-color: rgba(0,0,0,0.8); text-align: center; }\n\nSTYLE\n::cue(.warning) { color: #ff0000; background: url(javascript:alert(1)); behavior: url(x.htc); }\n\nSTYLE\n::cue(.pos) { position: 25%; }\n\n00:00:01.000 --> 00:00:03.000\n<c.warning>Danger <script>alert(1)</script>text</c>\n\n00:00:04.000 --> 00:00:05.000\n<c.pos>Positioned</c>\n\n00:00:06.000 --> 00:00:07.000\n<c.pos.warning>Both</c>\n";
        let cues = parse_captions(vtt, Some("vtt")).unwrap();
        assert_eq!(cues.len(), 3);
        assert!(!cues[0].text.contains('<'));
        assert!(!cues[0].text.contains('>'));
        assert_eq!(
            cues[0].style.as_deref(),
            Some("color:#ff0000;background-color:rgba(0,0,0,0.8);text-align:center")
        );
        assert!(!cues[0].style.as_deref().unwrap().contains("url"));
        assert_eq!(
            cues[1].style.as_deref(),
            Some("color:yellow;background-color:rgba(0,0,0,0.8);text-align:center;position:25%")
        );
        assert_eq!(
            cues[2].style.as_deref(),
            Some("color:#ff0000;background-color:rgba(0,0,0,0.8);text-align:center;position:25%")
        );
        for cue in &cues {
            let style = cue.style.as_deref().unwrap_or("");
            for forbidden in ["url(", "javascript", "expression", "var(", "behavior", "<", ">"] {
                assert!(!style.contains(forbidden), "unsafe style {style:?}");
            }
            // Styles are plain text style strings, never injected as HTML by the UI.
            assert!(!cue.text.contains("<script"));
        }
        // JSON round trip preserves the sanitized style and rejects unsafe JSON styles.
        let restored = cues_from_json(&cues_to_json(&cues)).unwrap();
        assert_eq!(restored, cues);
        let bad = json!([{"start_ms": 0, "end_ms": 10, "text": "x", "style": "background:url(javascript:alert(1))"}]);
        assert!(cues_from_json(&bad).is_err());
    }
}
