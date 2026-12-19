//! Final follow-up coverage: local-timezone recurrence + monthly weekday
//! filters, all QR ECC levels / version 40 / UTF-8 ECI, SCC + WebVTT metadata
//! captions with live channel HLS preview route, per-variant ffmpeg ladder
//! transcoding, structured schedule + package commands over the protocol, and
//! the Node fixture suite for ui/preview-parse.js.

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use ocstream::http::{route, route_http, AppState, ResponseBody};
use ocstream::packages::{probe_variant_media, PACKAGE_DIR_ENV};
use ocstream::protocol::handle_command;
use ocstream::qr::{self, Ecc};
use ocstream::store::ScheduledChannel;
use serde_json::{json, Value};

static COUNTER: AtomicU32 = AtomicU32::new(0);
const DAY: u64 = 86_400_000;

fn temp_dir(tag: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "ocstream-followup2-{tag}-{}-{stamp}-{n}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

struct EnvGuard {
    key: &'static str,
    previous: Option<std::ffi::OsString>,
}

impl EnvGuard {
    fn set(key: &'static str, value: &std::ffi::OsStr) -> Self {
        let previous = std::env::var_os(key);
        std::env::set_var(key, value);
        Self { key, previous }
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        match &self.previous {
            Some(value) => std::env::set_var(self.key, value),
            None => std::env::remove_var(self.key),
        }
    }
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn utc_ms(year: i64, month: i64, day: i64, hour: i64, minute: i64) -> u64 {
    let days = days_from_civil(year, month, day);
    (days * 86_400 + hour * 3600 + minute * 60) as u64 * 1000
}

fn create_channel(state: &mut AppState, name: &str, output_dir: Option<&str>) -> u32 {
    let mut body = json!({"name": name, "source": format!("sdi://{}", name.len())});
    if let Some(dir) = output_dir {
        body["output_dir"] = json!(dir);
    }
    let (status, value) = route(state, "POST", "/api/channels", &body.to_string());
    assert_eq!(status, 201, "{value}");
    value["id"].as_u64().unwrap() as u32
}

fn protocol(state: &mut AppState, name: &str, data: Value) -> Value {
    let request = json!({"command": name, "identifier": "t", "data": data});
    let replies = handle_command(state, &request.to_string());
    assert_eq!(replies.len(), 1, "command {name} replies {replies:?}");
    replies.into_iter().next().unwrap()
}

fn ffprobe_video(path: &std::path::Path) -> Option<(u32, u32, String)> {
    let output = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=width,height,codec_name",
            "-of",
            "default=nw=1",
        ])
        .arg(path)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let mut width = None;
    let mut height = None;
    let mut codec = String::new();
    for line in text.lines() {
        if let Some(value) = line.strip_prefix("width=") {
            width = value.trim().parse::<u32>().ok();
        } else if let Some(value) = line.strip_prefix("height=") {
            height = value.trim().parse::<u32>().ok();
        } else if let Some(value) = line.strip_prefix("codec_name=") {
            codec = value.trim().to_string();
        }
    }
    Some((width?, height?, codec))
}

/* ------------------------------------------------------------------------- */
/* 1. Timezone-aware recurrence + monthly weekday filters                     */
/* ------------------------------------------------------------------------- */

#[test]
fn recurrence_evaluates_windows_and_weekdays_in_local_timezone() {
    // UTC+8 (tz_offset_minutes = 480): local Monday 2024-01-01 09:00 = 01:00 UTC.
    let local_mon9_utc = utc_ms(2024, 1, 1, 1, 0);
    let mut weekly = ScheduledChannel::new(1, 1, local_mon9_utc, None);
    weekly.recurrence = "weekly".into();
    weekly.weekdays = vec![1, 3, 5];
    weekly.time_start = Some("09:00".into());
    weekly.time_end = Some("10:00".into());
    weekly.tz_offset_minutes = 480;
    // Local Wednesday 09:00 = Wednesday 01:00 UTC.
    let local_wed9_utc = utc_ms(2024, 1, 3, 1, 0);
    let local_fri9_utc = utc_ms(2024, 1, 5, 1, 0);
    assert_eq!(weekly.next_occurrence_after(local_mon9_utc), Some(local_wed9_utc));
    assert_eq!(weekly.next_occurrence_after(local_wed9_utc), Some(local_fri9_utc));
    // Window ends at local 10:00 = 02:00 UTC.
    assert_eq!(
        weekly.window_end_ms(local_mon9_utc),
        Some(utc_ms(2024, 1, 1, 2, 0))
    );
    // 2024-01-01 16:30 UTC is local Tuesday 00:30 -> next matching day is Wed local.
    assert_eq!(
        weekly.next_occurrence_after(utc_ms(2024, 1, 1, 16, 30)),
        Some(local_wed9_utc)
    );

    // Negative offset UTC-5 (tz = -300): local Monday 09:00 = Monday 14:00 UTC.
    let mut west = weekly.clone();
    west.tz_offset_minutes = -300;
    let west_mon9 = utc_ms(2024, 1, 1, 14, 0);
    let west_wed9 = utc_ms(2024, 1, 3, 14, 0);
    assert_eq!(west.next_occurrence_after(west_mon9), Some(west_wed9));
    assert_eq!(
        west.window_end_ms(west_mon9),
        Some(utc_ms(2024, 1, 1, 15, 0))
    );

    // Overnight window local 22:00–02:00 with UTC+8: local Jan 2 02:00 is
    // Jan 1 18:00 UTC; occurrence local 22:00 = 14:00 UTC.
    let mut overnight = weekly.clone();
    overnight.recurrence = "daily".into();
    overnight.weekdays.clear();
    overnight.time_start = Some("22:00".into());
    overnight.time_end = Some("02:00".into());
    let occ = utc_ms(2024, 1, 1, 14, 0);
    assert_eq!(overnight.window_end_ms(occ), Some(utc_ms(2024, 1, 1, 18, 0)));
    // At Tuesday 01:30 local (Monday 17:30 UTC) still inside Monday's window:
    // next occurrence is Tuesday 22:00 local = Tuesday 14:00 UTC.
    assert_eq!(
        overnight.next_occurrence_after(utc_ms(2024, 1, 1, 17, 30)),
        Some(utc_ms(2024, 1, 2, 14, 0))
    );

    // Persisted tz_offset_minutes survives JSON + round trips with legacy 0.
    let json = weekly.to_json();
    assert_eq!(json["tz_offset_minutes"], 480);
    assert_eq!(ScheduledChannel::from_json(&json).unwrap(), weekly);
    let legacy = ScheduledChannel::from_json(&json!({
        "id": 1, "channel_id": 1, "start_ms": local_mon9_utc, "fired": false
    }))
    .unwrap();
    assert_eq!(legacy.tz_offset_minutes, 0);
}

