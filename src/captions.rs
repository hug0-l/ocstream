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
        let mut cue = Self::new(start_ms, end_ms, &text)?;
        cue.settings = settings;
        cue.region = region;
        cue.speaker = speaker;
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
        cues.push(cue.with_webvtt_meta(
            if settings.trim().is_empty() {
                None
            } else {
                Some(settings)
            },
            region_id,
            speaker,
        ));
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
/// CEA-608 odd parity, basic character set, special North American characters,
/// backspace, carriage return and Erase Displayed Memory (EDM) cue boundaries.
fn parse_scc(text: &str) -> Result<Vec<CaptionCue>, String> {
    fn flush(current: &mut String, start: &mut Option<u64>, end_ms: u64, cues: &mut Vec<CaptionCue>) {
        let cleaned = current.trim().to_string();
        current.clear();
        if let Some(begin) = start.take() {
            if !cleaned.is_empty() {
                let end = if end_ms > begin { end_ms } else { begin + 1000 };
                if let Ok(cue) = CaptionCue::new(begin, end, &cleaned) {
                    cues.push(cue);
                }
            }
        }
    }
    let mut cues: Vec<CaptionCue> = Vec::new();
    let mut current = String::new();
    let mut start: Option<u64> = None;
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
            // Strip odd parity bits to obtain the two 7-bit CEA-608 bytes.
            let b1 = ((value >> 8) as u8) & 0x7F;
            let b2 = (value as u8) & 0x7F;
            // Control codes (0x14/0x15 channel 1, 0x1C/0x1D channel 2).
            if (b1 == 0x14 || b1 == 0x1C || b1 == 0x15 || b1 == 0x1D)
                && (0x20..=0x2F).contains(&b2)
            {
                if b1 == 0x14 || b1 == 0x1C {
                    match b2 {
                        0x21 => {
                            current.pop();
                        }
                        0x2C => flush(&mut current, &mut start, ts, &mut cues),
                        0x2D => {
                            if start.is_some() {
                                current.push('\n');
                            }
                        }
                        _ => {}
                    }
                }
                continue;
            }
            // Special North American characters (0x11/0x19 + 0x30..=0x3F).
            if (b1 == 0x11 || b1 == 0x19) && (0x30..=0x3F).contains(&b2) {
                if let Some(ch) = cea608_special_char(b2) {
                    start.get_or_insert(ts);
                    current.push(ch);
                }
                continue;
            }
            // Mid-row codes, background attributes and PACs carry no text.
            if (0x10..=0x1F).contains(&b1)
                && ((0x20..=0x2F).contains(&b2) || (0x40..=0x7F).contains(&b2))
            {
                continue;
            }
            for byte in [b1, b2] {
                if byte >= 0x20 {
                    let ch = cea608_basic_char(byte);
                    if ch != '\0' {
                        start.get_or_insert(ts);
                        current.push(ch);
                    }
                }
            }
        }
    }
    let tail_end = if last_ts > 0 { last_ts + 3000 } else { 3000 };
    flush(&mut current, &mut start, tail_end, &mut cues);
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

    #[test]
    fn parses_scc_with_basic_cea608_text_special_chars_and_backspace() {
        // "HELLO WORLD" with odd-parity CEA-608 bytes, then EDM (942c) at 00:00:04:00.
        // Second cue: "AB" + backspace (9421 removes B) + special char 0x37 (♪) + CR + "OK".
        let scc = "Scenarist_SCC V1.0\n\n00:00:01:00\t9420 9420 c8c5 4c4c 4f20 574f 524c c400\n00:00:04:00\t942c 9420 c1c2 9421 9137 94ad 4fcb\n00:00:07:00\t942c\n";
        let cues = parse_captions(scc, Some("scc")).unwrap();
        assert_eq!(cues.len(), 2, "{cues:?}");
        assert_eq!(cues[0].start_ms, 1000);
        assert_eq!(cues[0].end_ms, 4000);
        assert_eq!(cues[0].text, "HELLO WORLD");
        assert_eq!(cues[1].start_ms, 4000);
        assert_eq!(cues[1].text, "A♪\nOK");
        // Auto-detect by header.
        let auto = parse_captions(scc, None).unwrap();
        assert_eq!(auto, cues);
        // Errors: invalid timestamps/words.
        assert!(parse_captions("Scenarist_SCC V1.0\n\nbad\t9420\n", Some("scc")).is_err());
        assert!(parse_captions("Scenarist_SCC V1.0\n\n00:00:01:00\tzzzz\n", Some("scc")).is_err());
        assert!(parse_captions("Scenarist_SCC V1.0\n\n00:00:01:00\t9420\n", Some("scc")).is_err());
        assert_eq!(cea608_basic_char(0x2A), 'á');
        assert_eq!(cea608_basic_char(0x41), 'A');
        assert_eq!(cea608_special_char(0x37), Some('♪'));
    }
}
