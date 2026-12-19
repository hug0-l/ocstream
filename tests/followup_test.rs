//! Follow-up coverage (2026-12-19): weekday/time-window recurrence, per-variant
//! package materialization, QR generation, real caption upload/parsing and the
//! extended protocol commands for encoders, variants, program depth and captions.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use ocstream::http::{route, route_http, AppState, ResponseBody};
use ocstream::packages::{self, PackageVariant, PACKAGE_DIR_ENV};
use ocstream::protocol::handle_command;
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
        "ocstream-followup-{tag}-{}-{stamp}-{n}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// Restores an environment variable when dropped.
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

/// Days since 1970-01-01 for a proleptic Gregorian UTC date.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// UTC timestamp in epoch milliseconds.
fn utc_ms(year: i64, month: i64, day: i64, hour: i64, minute: i64) -> u64 {
    let days = days_from_civil(year, month, day);
    (days * 86_400 + hour * 3600 + minute * 60) as u64 * 1000
}

fn weekday(ms: u64) -> u8 {
    (((ms / DAY) % 7 + 4) % 7) as u8
}

fn data_id(reply: &[Value]) -> u32 {
    let value = &reply[0]["data"]["value"];
    value
        .as_str()
        .and_then(|text| text.parse::<u32>().ok())
        .or_else(|| value.as_u64().and_then(|n| u32::try_from(n).ok()))
        .unwrap_or_else(|| panic!("missing numeric data.value in {reply:?}"))
}

fn command(state: &mut AppState, name: &str, data: Value) -> Value {
    let request = json!({ "command": name, "identifier": "t", "data": data });
    let replies = handle_command(state, &request.to_string());
    assert_eq!(replies.len(), 1, "command {name} replies {replies:?}");
    replies.into_iter().next().unwrap()
}

fn assert_error(reply: &Value, needle: &str) {
    let description = reply["data"]["Description"]
        .as_str()
        .unwrap_or_else(|| panic!("expected error reply, got {reply}"));
    assert!(
        description.to_lowercase().contains(&needle.to_lowercase()),
        "error {description:?} should contain {needle:?}"
    );
}

fn create_channel(state: &mut AppState, name: &str) -> u32 {
    let (status, value) = route(
        state,
        "POST",
        "/api/channels",
        &json!({"name": name, "source": format!("sdi://{}", name.len())}).to_string(),
    );
    assert_eq!(status, 201, "{value}");
    value["id"].as_u64().unwrap() as u32
}

/* ------------------------------------------------------------------------- */
/* 1. Weekly / daily / monthly recurrence with weekdays, windows and bounds  */
/* ------------------------------------------------------------------------- */

#[test]
fn recurrence_math_honors_weekdays_time_windows_month_end_and_legacy_schedules() {
    let mon9 = utc_ms(2024, 1, 1, 9, 0); // Monday 09:00 UTC
    assert_eq!(weekday(mon9), 1);
    let wed9 = utc_ms(2024, 1, 3, 9, 0);
    let fri9 = utc_ms(2024, 1, 5, 9, 0);
    let next_mon9 = utc_ms(2024, 1, 8, 9, 0);

    // Weekly with explicit weekdays S M T W T F S -> Mon/Wed/Fri.
    let mut weekly = ScheduledChannel::new(1, 1, mon9, None);
    weekly.recurrence = "weekly".into();
    weekly.weekdays = vec![1, 3, 5];
    weekly.time_start = Some("09:00".into());
    weekly.time_end = Some("10:00".into());
    assert_eq!(weekly.next_occurrence_after(mon9), Some(wed9));
    assert_eq!(weekly.next_occurrence_after(wed9), Some(fri9));
    assert_eq!(weekly.next_occurrence_after(fri9), Some(next_mon9));
    // No-match days (Saturday/Sunday and Tue/Thu) are skipped completely.
    assert_eq!(weekly.next_occurrence_after(utc_ms(2024, 1, 6, 12, 0)), Some(next_mon9));
    assert_eq!(weekly.next_occurrence_after(utc_ms(2024, 1, 2, 12, 0)), Some(wed9));
    // Event-time window ends at 10:00 on the same day.
    assert_eq!(weekly.window_end_ms(mon9), Some(utc_ms(2024, 1, 1, 10, 0)));
    // Overnight window (22:00–02:00) ends on the next day.
    let mut overnight = weekly.clone();
    overnight.time_start = Some("22:00".into());
    overnight.time_end = Some("02:00".into());
    assert_eq!(
        overnight.window_end_ms(utc_ms(2024, 1, 1, 22, 0)),
        Some(utc_ms(2024, 1, 2, 2, 0))
    );

    // Weekly with no weekdays repeats on the weekday of start_ms (+7 days),
    // switching to time_start when configured.
    let mut weekly_default = ScheduledChannel::new(2, 1, mon9, None);
    weekly_default.recurrence = "weekly".into();
    assert_eq!(weekly_default.next_occurrence_after(mon9), Some(next_mon9));
    let mut weekly_shifted = weekly_default.clone();
    weekly_shifted.time_start = Some("08:30".into());
    assert_eq!(
        weekly_shifted.next_occurrence_after(mon9),
        Some(utc_ms(2024, 1, 8, 8, 30))
    );

    // Daily with weekday filters only fires on matching days.
    let mut daily_filtered = ScheduledChannel::new(3, 1, mon9, None);
    daily_filtered.recurrence = "daily".into();
    daily_filtered.weekdays = vec![1, 5]; // Mon, Fri
    assert_eq!(daily_filtered.next_occurrence_after(mon9), Some(fri9));
    assert_eq!(
        daily_filtered.next_occurrence_after(fri9),
        Some(utc_ms(2024, 1, 8, 9, 0))
    );
    assert_eq!(
        daily_filtered.next_occurrence_after(utc_ms(2024, 1, 2, 9, 0)),
        Some(fri9)
    );
    let mut daily_plain = daily_filtered.clone();
    daily_plain.weekdays.clear();
    assert_eq!(
        daily_plain.next_occurrence_after(mon9),
        Some(utc_ms(2024, 1, 2, 9, 0))
    );

    // Monthly keeps the anchor day across month-end clamping and leap years.
    let jan31_2023 = utc_ms(2023, 1, 31, 9, 0);
    let mut monthly = ScheduledChannel::new(4, 1, jan31_2023, None);
    monthly.recurrence = "monthly".into();
    monthly.month_day = Some(31);
    let feb28 = utc_ms(2023, 2, 28, 9, 0);
    let mar31 = utc_ms(2023, 3, 31, 9, 0);
    let apr30 = utc_ms(2023, 4, 30, 9, 0);
    assert_eq!(monthly.next_occurrence_after(jan31_2023), Some(feb28));
    assert_eq!(monthly.next_occurrence_after(feb28), Some(mar31));
    assert_eq!(monthly.next_occurrence_after(mar31), Some(apr30));
    // Leap-year February clamps to the 29th.
    let jan31_2024 = utc_ms(2024, 1, 31, 9, 0);
    let mut leap = monthly.clone();
    leap.start_ms = jan31_2024;
    assert_eq!(
        leap.next_occurrence_after(jan31_2024),
        Some(utc_ms(2024, 2, 29, 9, 0))
    );
    // Legacy JSON without month_day derives the anchor from start_ms.
    let legacy_monthly = ScheduledChannel::from_json(&json!({
        "id": 9, "channel_id": 1, "start_ms": jan31_2023, "fired": false, "recurrence": "monthly"
    }))
    .unwrap();
    assert_eq!(legacy_monthly.month_day, Some(31));
    assert_eq!(legacy_monthly.next_occurrence_after(jan31_2023), Some(feb28));

    // end_ms / range_end_ms bound the recurrence.
    let mut bounded = weekly.clone();
    bounded.end_ms = Some(fri9 + 1000);
    assert_eq!(bounded.next_occurrence_after(mon9), Some(wed9));
    assert_eq!(bounded.next_occurrence_after(wed9), Some(fri9));
    assert_eq!(bounded.next_occurrence_after(fri9), None);
    // range_start_ms skips earlier occurrences; once is never re-armed.
    let mut ranged = weekly.clone();
    ranged.range_start_ms = Some(utc_ms(2024, 1, 4, 0, 0));
    assert_eq!(ranged.next_occurrence_after(mon9), Some(fri9));
    assert_eq!(monthly.next_occurrence_after(mar31), Some(apr30));
    let once = ScheduledChannel::new(5, 1, mon9, None);
    assert_eq!(once.next_occurrence_after(mon9), None);
    assert_eq!(once.first_occurrence_at_or_after(mon9), Some(mon9));

    // Legacy schedules (no recurrence fields) load as one-off activations.
    let legacy = ScheduledChannel::from_json(&json!({
        "id": 1, "channel_id": 1, "start_ms": mon9, "note": "legacy", "fired": false
    }))
    .unwrap();
    assert_eq!(legacy.recurrence, "once");
    assert!(legacy.weekdays.is_empty());
    assert_eq!(legacy.month_day, None);
    assert_eq!(legacy.time_start, None);
    assert_eq!(legacy.next_occurrence_after(mon9), None);
}

