//! Final gap-fill coverage:
//! - IANA timezone/DST recurrence (spring-forward gaps, fall-back overlaps)
//! - monthly modes: nth weekday (incl. 5th / last), all matching weekdays, leap day
//! - real login/session tokens, role/ApiAccess enforcement, logout, password change
//! - caption export endpoints (SCC / WebVTT / SRT) and sanitized STYLE subset
//! - QR numeric/alphanumeric mode over HTTP (known vectors live in src/qr.rs)
//! - embedded vendored preview players and new UI controls

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use ocstream::http::{
    route, route_http_with_headers, route_with_token, AppState, HttpResponse, ResponseBody,
};
use ocstream::protocol::handle_command;
use ocstream::store::ScheduledChannel;
use ocstream::users::{self, UNAUTHORIZED_BODY};
use ocstream::ui;
use serde_json::{json, Value};

static COUNTER: AtomicU32 = AtomicU32::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "ocstream-final-{tag}-{}-{stamp}-{n}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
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

fn create_channel(state: &mut AppState, name: &str) -> u32 {
    let (status, value) = route(
        state,
        "POST",
        "/api/channels",
        &json!({"name": name, "source": "testsrc://1"}).to_string(),
    );
    assert_eq!(status, 201, "{value}");
    value["id"].as_u64().unwrap() as u32
}

fn http_with_headers(
    state: &mut AppState,
    method: &str,
    path: &str,
    body: &str,
    headers: &[(&str, &str)],
) -> HttpResponse {
    let owned: Vec<(String, String)> = headers
        .iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect();
    route_http_with_headers(state, method, path, body, &owned)
}

/* ------------------------------------------------------------------------- */
/* 1. IANA timezone / DST recurrence                                          */
/* ------------------------------------------------------------------------- */

#[test]
fn iana_timezone_handles_spring_forward_and_fall_back_across_dst() {
    // America/New_York: 2024-03-10 02:00 EST -> 03:00 EDT (spring forward).
    let mut daily = ScheduledChannel::new(1, 1, utc_ms(2024, 3, 9, 14, 0), None);
    assert_eq!(daily.tz_offset_minutes, 0, "legacy offset field untouched");
    daily.recurrence = "daily".into();
    daily.timezone = Some("America/New_York".into());
    daily.time_start = Some("09:00".into());
    daily.time_end = Some("11:00".into());
    daily.validate_event().unwrap();
    // 2024-03-09 09:00 EST = 14:00 UTC; next day 09:00 EDT = 13:00 UTC (23h later).
    assert_eq!(
        daily.next_occurrence_after(utc_ms(2024, 3, 9, 14, 0)),
        Some(utc_ms(2024, 3, 10, 13, 0))
    );
    // Window end 11:00 EDT = 15:00 UTC (not 16:00 as a fixed -5h offset would give).
    assert_eq!(
        daily.window_end_ms(utc_ms(2024, 3, 10, 13, 0)),
        Some(utc_ms(2024, 3, 10, 15, 0))
    );
    // Following day stays on EDT: 09:00 EDT = 13:00 UTC.
    assert_eq!(
        daily.next_occurrence_after(utc_ms(2024, 3, 10, 13, 0)),
        Some(utc_ms(2024, 3, 11, 13, 0))
    );

    // Spring-forward gap: a daily 02:30 event does not exist on 2024-03-10;
    // it resolves to the first valid instant after the gap (03:00 EDT = 07:00 UTC).
    let mut gap = ScheduledChannel::new(2, 1, utc_ms(2024, 3, 8, 7, 30), None);
    gap.recurrence = "daily".into();
    gap.timezone = Some("America/New_York".into());
    gap.time_start = Some("02:30".into());
    gap.time_end = Some("03:15".into());
    gap.validate_event().unwrap();
    // 2024-03-08 02:30 EST = 07:30 UTC.
    assert_eq!(gap.normalized_occurrence_start(), utc_ms(2024, 3, 8, 7, 30));
    // From 2024-03-10 06:00 UTC (01:00 EST) the next occurrence is 07:00 UTC.
    assert_eq!(
        gap.next_occurrence_after(utc_ms(2024, 3, 10, 6, 0)),
        Some(utc_ms(2024, 3, 10, 7, 0))
    );
    // A start stored on the gap day at 03:00 EDT normalizes back to 02:30 -> 03:00 EDT.
    let gap_day = ScheduledChannel::new(3, 1, utc_ms(2024, 3, 10, 7, 0), None);
    let gap_day = ScheduledChannel {
        recurrence: "daily".into(),
        timezone: Some("America/New_York".into()),
        time_start: Some("02:30".into()),
        time_end: Some("03:15".into()),
        ..gap_day
    };
    // Keep month_day irrelevant for daily; validate zone/ordinal fields.
    gap_day.validate_event().unwrap();
    assert_eq!(gap_day.normalized_occurrence_start(), utc_ms(2024, 3, 10, 7, 0));
    // Window 02:30-03:15: end 03:15 EDT = 07:15 UTC.
    assert_eq!(
        gap_day.window_end_ms(utc_ms(2024, 3, 10, 7, 0)),
        Some(utc_ms(2024, 3, 10, 7, 15))
    );

    // Fall back: 2024-11-03 02:00 EDT -> 01:00 EST (01:00-01:59 repeats).
    let mut fall = ScheduledChannel::new(4, 1, utc_ms(2024, 11, 2, 13, 0), None);
    fall.recurrence = "daily".into();
    fall.timezone = Some("America/New_York".into());
    fall.time_start = Some("09:00".into());
    fall.time_end = Some("10:00".into());
    fall.validate_event().unwrap();
    // 2024-11-02 09:00 EDT = 13:00 UTC; 2024-11-03 09:00 EST = 14:00 UTC.
    assert_eq!(
        fall.next_occurrence_after(utc_ms(2024, 11, 2, 13, 0)),
        Some(utc_ms(2024, 11, 3, 14, 0))
    );
    assert_eq!(
        fall.window_end_ms(utc_ms(2024, 11, 3, 14, 0)),
        Some(utc_ms(2024, 11, 3, 15, 0))
    );

    // Ambiguous fall-back wall time 01:30: occurrence start uses the earliest
    // instant (05:30 UTC, 01:30 EDT); the window end 01:45 uses the later one
    // (06:45 UTC, 01:45 EST) so the window covers the repeated local hour.
    let ambiguous_start = utc_ms(2024, 11, 3, 6, 30); // 01:30 EST (second occurrence)
    let mut ambiguous = ScheduledChannel::new(5, 1, ambiguous_start, None);
    ambiguous.recurrence = "daily".into();
    ambiguous.timezone = Some("America/New_York".into());
    ambiguous.time_start = Some("01:30".into());
    ambiguous.time_end = Some("01:45".into());
    ambiguous.validate_event().unwrap();
    assert_eq!(
        ambiguous.normalized_occurrence_start(),
        utc_ms(2024, 11, 3, 5, 30),
        "earliest 01:30 EDT"
    );
    assert_eq!(
        ambiguous.window_end_ms(utc_ms(2024, 11, 3, 5, 30)),
        Some(utc_ms(2024, 11, 3, 6, 45)),
        "latest 01:45 EST"
    );
    // From 06:00 UTC (01:00 EST) the day's occurrence 05:30 UTC already passed,
    // so the next occurrence is 2024-11-04 01:30 EST = 06:30 UTC.
    assert_eq!(
        ambiguous.next_occurrence_after(utc_ms(2024, 11, 3, 6, 0)),
        Some(utc_ms(2024, 11, 4, 6, 30))
    );

    // JSON round trip keeps timezone; legacy documents without it use tz_offset_minutes.
    let json = daily.to_json();
    assert_eq!(json["timezone"], "America/New_York");
    assert_eq!(ScheduledChannel::from_json(&json).unwrap(), daily);
    let legacy = ScheduledChannel::from_json(&json!({
        "id": 1, "channel_id": 1, "start_ms": utc_ms(2024, 1, 1, 1, 0), "fired": false,
        "tz_offset_minutes": 480
    }))
    .unwrap();
    assert_eq!(legacy.timezone, None);
    assert_eq!(legacy.local_day_of_ms(utc_ms(2024, 1, 1, 1, 0)), days_from_civil(2024, 1, 1));
    // Invalid timezone strings are rejected on load and validation.
    assert!(ScheduledChannel::from_json(&json!({
        "id": 1, "channel_id": 1, "start_ms": 1, "fired": false, "timezone": "Mars/Phobos"
    }))
    .is_err());
    let mut bad = daily.clone();
    bad.timezone = Some("America/Not_A_City".into());
    assert!(bad.validate_event().is_err());
}