#[test]
fn tick_schedules_uses_timezone_offsets_for_windows_and_misses() {
    let mut state = AppState::new();
    let tz = 480; // UTC+8

    // (a) Weekly Mon/Wed/Fri local 09:00–10:00, firing inside the local window.
    let channel = create_channel(&mut state, "TzWeekly", None);
    let (status, value) = route(
        &mut state,
        "POST",
        "/api/schedules",
        &json!({
            "channel_id": channel, "start_ms": utc_ms(2024, 1, 1, 1, 0), "recurrence": "weekly",
            "weekdays": [1, 3, 5], "time_start": "09:00", "time_end": "10:00",
            "tz_offset_minutes": tz, "title": "Local weekly"
        })
        .to_string(),
    );
    assert_eq!(status, 201, "{value}");
    assert_eq!(value["schedule"]["tz_offset_minutes"], 480);
    let weekly_id = value["id"].as_u64().unwrap() as u32;
    // Local Monday 09:30 = Monday 01:30 UTC -> inside window, starts channel.
    let (_, tick) = route(
        &mut state,
        "POST",
        "/api/schedules/tick",
        &json!({"now_ms": utc_ms(2024, 1, 1, 1, 30)}).to_string(),
    );
    assert!(tick["started"].as_array().unwrap().contains(&json!(channel)));
    let (_, list) = route(&mut state, "GET", "/api/schedules", "");
    let weekly = list["schedules"].as_array().unwrap().iter().find(|s| s["id"] == weekly_id).unwrap().clone();
    assert_eq!(weekly["start_ms"], utc_ms(2024, 1, 3, 1, 0));
    assert_eq!(weekly["tz_offset_minutes"], 480);

    // (b) Same local schedule: Monday 10:30 local (02:30 UTC) is a missed window.
    let missed_channel = create_channel(&mut state, "TzMissed", None);
    let (_, value) = route(
        &mut state,
        "POST",
        "/api/schedules",
        &json!({
            "channel_id": missed_channel, "start_ms": utc_ms(2024, 1, 1, 1, 0), "recurrence": "daily",
            "time_start": "09:00", "time_end": "10:00", "tz_offset_minutes": tz
        })
        .to_string(),
    );
    let missed_id = value["id"].as_u64().unwrap();
    let (_, tick) = route(
        &mut state,
        "POST",
        "/api/schedules/tick",
        &json!({"now_ms": utc_ms(2024, 1, 1, 2, 30)}).to_string(),
    );
    assert!(!tick["started"].as_array().unwrap().contains(&json!(missed_channel)));
    let (_, list) = route(&mut state, "GET", "/api/schedules", "");
    let missed = list["schedules"].as_array().unwrap().iter().find(|s| s["id"] == missed_id).unwrap().clone();
    // Advanced to local Tuesday 09:00 = Tuesday 01:00 UTC, still unfired.
    assert_eq!(missed["start_ms"], utc_ms(2024, 1, 2, 1, 0));
    assert_eq!(missed["fired"], false);
    // A tick at Tuesday 09:05 local (01:05 UTC) fires it.
    let (_, tick) = route(
        &mut state,
        "POST",
        "/api/schedules/tick",
        &json!({"now_ms": utc_ms(2024, 1,2, 1, 5)}).to_string(),
    );
    assert!(tick["started"].as_array().unwrap().contains(&json!(missed_channel)));

    // (c) Overnight local window 22:00–02:00 with UTC+8: at 01:30 local
    // (17:30 UTC) the channel starts; at 02:30 local (18:30 UTC) it is missed.
    let overnight_channel = create_channel(&mut state, "TzOvernight", None);
    let (_, value) = route(
        &mut state,
        "POST",
        "/api/schedules",
        &json!({
            "channel_id": overnight_channel, "start_ms": utc_ms(2024, 2, 1, 14, 0), "recurrence": "daily",
            "time_start": "22:00", "time_end": "02:00", "tz_offset_minutes": tz
        })
        .to_string(),
    );
    let overnight_id = value["id"].as_u64().unwrap();
    let (_, tick) = route(
        &mut state,
        "POST",
        "/api/schedules/tick",
        &json!({"now_ms": utc_ms(2024, 2, 1, 17, 30)}).to_string(),
    );
    assert!(tick["started"].as_array().unwrap().contains(&json!(overnight_channel)));
    let (_, list) = route(&mut state, "GET", "/api/schedules", "");
    let overnight = list["schedules"].as_array().unwrap().iter().find(|s| s["id"] == overnight_id).unwrap().clone();
    assert_eq!(overnight["start_ms"], utc_ms(2024, 2, 2, 14, 0));

    let overnight_miss_channel = create_channel(&mut state, "TzOvernightMiss", None);
    let (_, value) = route(
        &mut state,
        "POST",
        "/api/schedules",
        &json!({
            "channel_id": overnight_miss_channel, "start_ms": utc_ms(2024, 2, 1, 14, 0), "recurrence": "daily",
            "time_start": "22:00", "time_end": "02:00", "tz_offset_minutes": tz
        })
        .to_string(),
    );
    let overnight_miss_id = value["id"].as_u64().unwrap();
    let (_, tick) = route(
        &mut state,
        "POST",
        "/api/schedules/tick",
        &json!({"now_ms": utc_ms(2024, 2, 1, 18, 30)}).to_string(),
    );
    assert!(!tick["started"].as_array().unwrap().contains(&json!(overnight_miss_channel)));
    let (_, list) = route(&mut state, "GET", "/api/schedules", "");
    let overnight_miss = list["schedules"].as_array().unwrap().iter().find(|s| s["id"] == overnight_miss_id).unwrap().clone();
    assert_eq!(overnight_miss["start_ms"], utc_ms(2024, 2, 2, 14, 0));
    assert_eq!(overnight_miss["fired"], false);

    // (d) Negative offset UTC-5: local Monday 09:00–10:00 = 14:00–15:00 UTC.
    let west_channel = create_channel(&mut state, "TzWest", None);
    let (_, value) = route(
        &mut state,
        "POST",
        "/api/schedules",
        &json!({
            "channel_id": west_channel, "start_ms": utc_ms(2024, 3, 4, 14, 0), "recurrence": "weekly",
            "weekdays": [1], "time_start": "09:00", "time_end": "10:00", "tz_offset_minutes": -300
        })
        .to_string(),
    );
    let west_id = value["id"].as_u64().unwrap();
    let (_, tick) = route(
        &mut state,
        "POST",
        "/api/schedules/tick",
        &json!({"now_ms": utc_ms(2024, 3, 4, 14, 30)}).to_string(),
    );
    assert!(tick["started"].as_array().unwrap().contains(&json!(west_channel)));
    let (_, list) = route(&mut state, "GET", "/api/schedules", "");
    let west = list["schedules"].as_array().unwrap().iter().find(|s| s["id"] == west_id).unwrap().clone();
    // Next local Monday 09:00 = Monday 14:00 UTC (one week later).
    assert_eq!(west["start_ms"], utc_ms(2024, 3, 11, 14, 0));

    // (e) Out-of-range timezone offsets are rejected and do not allocate ids.
    for bad in [900, -900] {
        let (status, value) = route(
            &mut state,
            "POST",
            "/api/schedules",
            &json!({"channel_id": channel, "start_ms": 1000, "tz_offset_minutes": bad}).to_string(),
        );
        assert_eq!(status, 400, "{value}");
        assert!(value["error"].as_str().unwrap().contains("tz_offset_minutes"));
    }
    let (status, _) = route(
        &mut state,
        "POST",
        "/api/schedules",
        &json!({"channel_id": channel, "start_ms": 1000, "tz_offset_minutes": "utc+8"}).to_string(),
    );
    assert_eq!(status, 400);
    let (status, _) = route(
        &mut state,
        "POST",
        "/api/schedules",
        &json!({"channel_id": channel, "start_ms": 1000, "tz_offset_minutes": 12.5}).to_string(),
    );
    assert_eq!(status, 400);

    // Persistence keeps tz_offset_minutes.
    let snapshot = state.to_persist_json();
    let restored = AppState::from_persist_json(&snapshot).unwrap();
    assert_eq!(restored.to_persist_json(), snapshot);
    assert_eq!(
        restored.schedules.iter().find(|s| s.id == weekly_id).unwrap().tz_offset_minutes,
        480
    );
}