#[test]
fn tick_schedules_only_fires_on_matching_days_and_handles_windows_misses_and_ranges() {
    let mut state = AppState::new();
    let mon = utc_ms(2024, 1, 1, 0, 0);
    let mon9 = utc_ms(2024, 1, 1, 9, 0);
    let wed9 = utc_ms(2024, 1, 3, 9, 0);
    let fri9 = utc_ms(2024, 1, 5, 9, 0);

    // (a) Weekly Mon/Wed/Fri created with a Monday start: Monday tick starts
    // the channel and re-arms on Wednesday; no-match days never fire.
    let weekly_channel = create_channel(&mut state, "Weekly");
    let (status, value) = route(
        &mut state,
        "POST",
        "/api/schedules",
        &json!({
            "channel_id": weekly_channel, "start_ms": mon9, "recurrence": "weekly",
            "weekdays": [1, 3, 5], "time_start": "09:00", "time_end": "10:00", "title": "Weekly show"
        })
        .to_string(),
    );
    assert_eq!(status, 201, "{value}");
    let weekly_id = value["id"].as_u64().unwrap();
    let (status, value) = route(
        &mut state,
        "POST",
        "/api/schedules/tick",
        &json!({"now_ms": mon9 + 600_000}).to_string(),
    );
    assert_eq!(status, 200);
    assert!(value["started"].as_array().unwrap().contains(&json!(weekly_channel)));
    let (_, list) = route(&mut state, "GET", "/api/schedules", "");
    let weekly = list["schedules"].as_array().unwrap().iter().find(|s| s["id"] == weekly_id).unwrap().clone();
    assert_eq!(weekly["start_ms"], wed9);
    assert_eq!(weekly["fired"], false);
    assert_eq!(weekly["month_day"], Value::Null);

    // (b) Weekly schedule whose stored start (Monday) does not match weekdays
    // [Wed]: Monday tick skips forward without starting the channel.
    let mismatch_channel = create_channel(&mut state, "Mismatch");
    let (status, value) = route(
        &mut state,
        "POST",
        "/api/schedules",
        &json!({"channel_id": mismatch_channel, "start_ms": mon9, "recurrence": "weekly", "weekdays": [3]}).to_string(),
    );
    assert_eq!(status, 201, "{value}");
    let mismatch_id = value["id"].as_u64().unwrap();
    let (_, value) = route(&mut state, "POST", "/api/schedules/tick", &json!({"now_ms": mon9 + 300_000}).to_string());
    assert!(!value["started"].as_array().unwrap().contains(&json!(mismatch_channel)));
    let (_, list) = route(&mut state, "GET", "/api/schedules", "");
    let mismatch = list["schedules"].as_array().unwrap().iter().find(|s| s["id"] == mismatch_id).unwrap().clone();
    assert_eq!(mismatch["start_ms"], wed9);
    assert_eq!(mismatch["fired"], false);
    // Wednesday tick fires and re-arms on the next Wednesday.
    let (_, value) = route(&mut state, "POST", "/api/schedules/tick", &json!({"now_ms": wed9 + 120_000}).to_string());
    assert!(value["started"].as_array().unwrap().contains(&json!(mismatch_channel)));
    let (_, list) = route(&mut state, "GET", "/api/schedules", "");
    let mismatch = list["schedules"].as_array().unwrap().iter().find(|s| s["id"] == mismatch_id).unwrap().clone();
    assert_eq!(mismatch["start_ms"], wed9 + 7 * DAY);
    assert_eq!(mismatch["fired"], false);

    // (c) Daily with weekdays [Mon, Fri]: Monday fires and re-arms on Friday
    // (skipping Tue/Wed/Thu), Friday fires and re-arms on Monday.
    let daily_channel = create_channel(&mut state, "DailyFiltered");
    let (status, value) = route(
        &mut state,
        "POST",
        "/api/schedules",
        &json!({"channel_id": daily_channel, "start_ms": mon9, "recurrence": "daily", "weekdays": [1, 5]}).to_string(),
    );
    assert_eq!(status, 201, "{value}");
    let daily_id = value["id"].as_u64().unwrap();
    let (_, value) = route(&mut state, "POST", "/api/schedules/tick", &json!({"now_ms": mon9}).to_string());
    assert!(value["started"].as_array().unwrap().contains(&json!(daily_channel)));
    let (_, list) = route(&mut state, "GET", "/api/schedules", "");
    let daily = list["schedules"].as_array().unwrap().iter().find(|s| s["id"] == daily_id).unwrap().clone();
    assert_eq!(daily["start_ms"], fri9);
    assert_eq!(daily["fired"], false);
    // Tuesday tick does not fire the already-recording channel or move the date.
    let (_, value) = route(&mut state, "POST", "/api/schedules/tick", &json!({"now_ms": utc_ms(2024, 1, 2, 9, 0)}).to_string());
    assert!(!value["started"].as_array().unwrap().contains(&json!(daily_channel)));

    // (d) Daily schedule with an event-time window 09:00–10:00.
    let window_channel = create_channel(&mut state, "Window");
    let (status, value) = route(
        &mut state,
        "POST",
        "/api/schedules",
        &json!({
            "channel_id": window_channel, "start_ms": utc_ms(2024, 2, 1, 9, 0), "recurrence": "daily",
            "time_start": "09:00", "time_end": "10:00"
        })
        .to_string(),
    );
    assert_eq!(status, 201, "{value}");
    let window_id = value["id"].as_u64().unwrap();
    // Running at 09:30 is inside the window: fires and re-arms next day 09:00.
    let (_, value) = route(&mut state, "POST", "/api/schedules/tick", &json!({"now_ms": utc_ms(2024, 2, 1, 9, 30)}).to_string());
    assert!(value["started"].as_array().unwrap().contains(&json!(window_channel)));
    let (_, list) = route(&mut state, "GET", "/api/schedules", "");
    let window = list["schedules"].as_array().unwrap().iter().find(|s| s["id"] == window_id).unwrap().clone();
    assert_eq!(window["start_ms"], utc_ms(2024, 2, 2, 9, 0));

    // (e) Missed window: a tick after 10:00 does not start the channel and
    // advances the occurrence to the next matching day.
    let missed_channel = create_channel(&mut state, "Missed");
    let (status, value) = route(
        &mut state,
        "POST",
        "/api/schedules",
        &json!({
            "channel_id": missed_channel, "start_ms": utc_ms(2024, 2, 1, 9, 0), "recurrence": "daily",
            "time_start": "09:00", "time_end": "10:00"
        })
        .to_string(),
    );
    assert_eq!(status, 201, "{value}");
    let missed_id = value["id"].as_u64().unwrap();
    let (_, value) = route(&mut state, "POST", "/api/schedules/tick", &json!({"now_ms": utc_ms(2024, 2, 1, 10, 30)}).to_string());
    assert!(!value["started"].as_array().unwrap().contains(&json!(missed_channel)));
    let (_, list) = route(&mut state, "GET", "/api/schedules", "");
    let missed = list["schedules"].as_array().unwrap().iter().find(|s| s["id"] == missed_id).unwrap().clone();
    assert_eq!(missed["start_ms"], utc_ms(2024, 2, 2, 9, 0));
    assert_eq!(missed["fired"], false);
    // The channel is still Waiting; a tick inside the next window fires it.
    let (_, channels) = route(&mut state, "GET", "/api/channels", "");
    let channel_state = channels["channels"].as_array().unwrap().iter().find(|c| c["id"] == missed_channel).unwrap()["state"].clone();
    assert_eq!(channel_state, "Waiting");
    let (_, value) = route(&mut state, "POST", "/api/schedules/tick", &json!({"now_ms": utc_ms(2024, 2, 2, 9, 15)}).to_string());
    assert!(value["started"].as_array().unwrap().contains(&json!(missed_channel)));
    let (_, list) = route(&mut state, "GET", "/api/schedules", "");
    let missed = list["schedules"].as_array().unwrap().iter().find(|s| s["id"] == missed_id).unwrap().clone();
    assert_eq!(missed["start_ms"], utc_ms(2024, 2, 3, 9, 0));

    // (f) One-off schedule with a missed window becomes fired without starting.
    let once_channel = create_channel(&mut state, "OnceMissed");
    let (status, value) = route(
        &mut state,
        "POST",
        "/api/schedules",
        &json!({
            "channel_id": once_channel, "start_ms": utc_ms(2024, 3, 1, 9, 0),
            "time_start": "09:00", "time_end": "10:00"
        })
        .to_string(),
    );
    assert_eq!(status, 201, "{value}");
    let once_id = value["id"].as_u64().unwrap();
    let (_, value) = route(&mut state, "POST", "/api/schedules/tick", &json!({"now_ms": utc_ms(2024, 3, 1, 11, 0)}).to_string());
    assert!(!value["started"].as_array().unwrap().contains(&json!(once_channel)));
    let (_, list) = route(&mut state, "GET", "/api/schedules", "");
    let once = list["schedules"].as_array().unwrap().iter().find(|s| s["id"] == once_id).unwrap().clone();
    assert_eq!(once["fired"], true);
    assert_eq!(once["start_ms"], utc_ms(2024, 3, 1, 9, 0));

    // (g) Missed recurrence past end_ms is exhausted (fired, start unchanged).
    let bounded_channel = create_channel(&mut state, "BoundedMiss");
    let (status, value) = route(
        &mut state,
        "POST",
        "/api/schedules",
        &json!({
            "channel_id": bounded_channel, "start_ms": utc_ms(2024, 4, 1, 9, 0), "recurrence": "daily",
            "time_start": "09:00", "time_end": "10:00", "end_ms": utc_ms(2024, 4, 1, 12, 0)
        })
        .to_string(),
    );
    assert_eq!(status, 201, "{value}");
    let bounded_id = value["id"].as_u64().unwrap();
    let (_, value) = route(&mut state, "POST", "/api/schedules/tick", &json!({"now_ms": utc_ms(2024, 4, 1, 10, 30)}).to_string());
    assert!(!value["started"].as_array().unwrap().contains(&json!(bounded_channel)));
    let (_, list) = route(&mut state, "GET", "/api/schedules", "");
    let bounded = list["schedules"].as_array().unwrap().iter().find(|s| s["id"] == bounded_id).unwrap().clone();
    assert_eq!(bounded["fired"], true);
    assert_eq!(bounded["start_ms"], utc_ms(2024, 4, 1, 9, 0));

    // (h) range_start_ms skips earlier occurrences before firing.
    let range_channel = create_channel(&mut state, "Range");
    let (status, value) = route(
        &mut state,
        "POST",
        "/api/schedules",
        &json!({
            "channel_id": range_channel, "start_ms": utc_ms(2024, 5, 6, 9, 0), "recurrence": "daily",
            "range_start_ms": utc_ms(2024, 5, 8, 0, 0), "range_end_ms": utc_ms(2024, 5, 10, 23, 59)
        })
        .to_string(),
    );
    assert_eq!(status, 201, "{value}");
    let range_id = value["id"].as_u64().unwrap();
    let (_, value) = route(&mut state, "POST", "/api/schedules/tick", &json!({"now_ms": utc_ms(2024, 5, 6, 9, 5)}).to_string());
    assert!(!value["started"].as_array().unwrap().contains(&json!(range_channel)));
    let (_, list) = route(&mut state, "GET", "/api/schedules", "");
    let ranged = list["schedules"].as_array().unwrap().iter().find(|s| s["id"] == range_id).unwrap().clone();
    assert_eq!(ranged["start_ms"], utc_ms(2024, 5, 8, 9, 0));
    assert_eq!(ranged["fired"], false);
    let (_, value) = route(&mut state, "POST", "/api/schedules/tick", &json!({"now_ms": utc_ms(2024, 5, 8, 9, 0)}).to_string());
    assert!(value["started"].as_array().unwrap().contains(&json!(range_channel)));
    let (_, list) = route(&mut state, "GET", "/api/schedules", "");
    let ranged = list["schedules"].as_array().unwrap().iter().find(|s| s["id"] == range_id).unwrap().clone();
    assert_eq!(ranged["start_ms"], utc_ms(2024, 5, 9, 9, 0));
    assert_eq!(ranged["month_day"], Value::Null);

    // (i) Monthly schedule created via REST stores the anchor day and keeps it
    // across month-end clamping ticks.
    let monthly_channel = create_channel(&mut state, "Monthly");
    let (status, value) = route(
        &mut state,
        "POST",
        "/api/schedules",
        &json!({"channel_id": monthly_channel, "start_ms": utc_ms(2024, 1, 31, 9, 0), "recurrence": "monthly"}).to_string(),
    );
    assert_eq!(status, 201, "{value}");
    assert_eq!(value["schedule"]["month_day"], 31);
    let monthly_id = value["id"].as_u64().unwrap();
    let (_, value) = route(&mut state, "POST", "/api/schedules/tick", &json!({"now_ms": utc_ms(2024, 1, 31, 9, 0)}).to_string());
    assert!(value["started"].as_array().unwrap().contains(&json!(monthly_channel)));
    let (_, list) = route(&mut state, "GET", "/api/schedules", "");
    let monthly = list["schedules"].as_array().unwrap().iter().find(|s| s["id"] == monthly_id).unwrap().clone();
    assert_eq!(monthly["start_ms"], utc_ms(2024, 2, 29, 9, 0));
    assert_eq!(monthly["month_day"], 31);
    assert_eq!(weekly["month_day"], Value::Null);
    let _ = mon;
}