#[test]
fn timezone_schedules_over_http_tick_and_invalid_zone_rejected() {
    let dir = temp_dir("tz-http");
    let state_path = dir.join("state.json");
    let mut state = AppState::new().with_state_path(&state_path);
    let channel = create_channel(&mut state, "TzDst");
    // Daily 09:00-10:00 America/New_York starting 2024-03-09 09:00 EST (14:00 UTC).
    let (status, value) = route(
        &mut state,
        "POST",
        "/api/schedules",
        &json!({
            "channel_id": channel,
            "start_ms": utc_ms(2024, 3, 9, 14, 0),
            "recurrence": "daily",
            "timezone": "America/New_York",
            "time_start": "09:00",
            "time_end": "10:00",
            "title": "NY morning"
        })
        .to_string(),
    );
    assert_eq!(status, 201, "{value}");
    assert_eq!(value["schedule"]["timezone"], "America/New_York");
    assert_eq!(value["schedule"]["monthly_mode"], "anchor_day");
    let schedule_id = value["id"].as_u64().unwrap();

    // Invalid timezone is rejected without storing or allocating an id.
    let before = state.schedules.len();
    let (status, value) = route(
        &mut state,
        "POST",
        "/api/schedules",
        &json!({"channel_id": channel, "start_ms": 1000, "recurrence": "daily", "timezone": "Mars/Phobos"}).to_string(),
    );
    assert_eq!(status, 400, "{value}");
    assert!(value["error"].as_str().unwrap().contains("timezone"));
    assert_eq!(state.schedules.len(), before);
    let (status, _) = route(
        &mut state,
        "POST",
        "/api/schedules",
        &json!({"channel_id": channel, "start_ms": 1000, "timezone": 5}).to_string(),
    );
    assert_eq!(status, 400);

    // 2024-03-09 09:05 EST = 14:05 UTC: inside the local window, channel starts
    // and the schedule re-arms across the DST change on 2024-03-10 09:00 EDT
    // (13:00 UTC, 23 hours later instead of 24).
    let (status, tick) = route(
        &mut state,
        "POST",
        "/api/schedules/tick",
        &json!({"now_ms": utc_ms(2024, 3, 9, 14, 5)}).to_string(),
    );
    assert_eq!(status, 200, "{tick}");
    assert!(tick["started"].as_array().unwrap().contains(&json!(channel)), "{tick}");
    let sched = state
        .schedules
        .iter()
        .find(|s| s.id == schedule_id as u32)
        .unwrap()
        .clone();
    // Re-arms on the next matching local occurrence: 2024-03-10 09:00 EDT = 13:00 UTC.
    assert_eq!(sched.start_ms, utc_ms(2024, 3, 10, 13, 0));
    assert_eq!(sched.timezone.as_deref(), Some("America/New_York"));

    // A fresh daily schedule for 09:00-10:00 New York also fires on 2024-03-10
    // at 09:05 EDT (13:05 UTC) after the spring-forward transition.
    let channel_dst = create_channel(&mut state, "TzDstAfter");
    let (status, value) = route(
        &mut state,
        "POST",
        "/api/schedules",
        &json!({
            "channel_id": channel_dst,
            "start_ms": utc_ms(2024, 3, 10, 13, 0),
            "recurrence": "daily",
            "timezone": "America/New_York",
            "time_start": "09:00",
            "time_end": "10:00"
        })
        .to_string(),
    );
    assert_eq!(status, 201, "{value}");
    let (_, tick) = route(
        &mut state,
        "POST",
        "/api/schedules/tick",
        &json!({"now_ms": utc_ms(2024, 3, 10, 13, 5)}).to_string(),
    );
    assert!(tick["started"].as_array().unwrap().contains(&json!(channel_dst)), "{tick}");

    // State file contains the IANA name (not only a numeric offset) and reloads.
    let on_disk: Value = serde_json::from_str(&fs::read_to_string(&state_path).unwrap()).unwrap();
    assert_eq!(on_disk["schedules"][0]["timezone"], "America/New_York");
    let loaded = AppState::load_or_new(&state_path).unwrap();
    assert_eq!(loaded.schedules[0], sched);

    // Protocol aliases: AddSchedule with Timezone and UpdateSchedule changing zone recomputes month_day.
    let (status, _) = route(
        &mut state,
        "POST",
        "/api/schedules",
        &json!({
            "channel_id": channel, "start_ms": utc_ms(2024, 1, 31, 22, 0),
            "recurrence": "monthly", "timezone": "UTC"
        })
        .to_string(),
    );
    assert_eq!(status, 201);
    let monthly_id = state.schedules.last().unwrap().id;
    // 2024-01-31 22:00 UTC is Feb 1 in Asia/Tokyo (+9): changing the zone with
    // the same start instant re-derives the local anchor day to 1.
    let (status, value) = route(
        &mut state,
        "POST",
        &format!("/api/schedules/{monthly_id}"),
        &json!({"timezone": "Asia/Tokyo"}).to_string(),
    );
    assert_eq!(status, 200, "{value}");
    assert_eq!(value["schedule"]["timezone"], "Asia/Tokyo");
    assert_eq!(value["schedule"]["month_day"], 1);
    let _ = fs::remove_dir_all(&dir);
}

/* ------------------------------------------------------------------------- */
/* 2. Monthly recurrence modes                                                */
/* ------------------------------------------------------------------------- */

fn monthly(start_ms: u64, mode: &str, ordinal: Option<i8>, weekdays: Vec<u8>) -> ScheduledChannel {
    let mut schedule = ScheduledChannel::new(1, 1, start_ms, None);
    schedule.recurrence = "monthly".into();
    schedule.monthly_mode = mode.into();
    schedule.ordinal = ordinal;
    schedule.weekdays = weekdays;
    schedule
}