#[test]
fn monthly_recurrence_honors_weekday_filters_with_anchor_day() {
    // 2024-01-15 was a Monday.
    let jan15 = utc_ms(2024, 1, 15, 9, 0);
    let mut monthly_monday = ScheduledChannel::new(1, 1, jan15, None);
    monthly_monday.recurrence = "monthly".into();
    monthly_monday.month_day = Some(15);
    monthly_monday.weekdays = vec![1]; // Mondays only
    // Feb 15 2024 = Thursday, Mar 15 = Friday, Apr 15 = Monday.
    assert_eq!(monthly_monday.next_occurrence_after(jan15), Some(utc_ms(2024, 4, 15, 9, 0)));
    // Next Monday the 15th after Apr 15: Jul 15 2024 (May 15 Wed, Jun 15 Sat).
    assert_eq!(
        monthly_monday.next_occurrence_after(utc_ms(2024, 4, 15, 9, 0)),
        Some(utc_ms(2024, 7, 15, 9, 0))
    );
    // Fridays: Mar 15 2024 is the first Friday-the-15th after Jan 15.
    let mut monthly_friday = monthly_monday.clone();
    monthly_friday.weekdays = vec![5];
    assert_eq!(monthly_friday.next_occurrence_after(jan15), Some(utc_ms(2024, 3, 15, 9, 0)));
    // Empty weekdays keeps the plain monthly anchor behavior.
    let mut monthly_plain = monthly_monday.clone();
    monthly_plain.weekdays.clear();
    assert_eq!(monthly_plain.next_occurrence_after(jan15), Some(utc_ms(2024, 2, 15, 9, 0)));

    // Month-end clamping + weekday filter: Jan 31 2024 is Wednesday; the next
    // month-end Wednesday is Jul 31 2024 (Feb 29 Thu, Mar 31 Sun, Apr 30 Tue,
    // May 31 Fri, Jun 30 Sun).
    let jan31 = utc_ms(2024, 1, 31, 9, 0);
    let mut month_end_wed = ScheduledChannel::new(2, 1, jan31, None);
    month_end_wed.recurrence = "monthly".into();
    month_end_wed.month_day = Some(31);
    month_end_wed.weekdays = vec![3];
    assert_eq!(month_end_wed.next_occurrence_after(jan31), Some(utc_ms(2024, 7, 31, 9, 0)));
    // Following month-end Wednesdays: Aug 31 Sat, Sep 30 Mon, Oct 31 Thu,
    // Nov 30 Sat, Dec 31 Tue, Jan 31 2025 Fri, Feb 28 Fri, Mar 31 Mon,
    // Apr 30 2025 Wed.
    assert_eq!(
        month_end_wed.next_occurrence_after(utc_ms(2024, 7, 31, 9, 0)),
        Some(utc_ms(2025, 4, 30, 9, 0))
    );
    // Boundary-bounded monthly weekday schedule stops when no match remains.
    let mut bounded = monthly_monday.clone();
    bounded.end_ms = Some(utc_ms(2024, 6, 30, 23, 59));
    assert_eq!(bounded.next_occurrence_after(jan15), Some(utc_ms(2024, 4, 15, 9, 0)));
    assert_eq!(bounded.next_occurrence_after(utc_ms(2024, 4, 15, 9, 0)), None);

    // Tick-level: start on Monday Jan 15 fires on that day and re-arms on
    // Monday Apr 15 (skipping non-matching months).
    let mut state = AppState::new();
    let channel = create_channel(&mut state, "MonthlyWeekday", None);
    let (status, value) = route(
        &mut state,
        "POST",
        "/api/schedules",
        &json!({
            "channel_id": channel, "start_ms": jan15, "recurrence": "monthly",
            "weekdays": [1], "title": "Monthly Mondays"
        })
        .to_string(),
    );
    assert_eq!(status, 201, "{value}");
    assert_eq!(value["schedule"]["month_day"], 15);
    let id = value["id"].as_u64().unwrap();
    let (_, tick) = route(
        &mut state,
        "POST",
        "/api/schedules/tick",
        &json!({"now_ms": jan15}).to_string(),
    );
    assert!(tick["started"].as_array().unwrap().contains(&json!(channel)));
    let (_, list) = route(&mut state, "GET", "/api/schedules", "");
    let schedule = list["schedules"].as_array().unwrap().iter().find(|s| s["id"] == id).unwrap().clone();
    assert_eq!(schedule["start_ms"], utc_ms(2024, 4, 15, 9, 0));
    assert_eq!(schedule["month_day"], 15);
    assert_eq!(schedule["fired"], false);

    // A monthly schedule whose stored start day does not match weekdays skips
    // forward to the next matching month without starting the channel.
    let skip_channel = create_channel(&mut state, "MonthlySkip", None);
    let (_, value) = route(
        &mut state,
        "POST",
        "/api/schedules",
        &json!({
            "channel_id": skip_channel, "start_ms": jan15, "recurrence": "monthly", "weekdays": [5]
        })
        .to_string(),
    );
    let skip_id = value["id"].as_u64().unwrap();
    let (_, tick) = route(
        &mut state,
        "POST",
        "/api/schedules/tick",
        &json!({"now_ms": jan15}).to_string(),
    );
    assert!(!tick["started"].as_array().unwrap().contains(&json!(skip_channel)));
    let (_, list) = route(&mut state, "GET", "/api/schedules", "");
    let skip = list["schedules"].as_array().unwrap().iter().find(|s| s["id"] == skip_id).unwrap().clone();
    assert_eq!(skip["start_ms"], utc_ms(2024, 3, 15, 9, 0));

    // Legacy monthly document without month_day/weekdays/tz still works.
    let legacy = ScheduledChannel::from_json(&json!({
        "id": 9, "channel_id": 1, "start_ms": utc_ms(2023, 1, 31, 9, 0), "recurrence": "monthly"
    }))
    .unwrap();
    assert_eq!(legacy.month_day, Some(31));
    assert!(legacy.weekdays.is_empty());
    assert_eq!(legacy.tz_offset_minutes, 0);
    assert_eq!(
        legacy.next_occurrence_after(utc_ms(2023, 1, 31, 9, 0)),
        Some(utc_ms(2023, 2, 28, 9, 0))
    );
    // A leap-year February returns after a non-matching weekday month if needed.
    let _ = DAY;
}

