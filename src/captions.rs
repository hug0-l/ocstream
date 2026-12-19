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

/// One timed caption cue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptionCue {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

impl CaptionCue {
    /// Construct and validate a cue.
    pub fn new(start_ms: u64, end_ms: u64, text: &str) -> Result<Self, String> {
        let cue = Self {
            start_ms,
            end_ms,
            text: text.trim().to_string(),
        };
        cue.validate()?;
        Ok(cue)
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
        Self::new(start_ms, end_ms, &text)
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
            if upper.starts_with("WEBVTT") {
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
        });
        index += 1;
    }
    if cues.is_empty() {
        return Err("no caption cues found".into());
    }
    Ok(cues)
}

fn parse_timed(text: &str, webvtt: bool) -> Result<Vec<CaptionCue>, String> {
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
        let (start_ms, end_ms) = parse_timing_line(lines[timing_index])?;
        if timing_index + 1 >= lines.len() {
            continue;
        }
        let raw_text = lines[timing_index + 1..].join("\n");
        let cleaned = clean_caption_text(&raw_text);
        if cleaned.is_empty() {
            continue;
        }
        cues.push(CaptionCue {
            start_ms,
            end_ms,
            text: cleaned,
        });
    }
    if cues.is_empty() {
        return Err("no caption cues found".into());
    }
    Ok(cues)
}

fn parse_timing_line(line: &str) -> Result<(u64, u64), String> {
    let mut sides = line.splitn(2, "-->");
    let left = sides
        .next()
        .ok_or_else(|| "caption timing line is missing '-->'".to_string())?
        .trim();
    let right = sides
        .next()
        .ok_or_else(|| "caption timing line is missing end time".to_string())?
        .trim();
    let start_ms = parse_timestamp(left)
        .ok_or_else(|| format!("invalid caption start timestamp '{left}'"))?;
    let end_token = right.split_whitespace().next().unwrap_or("");
    let end_ms = parse_timestamp(end_token)
        .ok_or_else(|| format!("invalid caption end timestamp '{end_token}'"))?;
    Ok((start_ms, end_ms))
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
}