#[test]
fn monthly_modes_cover_nth_weekday_fifth_last_leap_and_all_matching_weekdays() {
    let jan1 = utc_ms(2024, 1, 1, 9, 0); // Monday

    // nth_weekday: 2nd Tuesday of each month (Jan 9, Feb 13, Mar 12 2024).
    let second_tuesday = monthly(jan1, "nth_weekday", Some(2), vec![2]);
    assert_eq!(second_tuesday.next_occurrence_after(jan1), Some(utc_ms(2024, 1, 9, 9, 0)));
    assert_eq!(
        second_tuesday.next_occurrence_after(utc_ms(2024, 1, 9, 9, 0)),
        Some(utc_ms(2024, 2, 13, 9, 0))
    );
    assert_eq!(
        second_tuesday.next_occurrence_after(utc_ms(2024, 2, 13, 9, 0)),
        Some(utc_ms(2024, 3, 12, 9, 0))
    );

    // 5th Friday: only months with five Fridays match (Mar 29, May 31, Aug 30, Nov 29 2024).
    let fifth_friday = monthly(jan1, "nth_weekday", Some(5), vec![5]);
    assert_eq!(fifth_friday.next_occurrence_after(jan1), Some(utc_ms(2024, 3, 29, 9, 0)));
    assert_eq!(
        fifth_friday.next_occurrence_after(utc_ms(2024, 3, 29, 9, 0)),
        Some(utc_ms(2024, 5, 31, 9, 0))
    );
    assert_eq!(
        fifth_friday.next_occurrence_after(utc_ms(2024, 5, 31, 9, 0)),
        Some(utc_ms(2024, 8, 30, 9, 0))
    );
    // A bounded range with no fifth Friday in the remaining months returns None.
    let mut bounded = fifth_friday.clone();
    bounded.end_ms = Some(utc_ms(2024, 4, 30, 23, 59));
    assert_eq!(bounded.next_occurrence_after(utc_ms(2024, 3, 29, 9, 0)), None);

    // Last Friday (negative ordinal -1): Jan 26, Feb 23, Mar 29 2024.
    let last_friday = monthly(jan1, "nth_weekday", Some(-1), vec![5]);
    assert_eq!(last_friday.next_occurrence_after(jan1), Some(utc_ms(2024, 1, 26, 9, 0)));
    assert_eq!(
        last_friday.next_occurrence_after(utc_ms(2024, 1, 26, 9, 0)),
        Some(utc_ms(2024, 2, 23, 9, 0))
    );
    assert_eq!(
        last_friday.next_occurrence_after(utc_ms(2024, 2, 23, 9, 0)),
        Some(utc_ms(2024, 3, 29, 9, 0))
    );

    // Empty weekday list in nth_weekday uses the start date's weekday (Monday).
    let mut monday_third = monthly(jan1, "nth_weekday", Some(3), Vec::new());
    // 3rd Monday of Jan 2024 = Jan 15.
    assert_eq!(monday_third.next_occurrence_after(jan1), Some(utc_ms(2024, 1, 15, 9, 0)));
    // Changing start date changes the implicit weekday: 2024-01-02 is Tuesday,
    // so the 1st Tuesday after Jan 2 is Feb 6 (Jan 2 09:00 is not strictly after).
    monday_third.start_ms = utc_ms(2024, 1, 2, 9, 0);
    monday_third.ordinal = Some(1);
    assert_eq!(
        monday_third.next_occurrence_after(utc_ms(2024, 1, 2, 9, 0)),
        Some(utc_ms(2024, 2, 6, 9, 0))
    );

    // all_matching_weekdays: every Monday and Wednesday.
    let mon_wed = monthly(jan1, "all_matching_weekdays", None, vec![1, 3]);
    assert_eq!(mon_wed.next_occurrence_after(jan1), Some(utc_ms(2024, 1, 3, 9, 0)));
    assert_eq!(
        mon_wed.next_occurrence_after(utc_ms(2024, 1, 3, 9, 0)),
        Some(utc_ms(2024, 1, 8, 9, 0))
    );
    assert_eq!(
        mon_wed.first_occurrence_at_or_after(jan1),
        Some(utc_ms(2024, 1, 1, 9, 0)),
        "inclusive search keeps a matching start occurrence"
    );

    // Legacy anchor day (anchor_day) clamps month ends and handles leap years.
    let mut month_end = monthly(utc_ms(2024, 1, 31, 9, 0), "anchor_day", None, Vec::new());
    month_end.month_day = Some(31);
    assert_eq!(
        month_end.next_occurrence_after(utc_ms(2024, 1, 31, 9, 0)),
        Some(utc_ms(2024, 2, 29, 9, 0)),
        "leap year Feb clamps day 31 to Feb 29"
    );
    assert_eq!(
        month_end.next_occurrence_after(utc_ms(2024, 2, 29, 9, 0)),
        Some(utc_ms(2024, 3, 31, 9, 0))
    );
    assert_eq!(
        month_end.next_occurrence_after(utc_ms(2024, 3, 31, 9, 0)),
        Some(utc_ms(2024, 4, 30, 9, 0))
    );
    let mut non_leap = monthly(utc_ms(2025, 1, 31, 9, 0), "anchor_day", None, Vec::new());
    non_leap.month_day = Some(31);
    assert_eq!(
        non_leap.next_occurrence_after(utc_ms(2025, 1, 31, 9, 0)),
        Some(utc_ms(2025, 2, 28, 9, 0)),
        "non-leap Feb clamps day 31 to Feb 28"
    );
    // Anchor day 29: Feb 29 in 2024, Feb 28 in 2025.
    let mut day29 = monthly(utc_ms(2024, 1, 29, 9, 0), "anchor_day", None, Vec::new());
    day29.month_day = Some(29);
    assert_eq!(
        day29.next_occurrence_after(utc_ms(2024, 1, 29, 9, 0)),
        Some(utc_ms(2024, 2, 29, 9, 0))
    );
    day29.start_ms = utc_ms(2025, 1, 29, 9, 0);
    assert_eq!(
        day29.next_occurrence_after(utc_ms(2025, 1, 29, 9, 0)),
        Some(utc_ms(2025, 2, 28, 9, 0))
    );

    // Validation: nth_weekday allows at most one weekday; all_matching needs one;
    // ordinal must be in -5..=-1 or 1..=5; monthly_mode must be known.
    let mut bad = monthly(jan1, "nth_weekday", Some(1), vec![1, 2]);
    assert!(bad.validate_event().is_err());
    bad = monthly(jan1, "all_matching_weekdays", None, Vec::new());
    assert!(bad.validate_event().is_err());
    for ordinal in [0i8, 6, -6] {
        let mut candidate = monthly(jan1, "nth_weekday", None, vec![1]);
        candidate.ordinal = Some(ordinal);
        assert!(candidate.validate_event().is_err(), "ordinal {ordinal}");
    }
    let mut unknown = monthly(jan1, "weekly_ish", None, vec![1]);
    unknown.monthly_mode = "weekly_ish".into();
    assert!(unknown.validate_event().is_err());
    for (text, expected) in [
        ("anchor_day", "anchor_day"),
        ("anchor", "anchor_day"),
        ("nth_weekday", "nth_weekday"),
        ("nth", "nth_weekday"),
        ("all_matching_weekdays", "all_matching_weekdays"),
        ("all", "all_matching_weekdays"),
    ] {
        assert_eq!(
            ocstream::store::parse_monthly_mode_value(&json!(text)).unwrap(),
            expected
        );
    }
    assert!(ocstream::store::parse_monthly_mode_value(&json!("yearly")).is_err());
    assert_eq!(ocstream::store::parse_ordinal_value(&json!(-5)).unwrap(), -5);
    assert!(ocstream::store::parse_ordinal_value(&json!(0)).is_err());

    // JSON round trip + legacy default.
    let json = second_tuesday.to_json();
    assert_eq!(json["monthly_mode"], "nth_weekday");
    assert_eq!(json["ordinal"], 2);
    assert_eq!(ScheduledChannel::from_json(&json).unwrap(), second_tuesday);
    let legacy = ScheduledChannel::from_json(&json!({
        "id": 1, "channel_id": 1, "start_ms": jan1, "fired": false, "recurrence": "monthly"
    }))
    .unwrap();
    assert_eq!(legacy.monthly_mode, "anchor_day");
    assert_eq!(legacy.ordinal, None);
    assert_eq!(legacy.month_day, Some(1));
}