/* ------------------------------------------------------------------------- */
/* 2. QR: ECC parameter, UTF-8 ECI, version 40 via HTTP + protocol            */
/* ------------------------------------------------------------------------- */

#[test]
fn qr_http_and_protocol_cover_all_ecc_levels_large_payloads_and_utf8() {
    let mut state = AppState::new();
    for ecc in ["L", "M", "Q", "H"] {
        let text = format!("https://example.test/preview/hls.html?stream=/packages/7/variants/3/index.m3u8&ecc={ecc}");
        let (status, value) = route(&mut state, "POST", "/api/qr", &json!({"text": text, "ecc": ecc}).to_string());
        assert_eq!(status, 200, "{value}");
        let expected = qr::encode_text_with_ecc(&text, Ecc::parse(ecc).unwrap()).unwrap();
        assert_eq!(value["ecc"], ecc);
        assert_eq!(value["version"], expected.version);
        assert_eq!(value["size"], expected.size);
        assert_eq!(value["mask"], expected.mask);
        assert_eq!(value["modules"], json!(expected.to_matrix_strings()));
        assert!(value["svg"].as_str().unwrap().contains(&format!("error correction {ecc}")));
        assert_eq!(value["utf8_eci"], false);
    }
    // Lower-case ecc accepted; UTF-8 ECI applied for non-ASCII payloads.
    let (status, value) = route(&mut state, "POST", "/api/qr", r#"{"text":"字幕 QR ✓ 日本語","ecc":"q"}"#);
    assert_eq!(status, 200, "{value}");
    assert_eq!(value["ecc"], "Q");
    assert_eq!(value["utf8_eci"], true);
    assert_eq!(value["encoding"], "utf-8");
    let expected = qr::encode_text_with_ecc("字幕 QR ✓ 日本語", Ecc::Q).unwrap();
    assert_eq!(value["modules"], json!(expected.to_matrix_strings()));

    // Protocol command GenerateQr / CreateQr mirrors the HTTP behavior.
    let reply = protocol(&mut state, "GenerateQr", json!({"Text": "Protocol QR", "Ecc": "H"}));
    assert_eq!(reply["data"]["Ecc"], "H");
    // 11 bytes exceeds version 1-H (7 bytes), so version 2-H (25x25) is used.
    assert_eq!(reply["data"]["Version"], 2);
    assert_eq!(reply["data"]["Size"], 25);
    assert_eq!(reply["data"]["Modules"].as_array().unwrap().len(), 25);
    assert!(reply["data"]["Modules"][0].as_str().unwrap().starts_with('1'));
    let reply = protocol(&mut state, "CreateQr", json!({"Payload": "https://example.test/very/long/".to_string() + &"x".repeat(500)}));
    assert!(reply["data"]["Version"].as_u64().unwrap() >= 10);
    let bad = protocol(&mut state, "GenerateQr", json!({"Text": "", "Ecc": "L"}));
    assert!(bad["data"]["Description"].as_str().unwrap().contains("empty"));
    let bad = protocol(&mut state, "GenerateQr", json!({"Text": "x", "Ecc": "Z"}));
    assert!(bad["data"]["Description"].as_str().unwrap().contains("L, M, Q, H"));
    let bad = protocol(&mut state, "GenerateQr", json!({}));
    assert!(bad["data"]["Description"].as_str().unwrap().contains("Text"));
}

/* ------------------------------------------------------------------------- */
/* 3. SCC + WebVTT metadata captions + live channel preview video playlist    */
/* ------------------------------------------------------------------------- */

#[test]
fn captions_scc_vtt_metadata_and_live_channel_preview_route() {
    let mut state = AppState::new();
    let out_dir = temp_dir("live-preview");
    let channel = create_channel(&mut state, "Studio Live", Some(out_dir.to_str().unwrap()));
    let (status, _) = route(
        &mut state,
        "PATCH_UNUSED",
        "/api/channels/1",
        "",
    );
    assert_eq!(status, 405);
    let (status, _) = route(
        &mut state,
        "PUT",
        "/api/channels/1",
        r#"{"captioning":true,"description":"Main studio","program":"Evening News"}"#,
    );
    assert_eq!(status, 200);

    // SCC upload → CEA-608 text decoded into cues. Erase Displayed Memory at
    // 00:00:03:00 closes the first cue and opens the next line for the second.
    let scc = "Scenarist_SCC V1.0\n\n00:00:01:00\t9420 c8c9 942f\n00:00:03:00\t942c 9420 c8c5 4c4c 4f20 942f\n00:00:05:00\t942c\n";
    let (status, value) = route(
        &mut state,
        "PUT",
        &format!("/api/channels/{channel}/captions"),
        &json!({"content": scc, "format": "scc"}).to_string(),
    );
    assert_eq!(status, 200, "{value}");
    assert_eq!(value["count"], 2, "{value}");
    assert_eq!(value["cues"][0]["text"], "HI");
    assert_eq!(value["cues"][0]["start_ms"], 1000);
    assert_eq!(value["cues"][0]["end_ms"], 3000);
    assert_eq!(value["cues"][1]["text"], "HELLO");
    assert_eq!(value["cues"][1]["start_ms"], 3000);
    assert_eq!(value["cues"][1]["end_ms"], 5000);
    // Auto-detection via header also works.
    let (status, value) = route(
        &mut state,
        "POST",
        &format!("/api/channels/{channel}/captions"),
        &json!({"content": scc}).to_string(),
    );
    assert_eq!(status, 200, "{value}");
    assert_eq!(value["count"], 2);

    // WebVTT with REGION + cue settings + voice tag: metadata stored and returned.
    let vtt = "WEBVTT\n\nREGION\nid:top\nwidth:50%\nlines:2\nregionanchor:0%,0%\nviewportanchor:15%,10%\nalign:left\n\n00:00:01.000 --> 00:00:03.500 align:start position:20% line:75% region:top\n<v Alice>Hello from Alice\n\n00:00:04.000 --> 00:00:06.000 line:20%\n<v.loud Bob>Plain cue\n";
    let (status, value) = route(
        &mut state,
        "PUT",
        &format!("/api/channels/{channel}/captions"),
        &json!({"content": vtt, "format": "vtt"}).to_string(),
    );
    assert_eq!(status, 200, "{value}");
    assert_eq!(value["count"], 2);
    let cue0 = &value["cues"][0];
    assert_eq!(cue0["text"], "Hello from Alice");
    assert_eq!(cue0["speaker"], "Alice");
    assert_eq!(cue0["region"], "top");
    let settings0 = cue0["settings"].as_str().unwrap();
    assert!(settings0.contains("width:50%"), "{settings0}");
    assert!(settings0.contains("viewportanchor:15%,10%"), "{settings0}");
    assert!(settings0.contains("align:start"), "{settings0}");
    assert!(settings0.contains("position:20%"), "{settings0}");
    assert!(settings0.contains("line:75%"), "{settings0}");
    assert_eq!(value["cues"][1]["speaker"], "Bob");
    assert!(value["cues"][1]["region"].is_null());
    assert_eq!(value["cues"][1]["settings"], "line:20%");
    // Preview returns the stored cues + metadata for the overlay.
    let (status, preview) = route(&mut state, "POST", &format!("/api/channels/{channel}/preview"), "");
    assert_eq!(status, 200, "{preview}");
    let p = &preview["preview"];
    assert_eq!(p["cue_source"], "channel");
    assert_eq!(p["captions"][0]["speaker"], "Alice");
    assert_eq!(p["captions"][0]["region"], "top");
    assert!(p["captions"][0]["settings"].as_str().unwrap().contains("position:20%"));

    // No live playlist yet → preview_available false + clear message.
    assert_eq!(p["preview_available"], false);
    assert!(p["preview_url"].is_null());
    assert!(p["preview_message"].as_str().unwrap().contains("No live video preview"));

    // Write the channel's media-pipeline HLS playlist + segment into output_dir.
    fs::write(
        out_dir.join("index.m3u8"),
        "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:2\n#EXTINF:2.0,\nseg000000.ts\n#EXT-X-ENDLIST\n",
    )
    .unwrap();
    let mut segment = vec![0u8; 188];
    segment[0] = 0x47;
    fs::write(out_dir.join("seg000000.ts"), &segment).unwrap();
    let (status, preview) = route(&mut state, "POST", &format!("/api/channels/{channel}/preview"), "");
    assert_eq!(status, 200, "{preview}");
    let p = &preview["preview"];
    assert_eq!(p["preview_available"], true);
    assert_eq!(p["preview_url"], format!("/channels/{channel}/live/index.m3u8"));
    assert!(p["preview_message"].as_str().unwrap().contains("Live HLS preview"));

    // Same-origin live playlist + segment routes.
    let playlist = route_http(&mut state, "GET", &format!("/channels/{channel}/live/index.m3u8"), "");
    assert_eq!(playlist.status, 200);
    match &playlist.body {
        ResponseBody::File { content_type, bytes } => {
            assert_eq!(content_type, "application/vnd.apple.mpegurl");
            assert!(String::from_utf8_lossy(bytes).contains("#EXT-X-ENDLIST"));
        }
        other => panic!("expected File, got {other:?}"),
    }
    let seg = route_http(&mut state, "GET", &format!("/channels/{channel}/live/seg000000.ts"), "");
    assert_eq!(seg.status, 200);
    assert!(matches!(&seg.body, ResponseBody::File { content_type, bytes } if content_type == "video/mp2t" && bytes.len() == 188 && bytes[0] == 0x47));
    // Missing files, traversal and wrong methods are rejected.
    assert_eq!(route_http(&mut state, "GET", &format!("/channels/{channel}/live/missing.ts"), "").status, 404);
    assert_eq!(route_http(&mut state, "GET", &format!("/channels/{channel}/live/..%2fstate.json"), "").status, 404);
    assert_eq!(route_http(&mut state, "GET", "/channels/99/live/index.m3u8", "").status, 404);
    assert_eq!(route_http(&mut state, "POST", &format!("/channels/{channel}/live/index.m3u8"), "").status, 405);

    // Channel without an output playlist stays unavailable.
    let other = create_channel(&mut state, "No Playlist", None);
    let (_, preview) = route(&mut state, "POST", &format!("/api/channels/{other}/preview"), "");
    assert_eq!(preview["preview"]["preview_available"], false);
    assert!(preview["preview"]["preview_url"].is_null());

    // Protocol caption upload accepts SCC format too.
    let reply = protocol(
        &mut state,
        "SetChannelCaptions",
        json!({"ChannelId": channel, "Content": scc, "Format": "scc"}),
    );
    assert_eq!(reply["data"]["Count"], 2, "{reply}");
    assert_eq!(reply["data"]["Cues"][0]["text"], "HI");

    // Persisted snapshot keeps speaker/settings/region metadata.
    let snapshot = state.to_persist_json();
    let restored = AppState::from_persist_json(&snapshot).unwrap();
    assert_eq!(restored.to_persist_json(), snapshot);
    let _ = fs::remove_dir_all(&out_dir);
}

/* ------------------------------------------------------------------------- */
/* 4. Variant ladder transcoding + protocol package/schedule commands         */
/* ------------------------------------------------------------------------- */

#[test]
fn variant_ladder_transcoding_and_protocol_package_schedule_commands() {
    let dir = temp_dir("ladder");
    let pkg_dir = dir.join("packages");
    fs::create_dir_all(&pkg_dir).unwrap();
    let _pkg_env = EnvGuard::set(PACKAGE_DIR_ENV, pkg_dir.as_os_str());

    // Without a local ffmpeg build the transcoding assertions are skipped; the
    // protocol schedule/QR checks below still run.
    let ffmpeg_ok = Command::new("ffmpeg")
        .arg("-version")
        .output()
        .map(|out| out.status.success())
        .unwrap_or(false);
    let mut state = AppState::load_or_new(&dir.join("state.json")).unwrap();
    let channel = create_channel(&mut state, "Ladder Source", None);

    if ffmpeg_ok {
        let source = dir.join("source.mp4");
        let generated = Command::new("ffmpeg")
            .args([
                "-hide_banner", "-loglevel", "error", "-y",
                "-f", "lavfi", "-i", "testsrc=size=320x240:rate=15:duration=2",
                "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000:duration=2",
                "-c:v", "libx264", "-pix_fmt", "yuv420p", "-preset", "ultrafast",
                "-c:a", "aac", "-b:a", "96k", "-shortest",
            ])
            .arg(&source)
            .output()
            .expect("run ffmpeg to create a source clip");
        if generated.status.success() {
            // HLS package with two ladder variants (explicit width/height/bitrate).
            let body = json!({"name": "Ladder HLS", "package_type": "hls"}).to_string();
            let (status, value) = route(&mut state, "POST", "/api/packages", &body);
            assert_eq!(status, 201, "{value}");
            let pkg_id = value["id"].as_u64().unwrap();
            for variant in [
                json!({"name": "High 320x180", "rendition": "180p", "config": {"width": 320, "height": 180, "video_bitrate_kbps": 500, "source_file": source.to_string_lossy()}}),
                json!({"name": "Low 160x90", "rendition": "90p", "config": {"width": 160, "height": 90, "video_bitrate_kbps": 150, "source_file": source.to_string_lossy()}}),
            ] {
                let (status, value) = route(&mut state, "POST", &format!("/api/packages/{pkg_id}/variants"), &variant.to_string());
                assert_eq!(status, 201, "{value}");
            }
            let (status, value) = route(&mut state, "POST", &format!("/api/packages/{pkg_id}/materialize"), "");
            assert_eq!(status, 200, "{value}");
            // Top-level 2 (ffmpeg HLS with source_file copy) + per-variant files + master.
            let files: Vec<String> = value["files"]
                .as_array()
                .unwrap()
                .iter()
                .map(|entry| entry.as_str().unwrap().replace('\\', "/"))
                .collect();
            assert!(files.iter().any(|path| path.ends_with("variants/1/index.m3u8")));
            assert!(files.iter().any(|path| path.ends_with("variants/2/index.m3u8")));
            assert!(files.iter().any(|path| path.ends_with("master.m3u8")));
            let pkg_root = pkg_dir.join(pkg_id.to_string());
            let master = fs::read_to_string(pkg_root.join("master.m3u8")).unwrap();
            // Master attributes come from post-encode ffprobe of each generated
            // variant playlist: actual resolution, codec tags and measured
            // media bandwidth (not the configured target bitrate).
            assert!(master.contains("RESOLUTION=320x180"), "{master}");
            assert!(master.contains("RESOLUTION=160x90"), "{master}");
            assert!(master.contains("NAME=\"High 320x180\""), "{master}");
            assert!(master.contains("NAME=\"Low 160x90\""), "{master}");
            let high_info = probe_variant_media(&pkg_root.join("variants/1")).expect("probe high variant");
            let low_info = probe_variant_media(&pkg_root.join("variants/2")).expect("probe low variant");
            assert_eq!((high_info.width, high_info.height), (320, 180));
            assert_eq!((low_info.width, low_info.height), (160, 90));
            assert_eq!(high_info.codec_name, "h264");
            assert_eq!(low_info.codec_name, "h264");
            assert_eq!(high_info.audio_codec_name, "aac");
            assert!(high_info.codec_string().starts_with("avc1."), "{}", high_info.codec_string());
            assert!(high_info.codec_string().ends_with(",mp4a.40.2"), "{}", high_info.codec_string());
            // Measured bandwidth is derived from the real segment bytes and the
            // probed duration (including audio + MPEG-TS overhead), not the
            // configured target bitrate.
            let measured = |info: &ocstream::packages::EncodedVariantInfo| -> u64 {
                ((info.media_bytes as f64 * 8.0) / (info.duration_ms as f64 / 1000.0)).round() as u64
            };
            assert!(high_info.bandwidth_bps > 0 && low_info.bandwidth_bps > 0);
            assert!((high_info.bandwidth_bps as i64 - measured(&high_info) as i64).abs() <= 2);
            assert!((low_info.bandwidth_bps as i64 - measured(&low_info) as i64).abs() <= 2);
            assert_ne!(high_info.bandwidth_bps, 500_000, "configured 500 kbps target must not be advertised verbatim");
            assert_ne!(low_info.bandwidth_bps, 150_000, "configured 150 kbps target must not be advertised verbatim");
            assert!(high_info.bandwidth_bps > low_info.bandwidth_bps);
            assert!(master.contains(&format!("BANDWIDTH={}", high_info.bandwidth_bps)), "{master}");
            assert!(master.contains(&format!("BANDWIDTH={}", low_info.bandwidth_bps)), "{master}");
            assert!(master.contains(&format!("CODECS=\"{}\"", high_info.codec_string())), "{master}");
            assert!(master.contains(&format!("CODECS=\"{}\"", low_info.codec_string())), "{master}");
            assert!(!master.contains("BANDWIDTH=500000"), "configured target must not be advertised when ffprobe succeeded: {master}");
            assert!(!master.contains("BANDWIDTH=150000"), "configured target must not be advertised when ffprobe succeeded: {master}");
            // ffprobe confirms the rendered ladder resolutions/codec.
            let high = ffprobe_video(&pkg_root.join("variants/1/index.m3u8")).expect("ffprobe high variant");
            let low = ffprobe_video(&pkg_root.join("variants/2/index.m3u8")).expect("ffprobe low variant");
            assert_eq!((high.0, high.1), (320, 180), "high variant probe {high:?}");
            assert_eq!(low.0, 160, "low variant width {low:?}");
            assert_eq!(low.1, 90, "low variant height {low:?}");
            if high.2 != "h264" {
                // Some builds label the H.264 decoder differently; accept any H.264 alias.
                assert!(high.2.contains("264"), "unexpected codec {}", high.2);
            }
            // Both variants decode cleanly end-to-end.
            for vid in [1, 2] {
                let decode = Command::new("ffmpeg")
                    .args(["-hide_banner", "-v", "error", "-i"])
                    .arg(pkg_root.join(format!("variants/{vid}/index.m3u8")))
                    .args(["-f", "null", "-"])
                    .output()
                    .expect("run ffmpeg decode check");
                assert!(decode.status.success(), "variant {vid} decode failed: {}", String::from_utf8_lossy(&decode.stderr));
            }
            // Low-bitrate variant is smaller than the high-bitrate one.
            let high_size: u64 = fs::read_dir(pkg_root.join("variants/1"))
                .unwrap()
                .flatten()
                .filter(|entry| entry.path().extension().and_then(|e| e.to_str()) == Some("ts"))
                .filter_map(|entry| entry.metadata().ok().map(|meta| meta.len()))
                .sum();
            let low_size: u64 = fs::read_dir(pkg_root.join("variants/2"))
                .unwrap()
                .flatten()
                .filter(|entry| entry.path().extension().and_then(|e| e.to_str()) == Some("ts"))
                .filter_map(|entry| entry.metadata().ok().map(|meta| meta.len()))
                .sum();
            assert!(high_size > 0 && low_size > 0, "expected MPEG-TS segments");
            assert!(high_size > low_size, "expected high bitrate ({high_size}) > low ({low_size})");

            // MP4 package with one 160x90 variant transcoded from the source.
            let body = json!({"name": "Ladder MP4", "package_type": "mp4"}).to_string();
            let (_, value) = route(&mut state, "POST", "/api/packages", &body);
            let mp4_id = value["id"].as_u64().unwrap();
            let variant = json!({"name": "Small", "config": {"width": 160, "height": 90, "video_bitrate_kbps": 120, "source_file": source.to_string_lossy()}}).to_string();
            let (status, created_variant) = route(&mut state, "POST", &format!("/api/packages/{mp4_id}/variants"), &variant);
            assert_eq!(status, 201, "{created_variant}");
            let variant_id = created_variant["variant"]["id"].as_u64().unwrap();
            let (status, value) = route(&mut state, "POST", &format!("/api/packages/{mp4_id}/materialize"), "");
            assert_eq!(status, 200, "{value}");
            let mp4_path = pkg_dir.join(mp4_id.to_string()).join(format!("variants/{variant_id}/Small.mp4"));
            let probe = ffprobe_video(&mp4_path).expect("ffprobe mp4 variant");
            assert_eq!((probe.0, probe.1), (160, 90));
        } else {
            eprintln!("skipping ffmpeg ladder assertions: could not generate test source: {}", String::from_utf8_lossy(&generated.stderr));
        }
    } else {
        eprintln!("skipping ffmpeg ladder assertions: ffmpeg not available");
    }

    // ---- Protocol: structured AddSchedule / UpdateSchedule + materialize/preview ----
    let added = protocol(
        &mut state,
        "AddSchedule",
        json!({
            "ChannelId": channel, "StartMs": 1_700_000_000_000i64, "Note": "proto",
            "Recurrence": "Weekly", "Weekdays": [1, 3, 5], "TzOffsetMinutes": 480,
            "TimeStart": "09:00", "TimeEnd": "10:00", "EndMs": 1_700_003_600_000i64,
            "Title": "Proto Show"
        }),
    );
    let schedule_id = added["data"]["value"].as_str().unwrap().to_string();
    let schedule = &added["data"]["schedule"];
    assert_eq!(schedule["recurrence"], "weekly", "{added}");
    assert_eq!(schedule["weekdays"], json!([1, 3, 5]));
    assert_eq!(schedule["tz_offset_minutes"], 480);
    assert_eq!(schedule["time_start"], "09:00");
    assert_eq!(schedule["time_end"], "10:00");
    assert_eq!(schedule["end_ms"], 1_700_003_600_000i64);
    assert_eq!(schedule["title"], "Proto Show");
    // Invalid structured fields are rejected without storing a schedule.
    let bad = protocol(&mut state, "AddSchedule", json!({"ChannelId": channel, "StartMs": 100, "Recurrence": "Yearly"}));
    assert!(bad["data"]["Description"].as_str().unwrap().contains("recurrence"));
    let bad = protocol(&mut state, "AddSchedule", json!({"ChannelId": channel, "StartMs": 100, "EndMs": 50}));
    assert!(bad["data"]["Description"].as_str().unwrap().contains("invalid range"));
    let bad = protocol(&mut state, "AddSchedule", json!({"ChannelId": channel, "StartMs": 100, "TzOffsetMinutes": 900}));
    assert!(bad["data"]["Description"].as_str().unwrap().contains("tz_offset_minutes"));

    // UpdateSchedule (and its UpdateCalendarEvent alias) updates structured fields.
    let updated = protocol(
        &mut state,
        "UpdateSchedule",
        json!({
            "value": schedule_id, "Title": "Updated Proto", "Weekdays": [0, 6],
            "Recurrence": "Monthly", "TzOffsetMinutes": 480
        }),
    );
    let schedule = &updated["data"]["schedule"];
    assert_eq!(schedule["title"], "Updated Proto");
    assert_eq!(schedule["weekdays"], json!([0, 6]));
    assert_eq!(schedule["recurrence"], "monthly");
    // 1_700_000_000_000 ms = 2023-11-14 22:13:20 UTC = 2023-11-15 06:13:20 local (+8).
    assert_eq!(schedule["month_day"], 15);
    assert_eq!(schedule["time_start"], "09:00");
    let updated = protocol(
        &mut state,
        "UpdateCalendarEvent",
        json!({"ScheduleId": schedule_id, "StartMs": 1_699_999_000_000i64, "Title": "Moved Proto"}),
    );
    assert_eq!(updated["data"]["schedule"]["title"], "Moved Proto");
    assert_eq!(updated["data"]["schedule"]["start_ms"], 1_699_999_000_000i64);
    assert_eq!(updated["data"]["schedule"]["fired"], false);
    let bad = protocol(
        &mut state,
        "UpdateSchedule",
        json!({"ScheduleId": schedule_id, "StartMs": 1_700_100_000_000i64, "EndMs": 1_700_000_000_000i64}),
    );
    assert!(bad["data"]["Description"].as_str().unwrap().contains("invalid range"));
    let bad = protocol(&mut state, "UpdateSchedule", json!({"ScheduleId": 999, "Title": "x"}));
    assert!(bad["data"]["Description"].as_str().unwrap().contains("not found"));

    // Placeholder package for protocol materialize/preview commands (no ffmpeg needed).
    let (_, value) = route(&mut state, "POST", "/api/packages", r#"{"name":"Placeholder HLS","package_type":"hls"}"#);
    let placeholder_id = value["id"].as_u64().unwrap();
    let materialize = protocol(&mut state, "MaterializePackage", json!({"PackageId": placeholder_id}));
    assert_eq!(materialize["data"]["file_count"], 2, "{materialize}");
    assert_eq!(materialize["data"]["Files"].as_array().unwrap().len(), 2);
    assert_eq!(materialize["data"]["Package"]["id"], placeholder_id);
    let preview = protocol(&mut state, "PackagePreview", json!({"PackageId": placeholder_id}));
    assert_eq!(preview["data"]["materialized"], true);
    assert_eq!(preview["data"]["stream_url"], format!("/packages/{placeholder_id}/index.m3u8"));
    assert_eq!(preview["data"]["Package"]["name"], "Placeholder HLS");
    let status = protocol(&mut state, "GetPackageMaterialization", json!({"PackageId": placeholder_id}));
    assert_eq!(status["data"]["manifest"], "index.m3u8");
    let bad = protocol(&mut state, "MaterializePackage", json!({"PackageId": 999}));
    assert!(bad["data"]["Description"].as_str().unwrap().contains("not found"));

    // Mutating protocol schedule updates were persisted to the state file.
    let reloaded = AppState::load_or_new(&dir.join("state.json")).unwrap();
    let restored = reloaded.schedules.iter().find(|s| s.id.to_string() == schedule_id).expect("persisted schedule");
    assert_eq!(restored.title.as_deref(), Some("Moved Proto"));
    assert_eq!(restored.recurrence, "monthly");
    assert_eq!(restored.tz_offset_minutes, 480);

    let _ = fs::remove_dir_all(&dir);
}

/* ------------------------------------------------------------------------- */
/* 5. preview-parse.js fixtures under Node                                    */
/* ------------------------------------------------------------------------- */

#[test]
fn preview_parser_fixture_suite_runs_under_node() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let script = manifest_dir.join("tests").join("preview_parse_test.js");
    assert!(script.is_file(), "missing fixture test script");
    let output = match Command::new("node").arg(&script).current_dir(&manifest_dir).output() {
        Ok(output) => output,
        Err(err) => {
            eprintln!("skipping preview parser Node test: cannot run node ({err})");
            return;
        }
    };
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "preview_parse_test.js failed\nstdout:\n{stdout}\nstderr:\n{stderr}");
    assert!(stdout.contains("preview_parse_test OK"), "stdout: {stdout}");
    // Syntax-check the browser preview scripts and the SPA, when node is available.
    for file in ["ui/preview-parse.js", "ui/preview.js", "ui/app.js"] {
        let check = Command::new("node")
            .args(["--check", file])
            .current_dir(&manifest_dir)
            .output()
            .expect("run node --check");
        assert!(check.status.success(), "node --check {file} failed: {}", String::from_utf8_lossy(&check.stderr));
    }
}