/* ------------------------------------------------------------------------- */
/* 2. Per-variant manifests/materialization (HLS/DASH/descriptors, fallback)  */
/* ------------------------------------------------------------------------- */

#[test]
fn per_variant_materialization_writes_serves_and_reports_status() {
    let dir = temp_dir("variants");
    let pkg_dir = dir.join("packages");
    fs::create_dir_all(&pkg_dir).unwrap();
    let _pkg_env = EnvGuard::set(PACKAGE_DIR_ENV, pkg_dir.as_os_str());
    let mut state = AppState::new();

    // HLS package with two variants.
    let (status, value) = route(&mut state, "POST", "/api/packages", r#"{"name":"Multi HLS","package_type":"hls"}"#);
    assert_eq!(status, 201, "{value}");
    let (status, _) = route(&mut state, "POST", "/api/packages/1/variants", r#"{"name":"Full HD","rendition":"1080p","video_stream":"video-0","audio_stream":"audio-0"}"#);
    assert_eq!(status, 201);
    let (status, _) = route(&mut state, "POST", "/api/packages/1/variants", r#"{"name":"HD","rendition":"720p","video_stream":"video-1","audio_stream":"audio-1","config":{"bandwidth_bps":2500000}}"#);
    assert_eq!(status, 201);
    // Built-in sizes for variant resolution helpers.
    let variant = PackageVariant {
        id: 7,
        name: "4K".into(),
        rendition: "2160p".into(),
        video_stream: String::new(),
        audio_stream: String::new(),
        config: json!({"width": 3840, "height": 2160}),
    };
    assert_eq!(packages::variant_resolution(&variant), (3840, 2160));
    let inferred = PackageVariant { config: json!({}), ..variant.clone() };
    assert_eq!(packages::variant_resolution(&inferred), (3840, 2160));

    let (status, value) = route(&mut state, "POST", "/api/packages/1/materialize", "");
    assert_eq!(status, 200, "{value}");
    assert_eq!(value["files"].as_array().unwrap().len(), 7, "2 top-level + 2*2 variants + master");

    let (status, value) = route(&mut state, "GET", "/api/packages/1/materialization", "");
    assert_eq!(status, 200);
    assert_eq!(value["materialized"], true);
    assert_eq!(value["files"].as_array().unwrap().len(), 7);
    assert_eq!(value["master_url"], "/packages/1/master.m3u8");
    assert_eq!(value["variants"].as_array().unwrap().len(), 2);
    let v1 = &value["variants"][0];
    let v2 = &value["variants"][1];
    for v in [v1, v2] {
        assert_eq!(v["materialized"], true);
        assert_eq!(v["manifest"], "index.m3u8");
        assert_eq!(v["files"].as_array().unwrap().len(), 2);
        assert_eq!(v["files"][0]["name"], "index.m3u8");
        assert_eq!(v["files"][1]["name"], "seg000000.ts");
    }
    assert_eq!(v1["stream_url"], "/packages/1/variants/1/index.m3u8");
    assert_eq!(v1["preview_page"], "/preview/hls.html?stream=/packages/1/variants/1/index.m3u8");
    assert_eq!(v2["stream_url"], "/packages/1/variants/2/index.m3u8");
    assert_eq!(v2["preview_page"], "/preview/hls.html?stream=/packages/1/variants/2/index.m3u8");

    // Served master playlist lists both variants with inferred resolutions.
    let master = route_http(&mut state, "GET", "/packages/1/master.m3u8", "");
    assert_eq!(master.status, 200);
    let master_text = match &master.body {
        ResponseBody::File { content_type, bytes } => {
            assert_eq!(content_type, "application/vnd.apple.mpegurl");
            String::from_utf8(bytes.clone()).unwrap()
        }
        other => panic!("expected File, got {other:?}"),
    };
    assert!(master_text.starts_with("#EXTM3U"));
    assert!(master_text.contains("RESOLUTION=1920x1080,NAME=\"Full HD\""));
    assert!(master_text.contains("variants/1/index.m3u8"));
    assert!(master_text.contains("BANDWIDTH=2500000,RESOLUTION=1280x720,NAME=\"HD\""));
    assert!(master_text.contains("variants/2/index.m3u8"));
    // Both variant playlists/segments are served.
    for vid in [1, 2] {
        let playlist = route_http(&mut state, "GET", &format!("/packages/1/variants/{vid}/index.m3u8"), "");
        assert_eq!(playlist.status, 200);
        assert!(matches!(&playlist.body, ResponseBody::File { content_type, bytes } if content_type == "application/vnd.apple.mpegurl" && String::from_utf8_lossy(bytes).contains("#EXT-X-ENDLIST")));
        let segment = route_http(&mut state, "GET", &format!("/packages/1/variants/{vid}/seg000000.ts"), "");
        assert_eq!(segment.status, 200);
        assert!(matches!(&segment.body, ResponseBody::File { content_type, bytes } if content_type == "video/mp2t" && bytes.len() == 188 && bytes[0] == 0x47));
    }
    // Traversal / unknown variant files remain 404 JSON.
    for path in [
        "/packages/1/variants/3/index.m3u8",
        "/packages/1/variants/1/../2/index.m3u8",
        "/packages/1/variants/1/missing.ts",
        "/packages/1/variants/abc/index.m3u8",
    ] {
        let response = route_http(&mut state, "GET", path, "");
        assert_eq!(response.status, 404, "path {path}");
        assert!(matches!(response.body, ResponseBody::Json(_)));
    }

    // DASH package with a variant: top-level + per-variant MPD.
    let (_, value) = route(&mut state, "POST", "/api/packages", r#"{"name":"Multi DASH","package_type":"dash"}"#);
    let dash_id = value["id"].as_u64().unwrap();
    let (status, _) = route(&mut state, "POST", &format!("/api/packages/{dash_id}/variants"), r#"{"name":"HD 720p","rendition":"720p"}"#);
    assert_eq!(status, 201);
    let (status, value) = route(&mut state, "POST", &format!("/api/packages/{dash_id}/materialize"), "");
    assert_eq!(status, 200, "{value}");
    assert_eq!(value["files"].as_array().unwrap().len(), 2, "top-level + one variant MPD");
    let (_, status_value) = route(&mut state, "GET", &format!("/api/packages/{dash_id}/materialization"), "");
    let dash_variant = &status_value["variants"][0];
    let dash_variant_id = dash_variant["id"].as_u64().unwrap();
    assert_eq!(dash_variant["materialized"], true);
    assert_eq!(dash_variant["manifest"], "manifest.mpd");
    assert_eq!(
        dash_variant["preview_page"],
        format!("/preview/dash.html?stream=/packages/{dash_id}/variants/{dash_variant_id}/manifest.mpd")
    );
    let dash_mpd = route_http(&mut state, "GET", &format!("/packages/{dash_id}/variants/{dash_variant_id}/manifest.mpd"), "");
    assert_eq!(dash_mpd.status, 200);
    match &dash_mpd.body {
        ResponseBody::File { content_type, bytes } => {
            assert_eq!(content_type, "application/dash+xml");
            let text = String::from_utf8(bytes.clone()).unwrap();
            assert!(text.contains("<MPD "));
            assert!(text.contains("<Title>HD 720p</Title>"));
            assert!(text.contains(&format!("id=\"variant-{dash_variant_id}\"")));
            assert!(text.trim_end().ends_with("</MPD>"));
        }
        other => panic!("expected File, got {other:?}"),
    }

    // Non-manifest package type with variant: per-variant descriptor JSON.
    let (_, value) = route(&mut state, "POST", "/api/packages", r#"{"name":"Push RTMP","package_type":"rtmp"}"#);
    let rtmp_id = value["id"].as_u64().unwrap();
    route(&mut state, "POST", &format!("/api/packages/{rtmp_id}/variants"), r#"{"name":"Backup","rendition":"1080p","config":{"destination":"backup"}}"#);
    let (status, value) = route(&mut state, "POST", &format!("/api/packages/{rtmp_id}/materialize"), "");
    assert_eq!(status, 200, "{value}");
    let (_, status_value) = route(&mut state, "GET", &format!("/api/packages/{rtmp_id}/materialization"), "");
    let rtmp_variant = &status_value["variants"][0];
    let rtmp_variant_id = rtmp_variant["id"].as_u64().unwrap();
    assert_eq!(rtmp_variant["materialized"], true);
    assert_eq!(rtmp_variant["stream_url"], format!("/packages/{rtmp_id}/variants/{rtmp_variant_id}/descriptor.json"));
    let descriptor = route_http(&mut state, "GET", &format!("/packages/{rtmp_id}/variants/{rtmp_variant_id}/descriptor.json"), "");
    assert_eq!(descriptor.status, 200);
    match &descriptor.body {
        ResponseBody::File { content_type, bytes } => {
            assert!(content_type.starts_with("application/json"));
            let value: Value = serde_json::from_slice(bytes).unwrap();
            assert_eq!(value["id"], rtmp_id);
            assert_eq!(value["variant_id"], rtmp_variant_id);
            assert_eq!(value["variant_name"], "Backup");
            assert_eq!(value["rendition"], "1080p");
            assert_eq!(value["config"]["destination"], "backup");
        }
        other => panic!("expected File, got {other:?}"),
    }

    // Placeholder fallback when source_file does not exist (both top-level and
    // variant config carry an unreadable source_file): placeholder files win.
    let missing_source = dir.join("does-not-exist.mp4");
    let body = json!({
        "name": "Fallback HLS", "package_type": "hls",
        "config": {"source_file": missing_source.to_string_lossy()}
    })
    .to_string();
    let (_, value) = route(&mut state, "POST", "/api/packages", &body);
    let fallback_id = value["id"].as_u64().unwrap();
    let variant_body = json!({"name":"Fallback","rendition":"720p","config":{"source_file": missing_source.to_string_lossy()}}).to_string();
    let (status, _) = route(&mut state, "POST", &format!("/api/packages/{fallback_id}/variants"), &variant_body);
    assert_eq!(status, 201);
    let (status, value) = route(&mut state, "POST", &format!("/api/packages/{fallback_id}/materialize"), "");
    assert_eq!(status, 200, "{value}");
    assert_eq!(value["files"].as_array().unwrap().len(), 5);
    let (_, status_value) = route(&mut state, "GET", &format!("/api/packages/{fallback_id}/materialization"), "");
    assert_eq!(status_value["materialized"], true);
    assert_eq!(status_value["variants"][0]["materialized"], true);

    // Existing source_file triggers the ffmpeg path: with an intentionally
    // missing FFMPEG_BIN the top-level materialization fails clearly.
    let real_source = dir.join("source.bin");
    fs::write(&real_source, b"not real media").unwrap();
    let _ffmpeg_env = EnvGuard::set(
        "FFMPEG_BIN",
        std::ffi::OsStr::new("ocstream-definitely-missing-ffmpeg-binary"),
    );
    let body = json!({
        "name": "Ffmpeg HLS", "package_type": "hls",
        "config": {"source_file": real_source.to_string_lossy()}
    })
    .to_string();
    let (_, value) = route(&mut state, "POST", "/api/packages", &body);
    let ffmpeg_id = value["id"].as_u64().unwrap();
    let (status, value) = route(&mut state, "POST", &format!("/api/packages/{ffmpeg_id}/materialize"), "");
    assert_eq!(status, 500, "{value}");
    assert!(value["error"].as_str().unwrap().contains("ffmpeg"));

    // Variant-only source_file: top-level uses placeholders, variant runs ffmpeg
    // and reports the failure (proves variant config source_file is honored).
    let (_, value) = route(&mut state, "POST", "/api/packages", r#"{"name":"Variant Source","package_type":"hls"}"#);
    let variant_source_id = value["id"].as_u64().unwrap();
    let variant_body = json!({"name":"Source variant","config":{"source_file": real_source.to_string_lossy()}}).to_string();
    let (status, value) = route(&mut state, "POST", &format!("/api/packages/{variant_source_id}/variants"), &variant_body);
    assert_eq!(status, 201, "{value}");
    let source_variant_id = value["variant"]["id"].as_u64().unwrap();
    let (status, value) = route(&mut state, "POST", &format!("/api/packages/{variant_source_id}/materialize"), "");
    assert_eq!(status, 500, "{value}");
    assert!(value["error"].as_str().unwrap().contains("ffmpeg"));
    // Removing the variant source_file falls back to placeholder per-variant files.
    let (status, _) = route(&mut state, "PUT", &format!("/api/packages/{variant_source_id}/variants/{source_variant_id}"), r#"{"config":{}}"#);
    assert_eq!(status, 200);
    let (status, value) = route(&mut state, "POST", &format!("/api/packages/{variant_source_id}/materialize"), "");
    assert_eq!(status, 200, "{value}");
    assert_eq!(value["files"].as_array().unwrap().len(), 5);

    let _ = fs::remove_dir_all(&dir);
}

/* ------------------------------------------------------------------------- */
/* 3. Standards-compliant QR endpoint                                         */
/* ------------------------------------------------------------------------- */

#[test]
fn qr_route_returns_standard_qr_matrix_and_svg_for_preview_urls() {
    let mut state = AppState::new();
    let before = state.to_persist_json();
    let url = "http://127.0.0.1:18000/preview/hls.html?stream=/packages/1/variants/1/index.m3u8";
    let (status, value) = route(&mut state, "POST", "/api/qr", &json!({"text": url}).to_string());
    assert_eq!(status, 200, "{value}");
    assert_eq!(value["ok"], true);
    assert_eq!(value["payload"], url);
    assert_eq!(value["ecc"], "L");
    let expected = ocstream::qr::encode_text(url).unwrap();
    assert_eq!(value["version"], expected.version);
    assert_eq!(value["size"], expected.size);
    assert_eq!(value["mask"], expected.mask);
    assert_eq!(value["modules"], json!(expected.to_matrix_strings()));
    let modules = value["modules"].as_array().unwrap();
    let size = value["size"].as_u64().unwrap() as usize;
    assert_eq!(modules.len(), size);
    assert!(modules.iter().all(|row| row.as_str().unwrap().len() == size));
    // Structural checks independent of the encoder: finder patterns at three
    // corners, timing patterns, dark module, no external references in the SVG.
    let grid: Vec<Vec<bool>> = modules
        .iter()
        .map(|row| row.as_str().unwrap().chars().map(|c| c == '1').collect())
        .collect();
    for (cx, cy) in [(3usize, 3usize), (size - 4, 3), (3, size - 4)] {
        for dy in -1i64..=1 {
            for dx in -1i64..=1 {
                assert!(grid[(cy as i64 + dy) as usize][(cx as i64 + dx) as usize], "finder center");
            }
        }
    }
    for i in 8..size - 8 {
        assert_eq!(grid[6][i], i % 2 == 0, "horizontal timing");
        assert_eq!(grid[i][6], i % 2 == 0, "vertical timing");
    }
    assert!(grid[size - 8][8], "dark module");
    let svg = value["svg"].as_str().unwrap();
    assert!(svg.starts_with("<svg "));
    assert!(svg.contains("shape-rendering=\"crispEdges\""));
    assert!(svg.contains("<path fill=\"#0b111a\""));
    assert!(svg.ends_with("</svg>"));
    assert!(!svg.contains("<script"));

    // Version selection: tiny payload -> version 1; larger payloads grow.
    let (status, tiny) = route(&mut state, "POST", "/api/qr", r#"{"text":"A"}"#);
    assert_eq!(status, 200, "{tiny}");
    assert_eq!(tiny["version"], 1);
    assert_eq!(tiny["size"], 21);
    // 271 bytes still fits version 10-L (272 bytes moves to version 11).
    let (status, long) = route(&mut state, "POST", "/api/qr", &json!({"text": "x".repeat(272)}).to_string());
    assert_eq!(status, 200, "{long}");
    assert_eq!(long["version"], 11);
    assert_eq!(long["size"], 61);
    assert_eq!(long["ecc"], "L");
    // ECC parameter + extended versions up to 40.
    let (status, high) = route(&mut state, "POST", "/api/qr", r#"{"text":"ECC check","ecc":"h"}"#);
    assert_eq!(status, 200, "{high}");
    assert_eq!(high["ecc"], "H");
    assert_eq!(high["version"], 2);
    let (status, maxed) = route(&mut state, "POST", "/api/qr", &json!({"text": "x".repeat(2953), "ecc": "L"}).to_string());
    assert_eq!(status, 200, "{maxed}");
    assert_eq!(maxed["version"], 40);
    assert_eq!(maxed["size"], 177);
    let (status, utf8) = route(&mut state, "POST", "/api/qr", r#"{"text":"你好 QR 🎉"}"#);
    assert_eq!(status, 200, "{utf8}");
    assert_eq!(utf8["utf8_eci"], true);
    assert_eq!(utf8["encoding"], "utf-8");
    let (status, bad_ecc) = route(&mut state, "POST", "/api/qr", r#"{"text":"x","ecc":"Z"}"#);
    assert_eq!(status, 400);
    assert!(bad_ecc["error"].as_str().unwrap().contains("L, M, Q, H"));
    let (status, bad_ecc) = route(&mut state, "POST", "/api/qr", r#"{"text":"x","ecc":5}"#);
    assert_eq!(status, 400);

    // Validation errors.
    for bad in [
        r#"{"text":""}"#,
        r#"{"text":5}"#,
        r#"{}"#,
        "",
    ] {
        let (status, value) = route(&mut state, "POST", "/api/qr", bad);
        assert_eq!(status, 400, "body {bad:?} -> {value}");
        assert!(value["error"].is_string());
    }
    let too_long = json!({"text": "x".repeat(2954)}).to_string();
    let (status, value) = route(&mut state, "POST", "/api/qr", &too_long);
    assert_eq!(status, 400, "{value}");
    assert!(value["error"].as_str().unwrap().contains("2953"));
    let too_long_h = json!({"text": "x".repeat(1274), "ecc": "H"}).to_string();
    let (status, value) = route(&mut state, "POST", "/api/qr", &too_long_h);
    assert_eq!(status, 400, "{value}");
    assert!(value["error"].as_str().unwrap().contains("1273"));
    let (status, _) = route(&mut state, "GET", "/api/qr", "");
    assert_eq!(status, 405);
    // Encoding is stateless: no persisted state change.
    assert_eq!(state.to_persist_json(), before);
}

/* ------------------------------------------------------------------------- */
/* 4. Real caption upload / parsing / preview + protocol commands             */
/* ------------------------------------------------------------------------- */

#[test]
fn caption_upload_parses_webvtt_srt_inline_and_drives_preview() {
    let mut state = AppState::new();
    let (status, value) = route(
        &mut state,
        "POST",
        "/api/channels",
        r#"{"name":"Studio A","source":"sdi://1","captioning":true,"description":"Main studio","program":"Evening News"}"#,
    );
    assert_eq!(status, 201, "{value}");
    let (_, ch2) = route(&mut state, "POST", "/api/channels", r#"{"name":"Studio B","source":"sdi://2"}"#);
    let channel2 = ch2["id"].as_u64().unwrap();

    // WebVTT upload.
    let vtt = "WEBVTT\n\nNOTE ignored\n\n00:00:01.000 --> 00:00:04.500 align:start\n<v Anchor>Hello &amp; welcome</v>\n\n00:00:05.000 --> 00:00:08.000\nSecond line\n";
    let (status, value) = route(
        &mut state,
        "PUT",
        "/api/channels/1/captions",
        &json!({"content": vtt, "format": "vtt"}).to_string(),
    );
    assert_eq!(status, 200, "{value}");
    assert_eq!(value["count"], 2);
    assert_eq!(value["cues"][0]["start_ms"], 1000);
    assert_eq!(value["cues"][0]["end_ms"], 4500);
    assert_eq!(value["cues"][0]["text"], "Hello & welcome");
    assert_eq!(value["cues"][1]["text"], "Second line");
    assert_eq!(value["channel"]["caption_cues"].as_array().unwrap().len(), 2);

    // GET returns the stored cues.
    let (status, value) = route(&mut state, "GET", "/api/channels/1/captions", "");
    assert_eq!(status, 200, "{value}");
    assert_eq!(value["count"], 2);
    assert_eq!(value["cues"][1]["start_ms"], 5000);

    // Preview now uses the real channel cues instead of generated samples.
    let (status, value) = route(&mut state, "POST", "/api/channels/1/preview", "");
    assert_eq!(status, 200, "{value}");
    let preview = &value["preview"];
    assert_eq!(preview["cue_source"], "channel");
    assert_eq!(preview["cue_count"], 2);
    assert_eq!(preview["captions"][0]["text"], "Hello & welcome");
    assert_eq!(preview["captions"][1]["text"], "Second line");

    // SRT upload (replaces the track).
    let srt = "1\r\n00:00:00,500 --> 00:00:02,000\r\nFirst caption\r\n\r\n2\r\n00:00:02,250 --> 00:00:05,125\r\nSecond caption\r\n";
    let (status, value) = route(
        &mut state,
        "POST",
        "/api/channels/1/captions",
        &json!({"content": srt, "format": "srt"}).to_string(),
    );
    assert_eq!(status, 200, "{value}");
    assert_eq!(value["count"], 2);
    assert_eq!(value["cues"][0]["start_ms"], 500);
    assert_eq!(value["cues"][1]["end_ms"], 5125);

    // Inline upload (auto-detected) -> 3-second cues per line.
    let (status, value) = route(
        &mut state,
        "PUT",
        "/api/channels/1/captions",
        &json!({"content": "Welcome to the show\nWeather and traffic"}).to_string(),
    );
    assert_eq!(status, 200, "{value}");
    assert_eq!(value["count"], 2);
    assert_eq!(value["cues"][0]["start_ms"], 0);
    assert_eq!(value["cues"][0]["end_ms"], 3000);
    assert_eq!(value["cues"][1]["start_ms"], 3000);
    assert_eq!(value["cues"][1]["text"], "Weather and traffic");

    // Explicit cues JSON (sorted by start time).
    let (status, value) = route(
        &mut state,
        "PUT",
        "/api/channels/1/captions",
        &json!({"cues": [
            {"start_ms": 4000, "end_ms": 6000, "text": "Later"},
            {"start_ms": 1000, "end_ms": 2000, "text": "Earlier"}
        ]})
        .to_string(),
    );
    assert_eq!(status, 200, "{value}");
    assert_eq!(value["cues"][0]["text"], "Earlier");
    assert_eq!(value["cues"][1]["text"], "Later");
    let (_, preview) = route(&mut state, "POST", "/api/channels/1/preview", "");
    assert_eq!(preview["preview"]["cue_source"], "channel");
    assert_eq!(preview["preview"]["captions"][0]["text"], "Earlier");

    // Validation failures leave stored cues unchanged.
    for bad in [
        json!({"content": "", "format": "vtt"}),
        json!({"content": "no timestamps here", "format": "bogus"}),
        json!({"content": "00:00:05.000 --> 00:00:02.000\nBackwards", "format": "vtt"}),
        json!({"content": 5}),
        json!({"cues": "nope"}),
        json!({"cues": [{"start_ms": 5, "end_ms": 5, "text": "x"}]}),
        json!({}),
    ] {
        let (status, value) = route(&mut state, "PUT", "/api/channels/1/captions", &bad.to_string());
        assert_eq!(status, 400, "body {bad} -> {value}");
        assert!(value["error"].is_string());
    }
    assert_eq!(route(&mut state, "PUT", "/api/channels/99/captions", r#"{"content":"x"}"#).0, 404);
    assert_eq!(route(&mut state, "GET", "/api/channels/99/captions", "").0, 404);
    assert_eq!(route(&mut state, "DELETE", "/api/channels/99/captions", "").0, 404);
    assert_eq!(route(&mut state, "GET", "/api/channels/abc/captions", "").0, 400);
    let (_, after_bad) = route(&mut state, "GET", "/api/channels/1/captions", "");
    assert_eq!(after_bad["count"], 2);

    // Clearing captions restores the generated preview samples when captioning
    // is enabled, and empty cues ("none") when it is disabled.
    let (status, value) = route(&mut state, "DELETE", "/api/channels/1/captions", "");
    assert_eq!(status, 200, "{value}");
    assert_eq!(value["count"], 0);
    assert_eq!(value["channel"]["caption_cues"], json!([]));
    let (_, preview) = route(&mut state, "POST", "/api/channels/1/preview", "");
    assert_eq!(preview["preview"]["cue_source"], "generated");
    assert!(preview["preview"]["captions"].as_array().unwrap().len() >= 2);
    let (_, preview2) = route(&mut state, "POST", &format!("/api/channels/{channel2}/preview"), "");
    assert_eq!(preview2["preview"]["cue_source"], "none");
    assert_eq!(preview2["preview"]["captions"], json!([]));

    // Captions on a captioning-disabled channel are still stored and served.
    let (status, _) = route(
        &mut state,
        "PUT",
        &format!("/api/channels/{channel2}/captions"),
        &json!({"content": "0|1500|Breaking news", "format": "inline"}).to_string(),
    );
    assert_eq!(status, 200);
    let (_, preview2) = route(&mut state, "POST", &format!("/api/channels/{channel2}/preview"), "");
    assert_eq!(preview2["preview"]["cue_source"], "channel");
    assert_eq!(preview2["preview"]["captions"][0]["text"], "Breaking news");

    // Protocol commands for captions.
    let reply = command(
        &mut state,
        "SetChannelCaptions",
        json!({"ChannelId": 1, "Content": "00:00:00.000 --> 00:00:02.000\nProtocol caption", "Format": "vtt"}),
    );
    assert_eq!(reply["data"]["Count"], 1, "{reply}");
    assert_eq!(reply["data"]["Cues"][0]["text"], "Protocol caption");
    let reply = command(&mut state, "GetChannelCaptions", json!({"ChannelId": "1"}));
    assert_eq!(reply["data"]["Count"], 1);
    assert_eq!(reply["data"]["Cues"][0]["text"], "Protocol caption");
    let reply = command(
        &mut state,
        "SetChannelCaptions",
        json!({"ChannelId": 1, "Cues": [{"start_ms": 0, "end_ms": 1000, "text": "JSON cue"}]}),
    );
    assert_eq!(reply["data"]["Cues"][0]["text"], "JSON cue");
    let bad = command(&mut state, "SetChannelCaptions", json!({"ChannelId": 1, "Content": "bad", "Format": "bogus"}));
    assert_error(&bad, "unsupported");

    // State snapshot round-trip + legacy channel documents without caption_cues.
    let snapshot = state.to_persist_json();
    assert_eq!(snapshot["channels"]["items"][0]["caption_cues"][0]["text"], "JSON cue");
    let restored = AppState::from_persist_json(&snapshot).unwrap();
    assert_eq!(restored.to_persist_json(), snapshot);
    let mut legacy = snapshot.clone();
    legacy["channels"]["items"][0]
        .as_object_mut()
        .unwrap()
        .remove("caption_cues");
    let loaded = AppState::from_persist_json(&legacy).unwrap();
    assert!(loaded.channels.get(1).unwrap().caption_cues.is_empty());
}

/* ------------------------------------------------------------------------- */
/* 5. Extended protocol commands (encoders, variants, program depth)          */
/* ------------------------------------------------------------------------- */

#[test]
fn protocol_extended_commands_cover_encoders_variants_and_program_depth() {
    let dir = temp_dir("protocol");
    let state_path = dir.join("state.json");
    let mut state = AppState::load_or_new(&state_path).unwrap();

    // ---- Encoders ----
    let added = command(&mut state, "AddEncoder", json!({"Name": "Main", "EncoderType": "hardware"}));
    assert_eq!(data_id(&[added.clone()]), 1);
    assert_eq!(added["data"]["Encoder"]["encoder_type"], "hardware");
    let bad = command(&mut state, "AddEncoder", json!({"Name": "  "}));
    assert_error(&bad, "empty");

    // Custom stream with real fields.
    let custom = command(
        &mut state,
        "AddEncoderStream",
        json!({
            "EncoderId": "1", "Name": "Custom 1080p", "VideoCodec": "h264", "VideoProfile": "high",
            "Width": 1920, "Height": 1080, "Framerate": 30, "VideoBitrateKbps": 5000,
            "RateControl": "cbr", "KeyframeInterval": 60,
            "AudioCodec": "aac", "AudioBitrateKbps": 128, "AudioSampleRate": 48000, "AudioChannels": 2
        }),
    );
    assert_eq!(custom["data"]["value"], "1", "{custom}");
    assert_eq!(custom["data"]["Stream"]["video_codec"], "h264");
    // Preset stream.
    let preset = command(
        &mut state,
        "AddEncoderStreamFromPreset",
        json!({"EncoderId": 1, "Preset": "AV1 1080p30"}),
    );
    assert_eq!(preset["data"]["value"], "2", "{preset}");
    assert_eq!(preset["data"]["Stream"]["video_codec"], "av1");
    // Validation errors.
    let bad = command(&mut state, "AddEncoderStream", json!({"EncoderId": 1, "Name": "Bad", "Width": 1919}));
    assert_error(&bad, "width");
    let bad = command(&mut state, "AddEncoderStreamFromPreset", json!({"EncoderId": 1, "Preset": "Nope"}));
    assert_error(&bad, "not found");
    let bad = command(&mut state, "AddEncoderStream", json!({"EncoderId": 99, "Name": "X"}));
    assert_error(&bad, "not found");

    let streams = command(&mut state, "GetEncoderStreams", json!({"EncoderId": 1}));
    assert_eq!(streams["data"]["Streams"].as_array().unwrap().len(), 2);
    let stream = command(&mut state, "GetEncoderStream", json!({"EncoderId": 1, "StreamId": "1"}));
    assert_eq!(stream["data"]["Stream"]["name"], "Custom 1080p");
    let updated = command(
        &mut state,
        "UpdateEncoderStream",
        json!({"EncoderId": 1, "StreamId": 1, "VideoCodec": "hevc", "VideoProfile": "main10", "AudioCodec": "ac3", "AudioChannels": 6}),
    );
    assert_eq!(updated["data"]["Stream"]["video_codec"], "hevc");
    assert_eq!(updated["data"]["Stream"]["video_profile"], "main10");
    assert_eq!(updated["data"]["Stream"]["audio_channels"], 6);
    let bad = command(&mut state, "UpdateEncoderStream", json!({"EncoderId": 1, "StreamId": 1, "AudioSampleRate": 12345}));
    assert_error(&bad, "audio_sample_rate");
    let copied = command(&mut state, "CopyEncoderStream", json!({"EncoderId": 1, "StreamId": 1}));
    assert_eq!(copied["data"]["Stream"]["name"], "Custom 1080p copy");
    assert_eq!(copied["data"]["value"], "3");
    let removed = command(&mut state, "RemoveEncoderStream", json!({"EncoderId": 1, "StreamId": 3}));
    assert_eq!(removed["data"]["value"], "3");
    let bad = command(&mut state, "RemoveEncoderStream", json!({"EncoderId": 1, "StreamId": 99}));
    assert_error(&bad, "not found");

    // All presets on a second encoder; duplicate attempt fails.
    let second = command(&mut state, "AddEncoder", json!({"Name": "Bulk"}));
    assert_eq!(data_id(&[second]), 2);
    let all = command(&mut state, "AddEncoderStreamFromAllPresets", json!({"EncoderId": 2}));
    assert_eq!(all["data"]["Added"], 8, "{all}");
    assert_eq!(all["data"]["Streams"].as_array().unwrap().len(), 8);
    let bad = command(&mut state, "AddEncoderStreamFromAllPresets", json!({"EncoderId": 2}));
    assert_error(&bad, "already used");
    let copied_encoder = command(&mut state, "CopyEncoder", json!({"EncoderId": 1}));
    assert_eq!(data_id(&[copied_encoder.clone()]), 3);
    assert_eq!(copied_encoder["data"]["Encoder"]["name"], "Main copy");
    assert_eq!(copied_encoder["data"]["Encoder"]["streams"].as_array().unwrap().len(), 2);
    let renamed = command(&mut state, "UpdateEncoder", json!({"EncoderId": 1, "Name": "Main A"}));
    assert_eq!(renamed["data"]["Encoder"]["name"], "Main A");
    let bad = command(&mut state, "UpdateEncoder", json!({"EncoderId": 1}));
    assert_error(&bad, "provide");
    let described = command(&mut state, "DescribeEncoder", json!({"EncoderId": 1}));
    assert_eq!(described["data"]["Name"], "Main A");
    let removed = command(&mut state, "RemoveEncoder", json!({"EncoderId": 3}));
    assert_eq!(removed["data"]["value"], "3");
    let list = command(&mut state, "GetEncoders", json!({}));
    assert_eq!(list["data"]["Encoders"].as_array().unwrap().len(), 2);
    assert_eq!(list["data"]["Presets"].as_array().unwrap().len(), 8);

    // ---- Package variants ----
    let (status, _) = route(&mut state, "POST", "/api/packages", r#"{"name":"Primary HLS","package_type":"hls"}"#);
    assert_eq!(status, 201);
    let added = command(
        &mut state,
        "AddPackageVariant",
        json!({"PackageId": "1", "Name": "1080p", "Rendition": "1080p", "VideoStream": "video-0", "AudioStream": "audio-0", "Config": {"playlist": "index.m3u8"}}),
    );
    assert_eq!(added["data"]["value"], "1", "{added}");
    assert_eq!(added["data"]["Variant"]["name"], "1080p");
    assert_eq!(added["data"]["Package"]["variants"].as_array().unwrap().len(), 1);
    let variant = command(&mut state, "GetPackageVariant", json!({"PackageId": 1, "VariantId": 1}));
    assert_eq!(variant["data"]["Variant"]["rendition"], "1080p");
    let variants = command(&mut state, "GetPackageVariants", json!({"PackageId": 1}));
    assert_eq!(variants["data"]["Variants"].as_array().unwrap().len(), 1);
    let described = command(&mut state, "DescribeVariant", json!({"PackageId": 1, "VariantId": 1}));
    assert_eq!(described["data"]["Name"], "1080p");
    let updated = command(
        &mut state,
        "UpdatePackageVariant",
        json!({"PackageId": 1, "VariantId": 1, "Name": "1080p HD", "Config": {"dvr": true}}),
    );
    assert_eq!(updated["data"]["Variant"]["name"], "1080p HD");
    assert_eq!(updated["data"]["Variant"]["rendition"], "1080p");
    assert_eq!(updated["data"]["Variant"]["config"]["dvr"], true);
    let copied = command(&mut state, "CopyPackageVariant", json!({"PackageId": 1, "VariantId": 1}));
    assert_eq!(copied["data"]["value"], "2");
    assert_eq!(copied["data"]["Variant"]["name"], "1080p HD copy");
    let removed = command(&mut state, "RemovePackageVariant", json!({"PackageId": 1, "VariantId": 2}));
    assert_eq!(removed["data"]["value"], "2");
    assert_eq!(removed["data"]["Package"]["variants"].as_array().unwrap().len(), 1);
    let bad = command(&mut state, "AddPackageVariant", json!({"PackageId": 1, "Name": ""}));
    assert_error(&bad, "empty");
    let bad = command(&mut state, "GetPackageVariant", json!({"PackageId": 1, "VariantId": 99}));
    assert_error(&bad, "not found");
    let copy_package = command(&mut state, "CopyPackage", json!({"PackageId": 1}));
    assert_eq!(copy_package["data"]["value"], "2");
    assert_eq!(copy_package["data"]["Package"]["variants"].as_array().unwrap().len(), 1);
    let got = command(&mut state, "GetPackage", json!({"PackageId": 1}));
    assert_eq!(got["data"]["Package"]["name"], "Primary HLS");

    // ---- Program depth ----
    let added = command(&mut state, "AddProgram", json!({"Name": "News", "Description": "Bulletin", "Renditions": ["1080p"]}));
    let program_id: u32 = added["data"]["value"].as_str().unwrap().parse().unwrap();
    assert_eq!(program_id, 1);
    let got = command(&mut state, "GetProgram", json!({"ProgramId": 1}));
    assert_eq!(got["data"]["Program"]["name"], "News");
    let copied_program = command(&mut state, "CopyProgram", json!({"ProgramId": 1}));
    assert_eq!(copied_program["data"]["value"], "2");
    assert_eq!(copied_program["data"]["Program"]["name"], "News copy");

    let added_rendition = command(
        &mut state,
        "AddRendition",
        json!({"ProgramId": 1, "Name": "720p", "AudioTracks": [{"Name": "Main", "Language": "EN", "Channels": 2, "Description": " Stereo "}]}),
    );
    assert_eq!(added_rendition["data"]["value"], "1", "{added_rendition}");
    assert_eq!(added_rendition["data"]["Rendition"]["name"], "720p");
    assert_eq!(added_rendition["data"]["Rendition"]["audio_tracks"][0]["name"], "Main");
    assert_eq!(added_rendition["data"]["Rendition"]["audio_tracks"][0]["language"], "en");
    let detail = command(&mut state, "GetRenditionDetail", json!({"ProgramId": 1, "RenditionIndex": 1}));
    assert_eq!(detail["data"]["Rendition"]["name"], "720p");
    let described = command(&mut state, "DescribeRendition", json!({"ProgramId": 1, "RenditionIndex": 0}));
    assert_eq!(described["data"]["Name"], "1080p");
    let updated = command(&mut state, "UpdateRendition", json!({"ProgramId": 1, "RenditionIndex": 1, "Name": "720p60"}));
    assert_eq!(updated["data"]["Rendition"]["name"], "720p60");
    let tracks = command(
        &mut state,
        "SetRenditionAudioTracks",
        json!({"ProgramId": 1, "RenditionIndex": 1, "AudioTracks": [{"name": "Stereo", "channels": 2}, {"name": "AD", "language": "en", "channels": 6}]}),
    );
    assert_eq!(tracks["data"]["AudioTracks"].as_array().unwrap().len(), 2);
    assert_eq!(tracks["data"]["Rendition"]["audio_tracks"][1]["channels"], 6);
    let bad = command(&mut state, "SetRenditionAudioTracks", json!({"ProgramId": 1, "RenditionIndex": 1, "AudioTracks": [{"name": ""}]}));
    assert_error(&bad, "empty");

    let segment = command(&mut state, "AddRenditionSegment", json!({"ProgramId": 1, "RenditionIndex": 1, "Name": "Opening"}));
    assert_eq!(segment["data"]["value"], "0");
    let segment2 = command(&mut state, "AddRenditionSegment", json!({"ProgramId": 1, "RenditionIndex": 1, "Name": "Interview"}));
    assert_eq!(segment2["data"]["value"], "1");
    let updated_segment = command(&mut state, "UpdateRenditionSegment", json!({"ProgramId": 1, "RenditionIndex": 1, "SegmentIndex": 0, "Name": "Opening Titles"}));
    assert_eq!(updated_segment["data"]["Segment"]["name"], "Opening Titles");

    // Materials.
    let material = command(
        &mut state,
        "AddSegmentMaterial",
        json!({"ProgramId": 1, "RenditionIndex": 1, "SegmentIndex": 0, "Name": "Camera 1", "Kind": "image", "Resource": "cam1.png", "X": 5, "Y": 6, "Width": 40, "Height": 30, "Opacity": 1, "Z": 0}),
    );
    assert_eq!(material["data"]["value"], "0", "{material}");
    assert_eq!(material["data"]["Material"]["name"], "Camera 1");
    assert_eq!(material["data"]["Material"]["x"], 5);
    let material2 = command(
        &mut state,
        "AddSegmentMaterial",
        json!({"ProgramId": 1, "RenditionIndex": 1, "SegmentIndex": 0, "Material": {"name": "Camera 2", "kind": "video", "resource": "cam2.mp4", "x": 50.0, "y": 10.0, "width": 30.0, "height": 30.0, "opacity": 0.8, "z": 1}}),
    );
    assert_eq!(material2["data"]["value"], "1");
    let updated_material = command(
        &mut state,
        "UpdateSegmentMaterial",
        json!({"ProgramId": 1, "RenditionIndex": 1, "SegmentIndex": 0, "MaterialIndex": 0, "Label": "CAM 1", "X": 12}),
    );
    assert_eq!(updated_material["data"]["Material"]["label"], "CAM 1");
    assert_eq!(updated_material["data"]["Material"]["x"], 12);
    assert_eq!(updated_material["data"]["Material"]["name"], "Camera 1");
    let reordered = command(&mut state, "ReorderSegmentMaterials", json!({"ProgramId": 1, "RenditionIndex": 1, "SegmentIndex": 0, "From": 0, "To": 1}));
    assert_eq!(reordered["data"]["Materials"][0]["name"], "Camera 2");
    assert_eq!(reordered["data"]["Materials"][1]["name"], "Camera 1");
    let reordered = command(&mut state, "ReorderSegmentMaterials", json!({"ProgramId": 1, "RenditionIndex": 1, "SegmentIndex": 0, "Order": [1, 0]}));
    assert_eq!(reordered["data"]["Materials"][0]["name"], "Camera 1");
    let bad = command(&mut state, "ReorderSegmentMaterials", json!({"ProgramId": 1, "RenditionIndex": 1, "SegmentIndex": 0, "Order": [0, 0]}));
    assert_error(&bad, "exactly once");
    let removed_material = command(&mut state, "RemoveSegmentMaterial", json!({"ProgramId": 1, "RenditionIndex": 1, "SegmentIndex": 0, "MaterialIndex": 1}));
    assert_eq!(removed_material["data"]["value"], "1");
    let bad = command(&mut state, "RemoveSegmentMaterial", json!({"ProgramId": 1, "RenditionIndex": 1, "SegmentIndex": 0, "MaterialIndex": 9}));
    assert_error(&bad, "out of range");

    // Trigger conditions.
    let started = command(
        &mut state,
        "SetSegmentStartCondition",
        json!({"ProgramId": 1, "RenditionIndex": 1, "SegmentIndex": 0, "Condition": {"Type": "time", "Value": "0", "OffsetMs": 500}}),
    );
    assert_eq!(started["data"]["Segment"]["start_condition"]["type"], "time");
    assert_eq!(started["data"]["Segment"]["start_condition"]["value"], "0");
    assert_eq!(started["data"]["Segment"]["start_condition"]["offset_ms"], 500);
    assert_eq!(started["data"]["Segment"]["end_condition"]["type"], "manual");
    let ended = command(
        &mut state,
        "SetSegmentEndCondition",
        json!({"ProgramId": 1, "RenditionIndex": 1, "SegmentIndex": 0, "Type": "gpio", "Value": "gpio:2", "OffsetMs": 0}),
    );
    assert_eq!(ended["data"]["Segment"]["end_condition"]["type"], "gpio");
    assert_eq!(ended["data"]["Segment"]["end_condition"]["value"], "gpio:2");
    let bad = command(&mut state, "SetSegmentStartCondition", json!({"ProgramId": 1, "RenditionIndex": 1, "SegmentIndex": 0, "Condition": {"Type": ""}}));
    assert_error(&bad, "type");

    // Active segment + prioritize segments.
    let active = command(&mut state, "SetActiveSegmentCommand", json!({"ProgramId": 1, "RenditionIndex": 1, "SegmentIndex": 1}));
    assert_eq!(active["data"]["Active"]["segment_index"], 1);
    assert_eq!(active["data"]["Program"]["renditions"][1]["segments"][0]["active"], false);
    assert_eq!(active["data"]["Program"]["renditions"][1]["segments"][1]["active"], true);
    let prioritized = command(&mut state, "PrioritizeRenditionSegments", json!({"ProgramId": 1, "RenditionIndex": 1, "Order": [1, 0]}));
    assert_eq!(prioritized["data"]["Segments"][0]["name"], "Interview");
    assert_eq!(prioritized["data"]["Segments"][1]["name"], "Opening Titles");
    let prioritized = command(&mut state, "PrioritizeRenditionSegments", json!({"ProgramId": 1, "RenditionIndex": 1, "From": 0, "To": 1}));
    assert_eq!(prioritized["data"]["Segments"][0]["name"], "Opening Titles");

    // Copy / remove rendition + segment.
    let copied_rendition = command(&mut state, "CopyRendition", json!({"ProgramId": 1, "RenditionIndex": 1}));
    assert_eq!(copied_rendition["data"]["value"], "2");
    assert_eq!(copied_rendition["data"]["Rendition"]["name"], "720p60 copy");
    assert_eq!(copied_rendition["data"]["Rendition"]["segments"].as_array().unwrap().len(), 2);
    let removed_segment = command(&mut state, "RemoveRenditionSegment", json!({"ProgramId": 1, "RenditionIndex": 2, "SegmentIndex": 0}));
    assert_eq!(removed_segment["data"]["value"], "0");
    let removed_rendition = command(&mut state, "RemoveRendition", json!({"ProgramId": 1, "RenditionIndex": 2}));
    assert_eq!(removed_rendition["data"]["value"], "2");
    let bad = command(&mut state, "RemoveRendition", json!({"ProgramId": 1, "RenditionIndex": 9}));
    assert_error(&bad, "out of range");
    let bad = command(&mut state, "GetProgram", json!({"ProgramId": 99}));
    assert_error(&bad, "not found");

    // Persistence: mutating extended commands saved state; reload sees it all.
    let reloaded = AppState::load_or_new(&state_path).unwrap();
    let mut reloaded = reloaded;
    let encoders = command(&mut reloaded, "GetEncoders", json!({}));
    assert_eq!(encoders["data"]["Encoders"].as_array().unwrap().len(), 2);
    assert_eq!(encoders["data"]["Encoders"][0]["name"], "Main A");
    assert_eq!(encoders["data"]["Encoders"][0]["streams"][0]["video_codec"], "hevc");
    let variants = command(&mut reloaded, "GetPackageVariants", json!({"PackageId": 1}));
    assert_eq!(variants["data"]["Variants"][0]["name"], "1080p HD");
    let program = command(&mut reloaded, "GetProgram", json!({"ProgramId": 1}));
    let rendition = &program["data"]["Program"]["renditions"][1];
    assert_eq!(rendition["name"], "720p60");
    assert_eq!(rendition["audio_tracks"].as_array().unwrap().len(), 2);
    let seg0 = &rendition["segments"][0];
    assert_eq!(seg0["name"], "Opening Titles");
    assert_eq!(seg0["start_condition"]["type"], "time");
    assert_eq!(seg0["end_condition"]["value"], "gpio:2");
    assert_eq!(seg0["materials"].as_array().unwrap().len(), 1);
    assert_eq!(seg0["materials"][0]["label"], "CAM 1");

    let _ = fs::remove_dir_all(&dir);
}