#[test]
fn monthly_modes_over_http_and_protocol_persist() {
    let dir = temp_dir("monthly");
    let state_path = dir.join("state.json");
    let mut state = AppState::new().with_state_path(&state_path);
    let channel = create_channel(&mut state, "MonthlyModes");
    // 2024-01-01 09:00 New York = 14:00 UTC (EST).
    let (status, value) = route(
        &mut state,
        "POST",
        "/api/schedules",
        &json!({
            "channel_id": channel,
            "start_ms": utc_ms(2024, 1, 1, 14, 0),
            "recurrence": "monthly",
            "monthly_mode": "nth_weekday",
            "weekdays": [5],
            "ordinal": 5,
            "timezone": "America/New_York",
            "time_start": "09:00",
            "time_end": "10:00",
            "title": "5th Friday"
        })
        .to_string(),
    );
    assert_eq!(201, status, "{value}");
    assert_eq!(value["schedule"]["monthly_mode"], "nth_weekday");
    assert_eq!(value["schedule"]["ordinal"], 5);
    assert_eq!(value["schedule"]["weekdays"], json!([5]));
    let id = value["id"].as_u64().unwrap();
    let stored = state.schedules.iter().find(|s| s.id == id as u32).unwrap().clone();
    // 5th Friday March 2024 is Mar 29 09:00 EDT = 13:00 UTC.
    assert_eq!(stored.next_occurrence_after(stored.start_ms), Some(utc_ms(2024, 3, 29, 13, 0)));

    // Invalid combinations return 400.
    let (status, value) = route(
        &mut state,
        "POST",
        "/api/schedules",
        &json!({
            "channel_id": channel, "start_ms": utc_ms(2024, 1, 1, 14, 0),
            "recurrence": "monthly", "monthly_mode": "nth_weekday", "weekdays": [1, 2], "ordinal": 1
        })
        .to_string(),
    );
    assert_eq!(status, 400, "{value}");
    assert!(value["error"].as_str().unwrap().contains("nth_weekday"));
    let (status, _) = route(
        &mut state,
        "POST",
        "/api/schedules",
        &json!({
            "channel_id": channel, "start_ms": 1000,
            "recurrence": "monthly", "monthly_mode": "all_matching_weekdays", "weekdays": []
        })
        .to_string(),
    );
    assert_eq!(status, 400);
    let (status, _) = route(
        &mut state,
        "POST",
        "/api/schedules",
        &json!({
            "channel_id": channel, "start_ms": 1000,
            "recurrence": "monthly", "monthly_mode": "nth_weekday", "weekdays": [1], "ordinal": 0
        })
        .to_string(),
    );
    assert_eq!(status, 400);
    let (status, _) = route(
        &mut state,
        "POST",
        "/api/schedules",
        &json!({
            "channel_id": channel, "start_ms": 1000,
            "recurrence": "monthly", "monthly_mode": "bogus"
        })
        .to_string(),
    );
    assert_eq!(status, 400);

    // Update route switches to all_matching_weekdays.
    let (status, value) = route(
        &mut state,
        "POST",
        &format!("/api/schedules/{id}"),
        &json!({"monthly_mode": "all_matching_weekdays", "weekdays": [1, 3], "ordinal": null}).to_string(),
    );
    assert_eq!(status, 200, "{value}");
    assert_eq!(value["schedule"]["monthly_mode"], "all_matching_weekdays");
    assert_eq!(value["schedule"]["ordinal"], Value::Null);
    assert_eq!(value["schedule"]["weekdays"], json!([1, 3]));

    // Protocol AddSchedule aliases MonthlyMode / Ordinal / Timezone.
    let request = json!({
        "command": "AddSchedule",
        "identifier": "monthly-1",
        "data": {
            "ChannelId": channel,
            "StartMs": utc_ms(2024, 1, 1, 14, 0),
            "Recurrence": "Monthly",
            "Weekdays": [2],
            "MonthlyMode": "nth_weekday",
            "Ordinal": -1,
            "Timezone": "America/New_York",
            "Title": "Last Tuesday"
        }
    });
    let replies = handle_command(&mut state, &request.to_string());
    assert_eq!(replies.len(), 1, "{replies:?}");
    let schedule = &replies[0]["data"]["schedule"];
    assert_eq!(schedule["monthly_mode"], "nth_weekday");
    assert_eq!(schedule["ordinal"], -1);
    assert_eq!(schedule["timezone"], "America/New_York");
    assert_eq!(schedule["recurrence"], "monthly");
    let proto_id = replies[0]["data"]["value"].as_str().unwrap().to_string();

    // Persist and reload both HTTP + protocol schedules.
    let on_disk: Value = serde_json::from_str(&fs::read_to_string(&state_path).unwrap()).unwrap();
    let saved = on_disk["schedules"].as_array().unwrap();
    let saved_http = saved.iter().find(|s| s["id"] == json!(id)).unwrap();
    assert_eq!(saved_http["monthly_mode"], "all_matching_weekdays");
    assert_eq!(saved_http["ordinal"], Value::Null);
    let saved_proto = saved
        .iter()
        .find(|s| s["id"].as_u64().map(|n| n.to_string()).as_deref() == Some(proto_id.as_str()))
        .unwrap();
    assert_eq!(saved_proto["monthly_mode"], "nth_weekday");
    assert_eq!(saved_proto["ordinal"], -1);
    let loaded = AppState::load_or_new(&state_path).unwrap();
    assert_eq!(loaded.schedules, state.schedules);
    let _ = fs::remove_dir_all(&dir);
}

/* ------------------------------------------------------------------------- */
/* 3. Real auth: server-side login sessions, roles, logout, password change   */
/* ------------------------------------------------------------------------- */

fn login(state: &mut AppState, username: &str, password: &str, remember: bool) -> (u16, Value) {
    let body = json!({"username": username, "password": password, "remember": remember}).to_string();
    let response = http_with_headers(state, "POST", "/api/login", &body, &[]);
    match response.body {
        ResponseBody::Json(value) => (response.status, value),
        other => panic!("unexpected login body {other:?}"),
    }
}

#[test]
fn real_login_session_tokens_roles_logout_password_and_demo_fallback() {
    let dir = temp_dir("auth");
    let state_path = dir.join("state.json");
    let mut state = AppState::new().with_state_path(&state_path);

    // Empty user store => demo fallback advertised and POST /api/login signals it.
    let (status, auth) = route(&mut state, "GET", "/api/auth", "");
    assert_eq!(status, 200);
    assert_eq!(auth["users_configured"], false);
    assert_eq!(auth["demo_fallback"], true);
    assert_eq!(auth["users_count"], 0);
    assert_eq!(auth["session_ttl_ms"], users::SESSION_TTL_MS);
    let (status, value) = login(&mut state, "admin", "anything", false);
    assert_eq!(status, 409, "{value}");
    assert_eq!(value["demo_fallback"], true);
    // With no users and require_api_token off, REST stays open (demo UI path).
    assert_eq!(http_with_headers(&mut state, "GET", "/api/channels", "", &[]).status, 200);

    // Create Administrator, Operator (no ApiAccess) and Viewer accounts.
    let (status, value) = route(&mut state, "POST", "/api/users", r#"{"name":"admin","password":"live!"}"#);
    assert_eq!(status, 201, "{value}");
    let admin_id = value["identifier"].as_str().unwrap().to_string();
    let (status, value) = route(&mut state, "POST", "/api/users", r#"{"name":"operator","password":"op!","role":"Operator"}"#);
    assert_eq!(status, 201, "{value}");
    let (status, value) = route(&mut state, "POST", "/api/users", r#"{"name":"viewer","password":"view!","role":"Viewer"}"#);
    assert_eq!(status, 201, "{value}");

    let (status, auth) = route(&mut state, "GET", "/api/auth", "");
    assert_eq!(auth["users_configured"], true);
    assert_eq!(auth["demo_fallback"], false);
    assert_eq!(auth["users_count"], 3);
    assert_eq!(status, 200);

    // Bad credentials / unknown users / missing fields.
    let (status, value) = login(&mut state, "admin", "wrong", false);
    assert_eq!(status, 401, "{value}");
    assert_eq!(value["error"], "Invalid credentials.");
    let (status, value) = login(&mut state, "nobody", "live!", false);
    assert_eq!(status, 401);
    assert_eq!(value["error"], "Invalid credentials.");
    let (status, _) = login(&mut state, "", "live!", false);
    assert_eq!(status, 400);
    let (status, _) = login(&mut state, "admin", "", false);
    assert_eq!(status, 400);
    let response = http_with_headers(&mut state, "POST", "/api/login", r#"{"username":"admin","password":"live!","remember":"yes"}"#, &[]);
    assert_eq!(response.status, 400);

    // Successful login issues a 64-hex-character opaque token with expiry.
    let before = ocstream::http::now_epoch_ms();
    let (status, value) = login(&mut state, "admin", "live!", false);
    assert_eq!(status, 200, "{value}");
    let admin_token = value["token"].as_str().unwrap().to_string();
    assert_eq!(admin_token.len(), 64);
    assert!(admin_token.bytes().all(|b| b.is_ascii_hexdigit()));
    assert_eq!(value["role"], "Administrator");
    assert_eq!(value["api_access"], true);
    assert_eq!(value["remember"], false);
    assert_eq!(value["user"]["name"], "admin");
    assert!(!value.to_string().contains("password_hash"));
    let expires = value["expires_at_ms"].as_u64().unwrap();
    assert!(expires >= before + users::SESSION_TTL_MS - 5_000);
    assert!(expires <= ocstream::http::now_epoch_ms() + users::SESSION_TTL_MS);
    // Remember me extends the expiry to the 7-day TTL.
    let (status, remembered) = login(&mut state, "admin", "live!", true);
    assert_eq!(status, 200, "{remembered}");
    assert_eq!(remembered["remember"], true);
    let remember_token = remembered["token"].as_str().unwrap().to_string();
    assert!(remembered["expires_at_ms"].as_u64().unwrap() >= before + users::SESSION_REMEMBER_TTL_MS - 5_000);
    assert_ne!(admin_token, remember_token);

    // Session introspection via token header (and via route_with_token).
    let response = http_with_headers(&mut state, "GET", "/api/session", "", &[("token", admin_token.as_str())]);
    assert_eq!(response.status, 200);
    let body = match response.body {
        ResponseBody::Json(value) => value,
        other => panic!("unexpected session body {other:?}"),
    };
    assert_eq!(body["user"]["name"], "admin");
    assert_eq!(body["session"], true);
    assert_eq!(body["api_access"], true);
    assert_eq!(body["role"], "Administrator");
    let (status, _) = route(&mut state, "GET", "/api/session", "");
    assert_eq!(status, 401);
    let (status, _) = route_with_token(&mut state, "GET", "/api/session", "", Some("not-a-token"));
    assert_eq!(status, 401);

    // Enable require_api_token: login/logout/GET auth stay public, everything else enforces.
    let (status, value) = route(&mut state, "POST", "/api/auth", r#"{"require_api_token":true}"#);
    assert_eq!(status, 200, "{value}");
    assert_eq!(value["effective_require_api_token"], true);
    assert!(value["users_configured"].as_bool().unwrap());

    // Missing / malformed / unknown tokens get the exact plain-text 401 body.
    for headers in [vec![], vec![("token", "not-a-token")], vec![("token", "3f2504e0-4f89-41d3-9a0c-0305e82c3301")]] {
        for (method, path, body) in [
            ("GET", "/api/channels", ""),
            ("POST", "/api/channels", r#"{"name":"X","source":"y"}"#),
            ("GET", "/api/session", ""),
        ] {
            let response = http_with_headers(&mut state, method, path, body, &headers);
            assert_eq!(response.status, 401, "{method} {path}");
            assert_eq!(response.body, ResponseBody::Text(UNAUTHORIZED_BODY.to_string()));
        }
    }
    // Public routes under enforcement.
    assert_eq!(http_with_headers(&mut state, "GET", "/api/auth", "", &[]).status, 200);
    assert_eq!(http_with_headers(&mut state, "POST", "/api/auth", r#"{"require_api_token":false}"#, &[]).status, 401);
    let (status, public_login) = login(&mut state, "operator", "op!", false);
    assert_eq!(status, 200, "login stays public when require_api_token is on: {public_login}");
    assert_eq!(public_login["role"], "Operator");
    assert_eq!(public_login["api_access"], false);
    let operator_token = public_login["token"].as_str().unwrap().to_string();
    let (status, viewer_login) = login(&mut state, "viewer", "view!", false);
    assert_eq!(status, 200);
    assert_eq!(viewer_login["api_access"], false);
    let viewer_token = viewer_login["token"].as_str().unwrap().to_string();

    // Admin session token and static admin GUID both authorize protected routes.
    for token in [admin_token.as_str(), remember_token.as_str(), admin_id.as_str()] {
        let response = http_with_headers(&mut state, "GET", "/api/channels", "", &[("token", token)]);
        assert_eq!(response.status, 200, "token {token}");
        let response = http_with_headers(&mut state, "GET", "/api/users", "", &[("Token", token)]);
        assert_eq!(response.status, 200, "token {token}");
    }
    let upper_token = admin_token.to_uppercase();
    assert_eq!(
        http_with_headers(&mut state, "GET", "/api/channels", "", &[("token", upper_token.as_str())]).status,
        401,
        "opaque session tokens are case-sensitive"
    );
    // Operator / Viewer sessions lack ApiAccess => exact 401 body on protected routes.
    for token in [operator_token.as_str(), viewer_token.as_str()] {
        let response = http_with_headers(&mut state, "GET", "/api/channels", "", &[("token", token)]);
        assert_eq!(response.status, 401);
        assert_eq!(response.body, ResponseBody::Text(UNAUTHORIZED_BODY.to_string()));
        // Session introspection (when auth is off) still reveals the identity without ApiAccess.
    }
    let (status, value) = route(&mut state, "POST", "/api/auth", r#"{"require_api_token":false}"#);
    assert_eq!(status, 200, "{value}");
    let response = http_with_headers(&mut state, "GET", "/api/session", "", &[("token", operator_token.as_str())]);
    assert_eq!(response.status, 200);
    if let ResponseBody::Json(body) = response.body {
        assert_eq!(body["user"]["name"], "operator");
        assert_eq!(body["api_access"], false);
        assert_eq!(body["role"], "Operator");
    }

    // Expired sessions are rejected (created far in the past) and removed.
    let (expired_token, _) = state.sessions.create(&admin_id, 1_000, false);
    assert_eq!(state.sessions.len(), 5);
    let response = http_with_headers(&mut state, "GET", "/api/session", "", &[("token", expired_token.as_str())]);
    assert_eq!(response.status, 401);
    assert_eq!(state.sessions.len(), 4, "expired session pruned");

    // Password change: requires identity; wrong current password is 403; same password 400.
    let (status, _) = route(&mut state, "POST", "/api/password", r#"{"old_password":"live!","new_password":"next!"}"#);
    assert_eq!(status, 401);
    let (status, value) = route_with_token(&mut state, "POST", "/api/password", r#"{"old_password":"wrong","new_password":"next!"}"#, Some(&admin_token));
    assert_eq!(status, 403, "{value}");
    assert_eq!(value["error"], "Current password is incorrect.");
    let (status, _) = route_with_token(&mut state, "POST", "/api/password", r#"{"old_password":"live!","new_password":"live!"}"#, Some(&admin_token));
    assert_eq!(status, 400);
    let (status, _value) = route_with_token(&mut state, "POST", "/api/password", r#"{"old_password":"live!","new_password":""}"#, Some(&admin_token));
    assert_eq!(status, 400);
    let (status, changed) = route_with_token(
        &mut state,
        "POST",
        "/api/password",
        r#"{"old_password":"live!","new_password":"next!"}"#,
        Some(&admin_token),
    );
    assert_eq!(status, 200, "{changed}");
    let new_token = changed["token"].as_str().unwrap().to_string();
    assert_eq!(new_token.len(), 64);
    assert_ne!(new_token, admin_token);
    // All admin sessions (including remembered ones) were revoked and replaced.
    assert_eq!(state.sessions.len(), 3, "operator, viewer and fresh admin session");
    for token in [admin_token.as_str(), remember_token.as_str()] {
        let (status, _) = route_with_token(&mut state, "GET", "/api/session", "", Some(token));
        assert_eq!(status, 401, "revoked token {token}");
    }
    // Old password no longer logs in; new password does.
    assert_eq!(login(&mut state, "admin", "live!", false).0, 401);
    let (status, value) = login(&mut state, "admin", "next!", false);
    assert_eq!(status, 200, "{value}");
    // Static GUID still works as an admin token and can change password to restore.
    let (status, restored) = route_with_token(
        &mut state,
        "POST",
        "/api/password",
        r#"{"old_password":"next!","new_password":"live!"}"#,
        Some(&admin_id),
    );
    assert_eq!(status, 200, "{restored}");
    let final_token = restored["token"].as_str().unwrap().to_string();

    // Logout: public, revokes the presented token, idempotent.
    let response = http_with_headers(&mut state, "POST", "/api/logout", "{}", &[("token", final_token.as_str())]);
    assert_eq!(response.status, 200);
    if let ResponseBody::Json(body) = response.body {
        assert_eq!(body["ok"], true);
        assert_eq!(body["revoked"], true);
    }
    let response = http_with_headers(&mut state, "POST", "/api/logout", "{}", &[("token", final_token.as_str())]);
    assert_eq!(response.status, 200);
    if let ResponseBody::Json(body) = response.body {
        assert_eq!(body["revoked"], false);
    }
    let (_, body_revoke) = route(&mut state, "POST", "/api/logout", &json!({"token": operator_token}).to_string());
    assert_eq!(body_revoke["revoked"], true);

    // Sessions are runtime-only: not persisted, and a fresh load cannot use old tokens.
    let login_again = login(&mut state, "admin", "live!", false);
    assert_eq!(login_again.0, 200);
    let live_token = login_again.1["token"].as_str().unwrap().to_string();
    let on_disk_text = fs::read_to_string(&state_path).unwrap();
    assert!(!on_disk_text.contains(&live_token));
    assert!(!on_disk_text.contains(&users::hash_session_token(&live_token)));
    let on_disk: Value = serde_json::from_str(&on_disk_text).unwrap();
    assert!(on_disk.get("sessions").is_none(), "sessions must not be persisted");
    assert_eq!(on_disk["users"].as_array().unwrap().len(), 3);
    assert!(on_disk["users"][0]["password_hash"].as_str().unwrap().contains(':'));
    let loaded = AppState::load_or_new(&state_path).unwrap();
    assert!(loaded.sessions.is_empty());
    assert!(loaded.users.verify_credentials("admin", "live!").is_some());
    assert!(loaded.users.verify_credentials("admin", "next!").is_none());
    let (status, _) = route_with_token(&mut state, "GET", "/api/session", "", Some(&live_token));
    assert_eq!(status, 200, "current in-memory session is still valid");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn persisted_auth_users_and_token_headers_survive_mutations() {
    // Verify persisted users/auth and header-based session use alongside a
    // state-file-bound mutating route (line ended by regex-safe value).
    let dir = temp_dir("auth-reload");
    let path = dir.join("state.json");
    let mut state = AppState::new().with_state_path(&path);
    let (status, user) = route(&mut state, "POST", "/api/users", r#"{"name":"admin","password":"live!"}"#);
    assert_eq!(status, 201, "{user}");
    let (status, login_value) = login(&mut state, "admin", "live!", false);
    assert_eq!(status, 200, "{login_value}");
    let token = login_value["token"].as_str().unwrap().to_string();
    let on_disk: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(on_disk["users"].as_array().unwrap().len(), 1);
    assert!(on_disk["users"][0]["password_hash"].as_str().unwrap().contains(':'));
    assert_eq!(on_disk["auth"]["require_api_token"], false);
    // A mutating route called with the session token succeeds and persists.
    let (status, created) = route_with_token(
        &mut state,
        "POST",
        "/api/channels",
        r#"{"name":"AuthChannel","source":"sdi://auth"}"#,
        Some(&token),
    );
    assert_eq!(status, 201, "{created}");
    let loaded = AppState::load_or_new(&path).unwrap();
    assert_eq!(loaded.users.len(), 1);
    assert!(loaded.sessions.is_empty());
    assert_eq!(loaded.channels.list().len(), 1);
    let _ = fs::remove_dir_all(&dir);
}

/* ------------------------------------------------------------------------- */
/* 4. Caption export endpoints (SCC / WebVTT / SRT)                          */
/* ------------------------------------------------------------------------- */

#[test]
fn caption_export_routes_cover_scc_vtt_srt_and_reject_bad_input() {
    let mut state = AppState::new();
    let channel = create_channel(&mut state, "CaptionsExport");
    // Unsafe STYLE declarations are sanitized; colors/align/position survive.
    let vtt = "WEBVTT\n\nSTYLE\n::cue { color: #00ff00; background-color: rgba(0,0,0,0.5); text-align: center; }\n\nSTYLE\n::cue(.bad) { color: red; background: url(javascript:alert(1)); behavior: url(x.htc); }\n\n00:00:01.000 --> 00:00:03.000 position:20%\n<c.bad>HELLO WORLD</c>\n\n00:00:04.000 --> 00:00:06.000\nA♪\nÁß Café\n";
    let (status, value) = route(
        &mut state,
        "PUT",
        &format!("/api/channels/{channel}/captions"),
        &json!({"content": vtt, "format": "vtt"}).to_string(),
    );
    assert_eq!(status, 200, "{value}");
    assert_eq!(value["count"], 2);
    let cue0 = &value["cues"][0];
    let style0 = cue0["style"].as_str().unwrap();
    assert!(style0.contains("color:red"), "{style0}");
    assert!(style0.contains("background-color:rgba(0,0,0,0.5)"), "{style0}");
    assert!(style0.contains("text-align:center"), "{style0}");
    assert!(!style0.contains("url") && !style0.contains("javascript") && !style0.contains("behavior"), "{style0}");
    assert_eq!(cue0["text"], "HELLO WORLD");

    // SCC export from stored cues.
    let (status, value) = route(&mut state, "GET", &format!("/api/channels/{channel}/captions/export?format=scc"), "");
    assert_eq!(status, 200, "{value}");
    assert_eq!(value["format"], "scc");
    assert_eq!(value["filename"], format!("channel-{channel}.scc"));
    assert_eq!(value["count"], 2);
    let scc = value["content"].as_str().unwrap();
    assert!(scc.starts_with("Scenarist_SCC V1.0\n\n"), "{scc}");
    assert!(scc.contains("00:00:01:00\t"), "{scc}");
    // Exported SCC round-trips through the SCC importer.
    let reparsed = ocstream::captions::parse_captions(scc, Some("scc")).unwrap();
    assert_eq!(reparsed.len(), 2, "{reparsed:?}\n{scc}");
    assert_eq!(reparsed[0].text, "HELLO WORLD");
    // SCC carries CEA-608 mid-row foreground colors; the non-standard rgba
    // background is not representable in CEA-608 and is omitted on round trip.
    assert_eq!(reparsed[0].style.as_deref(), Some("color:#ff0000"));
    assert_eq!(reparsed[1].text, "A♪\nÁß Café");
    // cea608 alias yields the same SCC content.
    let (status, alias) = route(&mut state, "GET", &format!("/api/channels/{channel}/captions/export?format=cea608"), "");
    assert_eq!(status, 200);
    assert_eq!(alias["format"], "scc");
    assert_eq!(alias["content"], value["content"]);

    // WebVTT export: sanitized style position overrides the cue-setting position.
    let (status, vtt_out) = route(&mut state, "GET", &format!("/api/channels/{channel}/captions/export?format=vtt"), "");
    assert_eq!(status, 200, "{vtt_out}");
    let vtt_text = vtt_out["content"].as_str().unwrap();
    assert!(vtt_text.starts_with("WEBVTT\n\n"));
    assert!(vtt_text.contains("00:00:01.000 --> 00:00:03.000"));
    assert!(vtt_text.contains("position:20%"), "{vtt_text}");
    let vtt_reparsed = ocstream::captions::parse_captions(vtt_text, Some("vtt")).unwrap();
    assert_eq!(vtt_reparsed.len(), 2);
    assert_eq!(vtt_reparsed[0].text, "HELLO WORLD");
    // WebVTT cue export carries cue settings/position and text; STYLE color
    // declarations remain available on the stored cues and in SCC export.
    assert!(vtt_reparsed[0].settings.as_deref().unwrap_or("").contains("position:20%"));
    assert_eq!(vtt_reparsed[1].text, "A♪\nÁß Café");

    // SRT export.
    let (status, srt_out) = route(&mut state, "GET", &format!("/api/channels/{channel}/captions/export?format=srt"), "");
    assert_eq!(status, 200, "{srt_out}");
    assert_eq!(srt_out["filename"], format!("channel-{channel}.srt"));
    let srt = srt_out["content"].as_str().unwrap();
    assert!(srt.starts_with("1\n00:00:01,000 --> 00:00:03,000\nHELLO WORLD\n"), "{srt}");
    assert!(srt.contains("2\n00:00:04,000 --> 00:00:06,000\nA♪\nÁß Café\n"), "{srt}");

    // POST export accepts explicit cues JSON without changing stored cues.
    let body = json!({
        "format": "cea608",
        "cues": [
            {"start_ms": 500, "end_ms": 1500, "text": "Explicit", "style": "color:#0000ff;background-color:#ffff00"}
        ]
    })
    .to_string();
    let (status, posted) = route(&mut state, "POST", &format!("/api/channels/{channel}/captions/export"), &body);
    assert_eq!(status, 200, "{posted}");
    let posted_scc = posted["content"].as_str().unwrap();
    let posted_cues = ocstream::captions::parse_captions(posted_scc, Some("scc")).unwrap();
    assert_eq!(posted_cues.len(), 1);
    assert_eq!(posted_cues[0].text, "Explicit");
    assert_eq!(posted_cues[0].style.as_deref(), Some("color:#0000ff;background-color:#ffff00"));
    // Unsafe explicit style is rejected by JSON cue validation.
    let bad = json!({"format":"scc","cues":[{"start_ms":0,"end_ms":10,"text":"x","style":"color:url(javascript:alert(1))"}]}).to_string();
    let (status, value) = route(&mut state, "POST", &format!("/api/channels/{channel}/captions/export"), &bad);
    assert_eq!(status, 400, "{value}");
    // Invalid format / unknown channel / empty cues.
    let (status, _) = route(&mut state, "GET", &format!("/api/channels/{channel}/captions/export?format=pdf"), "");
    assert_eq!(status, 400);
    let (status, _) = route(&mut state, "GET", "/api/channels/999/captions/export?format=scc", "");
    assert_eq!(status, 404);
    let (status, _) = route(&mut state, "DELETE", &format!("/api/channels/{channel}/captions"), "");
    assert_eq!(status, 200);
    let (status, value) = route(&mut state, "GET", &format!("/api/channels/{channel}/captions/export"), "");
    assert_eq!(status, 400, "{value}");
    assert!(value["error"].as_str().unwrap().contains("no caption cues"));
    // Non-GET/POST on the export path is 405.
    let (status, _) = route(&mut state, "DELETE", &format!("/api/channels/{channel}/captions/export"), "");
    assert_eq!(status, 405);
    let (status, _) = route(&mut state, "PUT", &format!("/api/channels/{channel}/captions/export"), "");
    assert_eq!(status, 405);
}

/* ------------------------------------------------------------------------- */
/* 5. QR modes over HTTP + UI/vendor asset contract                           */
/* ------------------------------------------------------------------------- */

#[test]
fn qr_http_reports_optimized_modes_and_enforces_mode_limits() {
    let mut state = AppState::new();
    let (status, numeric) = route(&mut state, "POST", "/api/qr", r#"{"text":"01234567890123456789012345678901234567890","ecc":"L"}"#);
    assert_eq!(status, 200, "{numeric}");
    assert_eq!(numeric["mode"], "numeric");
    assert_eq!(numeric["version"], 1);
    assert_eq!(numeric["ecc"], "L");
    assert_eq!(numeric["utf8_eci"], false);
    // 41 digits fit numeric v1-L exactly; 42 need v2.
    let (_, v1) = route(&mut state, "POST", "/api/qr", &json!({"text":"8".repeat(41)}).to_string());
    assert_eq!((v1["mode"].as_str(), v1["version"].as_u64()), (Some("numeric"), Some(1)));
    let (_, v2) = route(&mut state, "POST", "/api/qr", &json!({"text":"8".repeat(42)}).to_string());
    assert_eq!((v2["mode"].as_str(), v2["version"].as_u64()), (Some("numeric"), Some(2)));

    let (status, alnum) = route(&mut state, "POST", "/api/qr", r#"{"text":"STREAM 2026-12-19","ecc":"Q"}"#);
    assert_eq!(status, 200, "{alnum}");
    assert_eq!(alnum["mode"], "alphanumeric");
    assert!(alnum["version"].as_u64().unwrap() <= 2);
    let (_, alnum_first) = route(&mut state, "POST", "/api/qr", &json!({"text":"A".repeat(25)}).to_string());
    assert_eq!((alnum_first["mode"].as_str(), alnum_first["version"].as_u64()), (Some("alphanumeric"), Some(1)));
    let (_, alnum_26) = route(&mut state, "POST", "/api/qr", &json!({"text":"A".repeat(26)}).to_string());
    assert_eq!((alnum_26["mode"].as_str(), alnum_26["version"].as_u64()), (Some("alphanumeric"), Some(2)));

    let (status, byte) = route(&mut state, "POST", "/api/qr", r#"{"text":"https://example.test/packages/1/index.m3u8"}"#);
    assert_eq!(status, 200, "{byte}");
    assert_eq!(byte["mode"], "byte");
    assert_eq!(byte["utf8_eci"], false);
    let (status, utf8) = route(&mut state, "POST", "/api/qr", r#"{"text":"直播频道 Stream"}"#);
    assert_eq!(status, 200, "{utf8}");
    assert_eq!(utf8["mode"], "byte");
    assert_eq!(utf8["utf8_eci"], true);
    assert_eq!(utf8["encoding"], "utf-8");

    // Numeric maximum at ECC L / version 40 = 7089 digits; 7090 rejected.
    let (status, max) = route(&mut state, "POST", "/api/qr", &json!({"text":"7".repeat(7089),"ecc":"L"}).to_string());
    assert_eq!(status, 200, "{}", &max.to_string()[..max.to_string().len().min(200)]);
    assert_eq!((max["mode"].as_str(), max["version"].as_u64(), max["size"].as_u64()), (Some("numeric"), Some(40), Some(177)));
    let (status, over) = route(&mut state, "POST", "/api/qr", &json!({"text":"7".repeat(7090),"ecc":"L"}).to_string());
    assert_eq!(status, 400, "{over}");
    assert!(over["error"].as_str().unwrap().contains("too long"));
    // Alphanumeric maximum at ECC L / version 40 = 4296 characters.
    let (status, max_alpha) = route(&mut state, "POST", "/api/qr", &json!({"text":"A".repeat(4296),"ecc":"L"}).to_string());
    assert_eq!(status, 200);
    assert_eq!((max_alpha["mode"].as_str(), max_alpha["version"].as_u64()), (Some("alphanumeric"), Some(40)));
    assert_eq!(route(&mut state, "POST", "/api/qr", &json!({"text":"A".repeat(4297),"ecc":"L"}).to_string()).0, 400);
}

#[test]
fn vendored_players_and_new_ui_controls_are_embedded_and_served() {
    let mut state = AppState::new();
    // Vendored player assets are served same-origin with JS content type.
    for (path, min_len) in [
        ("/ui/vendor/hls.min.js", 500_000usize),
        ("/ui/vendor/dash.all.min.js", 700_000usize),
    ] {
        let response = http_with_headers(&mut state, "GET", path, "", &[]);
        assert_eq!(response.status, 200, "{path}");
        match response.body {
            ResponseBody::Asset(asset) => {
                assert_eq!(asset.path, path);
                assert!(asset.content_type.starts_with("text/javascript"));
                assert!(asset.body.len() >= min_len, "{path} size {}", asset.body.len());
            }
            other => panic!("expected asset for {path}, got {other:?}"),
        }
        let post = http_with_headers(&mut state, "POST", path, "", &[]);
        assert_eq!(post.status, 405);
    }
    // Preview pages load their vendored player and expose rendition selectors.
    let hls_page = http_with_headers(&mut state, "GET", "/preview/hls.html", "", &[]);
    assert_eq!(hls_page.status, 200);
    if let ResponseBody::Asset(asset) = hls_page.body {
        assert!(asset.body.contains("/ui/vendor/hls.min.js"));
        assert!(asset.body.contains("id=\"preview-renditions\""));
        assert!(asset.body.contains("id=\"preview-rendition-controls\""));
    }
    let dash_page = http_with_headers(&mut state, "GET", "/preview/dash.html", "", &[]);
    if let ResponseBody::Asset(asset) = dash_page.body {
        assert!(asset.body.contains("/ui/vendor/dash.all.min.js"));
        assert!(asset.body.contains("id=\"preview-renditions\""));
    }
    // Parser exposes XLink/EventStream depth and version 2.
    assert!(ui::PREVIEW_PARSE_JS.contains("xlinks"));
    assert!(ui::PREVIEW_PARSE_JS.contains("eventStreams"));
    assert!(ui::PREVIEW_PARSE_JS.contains("xlinkOf"));
    assert!(ui::PREVIEW_PARSE_JS.contains("parser.version = 2"));
    // Preview behaviour wires hls.js levels/audio/subtitles and dash.js representation selection.
    for needle in [
        "setupHlsJsMaster",
        "hls.audioTrack",
        "hls.subtitleTrack",
        "hls.currentLevel",
        "setupDashJsMaster",
        "setRepresentationForTypeById",
        "setRepresentationForTypeByIndex",
        "preview-renditions",
    ] {
        assert!(ui::PREVIEW_JS.contains(needle), "preview.js missing {needle}");
    }
    // Control-room shell additions: timezone/monthly selectors, caption exports,
    // QR mode note, auth note, vendored HLS script for live captions preview.
    for id in [
        "event-timezone",
        "event-monthly-mode",
        "event-ordinal",
        "event-month-day",
        "caption-export-scc",
        "caption-export-vtt",
        "caption-export-srt",
        "signin-mode-note",
        "password-note",
        "about-auth-mode",
    ] {
        assert!(ui::INDEX_HTML.contains(&format!("id=\"{id}\"")), "index.html missing {id}");
    }
    assert!(ui::INDEX_HTML.contains("/ui/vendor/hls.min.js"));
    for needle in [
        "syncEventMonthlyFields",
        "zonedWallToUtcMs",
        "applySafeCueStyle",
        "exportChannelCaptions",
        "fetchJson('/api/login'",
        "fetchJson('/api/password'",
        "fetchJson('/api/logout'",
        "applyCaptionVideoPreview",
        "HlsCtor",
        "reply.mode",
    ] {
        assert!(ui::APP_JS.contains(needle), "app.js missing {needle}");
    }
    // XSS safety: overlay styles are applied via individual CSS properties only,
    // never via innerHTML/style.cssText/setAttribute('style').
    assert!(!ui::APP_JS.contains("innerHTML"));
    assert!(!ui::APP_JS.contains("cssText"));
    assert!(!ui::APP_JS.contains("setAttribute('style'"));
    assert!(!ui::APP_JS.contains("setAttribute(\"style\""));
    assert!(ui::APP_JS.contains("applySafeCueStyle(overlay, cue.style)"));
    assert!(ui::APP_JS.contains("overlay.textContent"));
}
