//! Integration coverage for the UI depth features:
//! program tree persistence + conditions + audio tracks, encoders/streams with
//! validation and presets, package variants + preview + materialization +
//! static preview pages, structured schedule events + recurrence, and the
//! captioning preview route.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use ocstream::http::{route, route_http, AppState, ResponseBody};
use ocstream::packages::PACKAGE_DIR_ENV;
use serde_json::{json, Value};

static COUNTER: AtomicU32 = AtomicU32::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "ocstream-ui-{tag}-{}-{stamp}-{n}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn ok_json(status: u16, value: &Value) {
    assert_eq!(status, 200, "expected 200, body: {value}");
}

fn created(status: u16, value: &Value) -> u32 {
    assert_eq!(status, 201, "expected 201, body: {value}");
    value["id"].as_u64().expect("id") as u32
}

/* ------------------------------------------------------------------------- */
/* Programs: nested renditions/segments/materials, conditions, audio tracks   */
/* ------------------------------------------------------------------------- */

#[test]
fn program_depth_routes_persist_nested_tree_conditions_and_audio_tracks() {
    let mut state = AppState::new();
    let (status, value) = route(
        &mut state,
        "POST",
        "/api/programs",
        r#"{"name":"Evening News","description":"Bulletin"}"#,
    );
    assert_eq!(created(status, &value), 1);
    assert_eq!(value["program"]["renditions"], json!([]));

    // GET single program + 404 + invalid id.
    let (status, value) = route(&mut state, "GET", "/api/programs/1", "");
    ok_json(status, &value);
    assert_eq!(value["program"]["name"], "Evening News");
    let (status, _) = route(&mut state, "GET", "/api/programs/99", "");
    assert_eq!(status, 404);
    let (status, _) = route(&mut state, "GET", "/api/programs/abc", "");
    assert_eq!(status, 400);
    assert_eq!(route(&mut state, "DELETE", "/api/programs", "").0, 405);

    // Persist a full nested rendition tree through PUT /api/programs/{id}.
    let nested = json!([{
        "name": "1080p",
        "audio_tracks": [{"name": "Main", "language": "en", "channels": 2, "description": ""}],
        "segments": [{
            "name": "Opening",
            "start_condition": {"type": "manual", "value": ""},
            "end_condition": {"type": "manual", "value": ""},
            "materials": [
                {"name": "Camera 1", "kind": "image", "resource": "cam1.png", "x": 5.0, "y": 5.0, "width": 45.0, "height": 45.0, "z": 0, "opacity": 1.0, "label": "CAM 1"},
                {"name": "Lower third", "kind": "text", "resource": "", "label": "Breaking news", "x": 10.0, "y": 75.0, "width": 60.0, "height": 12.0, "z": 5, "opacity": 0.9}
            ]
        }, {"name": "Interview", "materials": []}]
    }]);
    let body = json!({"renditions": nested}).to_string();
    let (status, value) = route(&mut state, "PUT", "/api/programs/1", &body);
    ok_json(status, &value);
    assert_eq!(value["program"]["renditions"][0]["name"], "1080p");
    assert_eq!(value["program"]["renditions"][0]["segments"][1]["name"], "Interview");
    assert_eq!(value["program"]["renditions"][0]["segments"][0]["materials"][1]["z"], 5);

    // Trigger conditions: start + end, defaults, partial availability.
    let (status, value) = route(
        &mut state,
        "PUT",
        "/api/programs/1/renditions/0/segments/0/conditions",
        r#"{"start":{"type":"time","value":"0","offset_ms":500},"end":{"type":"gpio","value":"gpio:2","offset_ms":-250}}"#,
    );
    ok_json(status, &value);
    let segment = &value["segment"];
    assert_eq!(segment["start_condition"]["type"], "time");
    assert_eq!(segment["start_condition"]["value"], "0");
    assert_eq!(segment["start_condition"]["offset_ms"], 500);
    assert_eq!(segment["end_condition"]["type"], "gpio");
    assert_eq!(segment["end_condition"]["value"], "gpio:2");
    assert_eq!(segment["end_condition"]["offset_ms"], -250);
    assert_eq!(value["segment_index"], 0);
    assert_eq!(value["rendition_index"], 0);
    // Persisted in the program view.
    let (_, program) = route(&mut state, "GET", "/api/programs/1", "");
    assert_eq!(program["program"]["renditions"][0]["segments"][0]["start_condition"]["type"], "time");

    // End-only update keeps start; null clearing works; default type manual.
    let (status, value) = route(
        &mut state,
        "PUT",
        "/api/programs/1/renditions/0/segments/1/conditions",
        r#"{"end":{}}"#,
    );
    ok_json(status, &value);
    assert_eq!(value["segment"]["end_condition"]["type"], "manual");
    assert_eq!(value["segment"]["start_condition"]["type"], "manual");
    let (status, value) = route(
        &mut state,
        "PUT",
        "/api/programs/1/renditions/0/segments/0/conditions",
        r#"{"end":null}"#,
    );
    ok_json(status, &value);
    assert!(value["segment"]["end_condition"].is_null());
    assert_eq!(value["segment"]["start_condition"]["type"], "time");

    // Condition validation errors.
    for bad in [
        r#"{}"#,
        r#"{"start":5}"#,
        r#"{"start":{"type":7}}"#,
        r#"{"start":{"type":""}}"#,
        r#"{"end":{"offset_ms":"soon"}}"#,
        r#"{"end":{"value":[1,2]}}"#,
        r#"{"start":{"type":"manual"}"} trailing"#,
    ] {
        let (status, value) = route(
            &mut state,
            "PUT",
            "/api/programs/1/renditions/0/segments/0/conditions",
            bad,
        );
        assert_eq!(status, 400, "body {bad:?} -> {value}");
        assert!(value["error"].is_string());
    }
    let (status, _) = route(
        &mut state,
        "PUT",
        "/api/programs/1/renditions/9/segments/0/conditions",
        r#"{"start":{"type":"manual"}}"#,
    );
    assert_eq!(status, 400);
    let (status, _) = route(
        &mut state,
        "PUT",
        "/api/programs/1/renditions/0/segments/9/conditions",
        r#"{"start":{"type":"manual"}}"#,
    );
    assert_eq!(status, 400);
    let (status, _) = route(
        &mut state,
        "PUT",
        "/api/programs/99/renditions/0/segments/0/conditions",
        r#"{"start":{"type":"manual"}}"#,
    );
    assert_eq!(status, 404);

    // Rendition audio tracks: normalization + validation.
    let (status, value) = route(
        &mut state,
        "PUT",
        "/api/programs/1/renditions/0/audio-tracks",
        r#"{"audio_tracks":[{"name":" Main ","language":"EN","channels":2,"description":" Stereo "},{"name":"Descriptive","language":"en","channels":6,"description":"AD mix"}]}"#,
    );
    ok_json(status, &value);
    let tracks = &value["rendition"]["audio_tracks"];
    assert_eq!(tracks.as_array().unwrap().len(), 2);
    assert_eq!(tracks[0]["name"], "Main");
    assert_eq!(tracks[0]["language"], "en");
    assert_eq!(tracks[0]["channels"], 2);
    assert_eq!(tracks[0]["description"], "Stereo");
    assert_eq!(tracks[1]["channels"], 6);
    // Empty list is accepted and clearing persists.
    let (status, value) = route(
        &mut state,
        "PUT",
        "/api/programs/1/renditions/0/audio-tracks",
        r#"{"tracks":[]}"#,
    );
    ok_json(status, &value);
    assert_eq!(value["rendition"]["audio_tracks"], json!([]));

    for bad in [
        r#"{}"#,
        r#"{"audio_tracks":"Main"}"#,
        r#"{"audio_tracks":[{"name":""}]}"#,
        r#"{"audio_tracks":[{"name":"A","channels":0}]}"#,
        r#"{"audio_tracks":[{"name":"A","channels":99}]}"#,
        r#"{"audio_tracks":[{"name":"A","language":"this-language-tag-is-far-too-long-for-bcp47-and-must-fail","channels":2}]}"#,
        r#"{"audio_tracks":[{"name":"A","channels":2,"description":"ok"}],"extra":1} trailing"#,
    ] {
        let (status, value) = route(
            &mut state,
            "PUT",
            "/api/programs/1/renditions/0/audio-tracks",
            bad,
        );
        assert_eq!(status, 400, "body {bad:?} -> {value}");
        assert!(value["error"].is_string());
    }
    let (status, _) = route(
        &mut state,
        "PUT",
        "/api/programs/1/renditions/7/audio-tracks",
        r#"{"audio_tracks":[]}"#,
    );
    assert_eq!(status, 400);
    let (status, _) = route(
        &mut state,
        "PUT",
        "/api/programs/99/renditions/0/audio-tracks",
        r#"{"audio_tracks":[]}"#,
    );
    assert_eq!(status, 404);

    // Copy program duplicates the complete nested tree under a fresh id.
    let (status, value) = route(&mut state, "POST", "/api/programs/1/copy", "");
    assert_eq!(status, 201);
    assert_eq!(value["id"], 2);
    assert_eq!(value["program"]["name"], "Evening News copy");
    assert_eq!(value["program"]["renditions"][0]["name"], "1080p");
    assert_eq!(value["program"]["renditions"][0]["segments"][0]["materials"][0]["name"], "Camera 1");
    let (status, _) = route(&mut state, "POST", "/api/programs/99/copy", "");
    assert_eq!(status, 404);
    // Original untouched by copy.
    let (_, original) = route(&mut state, "GET", "/api/programs/1", "");
    assert_eq!(original["program"]["name"], "Evening News");

    // Legacy string renditions still work and the conditions route rejects
    // unstructured renditions with a clear 400.
    let (status, value) = route(
        &mut state,
        "PUT",
        "/api/programs/2",
        r#"{"renditions":["1080p","720p"]}"#,
    );
    ok_json(status, &value);
    assert_eq!(value["program"]["renditions"], json!(["1080p", "720p"]));
    let (status, value) = route(
        &mut state,
        "PUT",
        "/api/programs/2/renditions/0/segments/0/conditions",
        r#"{"start":{"type":"manual"}}"#,
    );
    assert_eq!(status, 400);
    assert!(value["error"].as_str().unwrap().contains("structured rendition"));
}

/* ------------------------------------------------------------------------- */
/* Encoders + streams                                                         */
/* ------------------------------------------------------------------------- */

#[test]
fn encoder_routes_cover_crud_presets_validation_streams_and_persistence() {
    let dir = temp_dir("encoders");
    let state_path = dir.join("state.json");
    let mut state = AppState::load_or_new(&state_path).unwrap();

    let (status, value) = route(&mut state, "GET", "/api/encoders", "");
    ok_json(status, &value);
    assert_eq!(value["encoders"], json!([]));
    let preset_count = value["presets"].as_array().unwrap().len();
    assert!(preset_count >= 7, "expected a full preset table");
    for preset in value["presets"].as_array().unwrap() {
        assert!(preset["video_codec"].is_string());
        assert!(preset["audio_codec"].is_string());
        assert_eq!(preset["preset"], preset["name"]);
    }
    let (status, value) = route(&mut state, "GET", "/api/encoders/presets", "");
    ok_json(status, &value);
    assert_eq!(value["presets"].as_array().unwrap().len(), preset_count);

    // Encoder create validation.
    for bad in [
        "",
        "{}",
        r#"{"name":"   "}"#,
        r#"{"name":"X","encoder_type":"quantum"}"#,
        r#"{"name":"X","encoder_type":5}"#,
    ] {
        let (status, value) = route(&mut state, "POST", "/api/encoders", bad);
        assert_eq!(status, 400, "body {bad:?} -> {value}");
    }
    let (status, value) = route(
        &mut state,
        "POST",
        "/api/encoders",
        r#"{"name":" Main ","encoder_type":"hardware"}"#,
    );
    assert_eq!(created(status, &value), 1);
    assert_eq!(value["encoder"]["name"], "Main");
    assert_eq!(value["encoder"]["encoder_type"], "hardware");
    assert_eq!(value["encoder"]["streams"], json!([]));

    // Add from preset.
    let (status, value) = route(
        &mut state,
        "POST",
        "/api/encoders/1/streams",
        r#"{"preset":"H.264 1080p30"}"#,
    );
    assert_eq!(status, 201);
    assert_eq!(value["stream"]["id"], 1);
    assert_eq!(value["stream"]["video_codec"], "h264");
    assert_eq!(value["stream"]["video_profile"], "high");
    assert_eq!(value["stream"]["width"], 1920);
    assert_eq!(value["stream"]["audio_codec"], "aac");
    assert_eq!(value["stream"]["preset"], "H.264 1080p30");
    // Duplicate preset name rejected; unknown preset rejected.
    let (status, _) = route(&mut state, "POST", "/api/encoders/1/streams", r#"{"preset":"H.264 1080p30"}"#);
    assert_eq!(status, 400);
    let (status, _) = route(&mut state, "POST", "/api/encoders/1/streams", r#"{"preset":"nope"}"#);
    assert_eq!(status, 400);
    let (status, _) = route(&mut state, "POST", "/api/encoders/1/streams", r#"{"preset":7}"#);
    assert_eq!(status, 400);
    let (status, _) = route(&mut state, "POST", "/api/encoders/99/streams", r#"{"preset":"H.264 1080p30"}"#);
    assert_eq!(status, 404);

    // Custom stream with real codec fields.
    let custom = json!({
        "name": "Custom AV1", "video_codec": "av1", "video_profile": "main",
        "width": 1280, "height": 720, "framerate": 29.97, "video_bitrate_kbps": 2500,
        "rate_control": "vbr", "keyframe_interval": 120,
        "audio_codec": "opus", "audio_bitrate_kbps": 96, "audio_sample_rate": 48000, "audio_channels": 2
    })
    .to_string();
    let (status, value) = route(&mut state, "POST", "/api/encoders/1/streams", &custom);
    assert_eq!(status, 201);
    assert_eq!(value["stream"]["id"], 2);
    assert_eq!(value["stream"]["video_codec"], "av1");
    assert_eq!(value["stream"]["audio_codec"], "opus");
    assert_eq!(value["streams"].as_array().unwrap().len(), 2);

    // Validation failures for custom streams.
    for bad in [
        r#"{}"#,
        r#"{"name":"Bad","video_codec":"vp8"}"#,
        r#"{"name":"Bad","video_codec":"hevc","video_profile":"high"}"#,
        r#"{"name":"Bad","width":1919}"#,
        r#"{"name":"Bad","height":1081}"#,
        r#"{"name":"Bad","width":"1920"}"#,
        r#"{"name":"Bad","framerate":0}"#,
        r#"{"name":"Bad","framerate":240}"#,
        r#"{"name":"Bad","video_bitrate_kbps":8}"#,
        r#"{"name":"Bad","rate_control":"crf2"}"#,
        r#"{"name":"Bad","keyframe_interval":0}"#,
        r#"{"name":"Bad","audio_codec":"pcm"}"#,
        r#"{"name":"Bad","audio_bitrate_kbps":8}"#,
        r#"{"name":"Bad","audio_sample_rate":12345}"#,
        r#"{"name":"Bad","audio_channels":3}"#,
        r#"{"name":"Bad","video_codec":"none","audio_codec":"none"}"#,
        r#"{"name":"Custom AV1"}"#,
    ] {
        let (status, value) = route(&mut state, "POST", "/api/encoders/1/streams", bad);
        assert_eq!(status, 400, "body {bad:?} -> {value}");
        assert!(value["error"].is_string());
    }

    // Audio-only preset/stream is valid.
    let (status, value) = route(
        &mut state,
        "POST",
        "/api/encoders/1/streams",
        r#"{"name":"Audio only","video_codec":"none","audio_codec":"aac"}"#,
    );
    assert_eq!(status, 201);
    assert_eq!(value["stream"]["video_codec"], "none");
    assert_eq!(value["stream"]["id"], 3);

    // Patch a stream; failed patch leaves it unchanged.
    let (status, value) = route(
        &mut state,
        "PUT",
        "/api/encoders/1/streams/2",
        r#"{"video_codec":"hevc","video_profile":"main10","audio_codec":"ac3","audio_channels":6}"#,
    );
    ok_json(status, &value);
    assert_eq!(value["stream"]["video_codec"], "hevc");
    assert_eq!(value["stream"]["video_profile"], "main10");
    assert_eq!(value["stream"]["audio_channels"], 6);
    assert_eq!(value["stream"]["name"], "Custom AV1");
    let before = value["encoder"].clone();
    let (status, _) = route(
        &mut state,
        "PUT",
        "/api/encoders/1/streams/2",
        r#"{"audio_sample_rate":12345}"#,
    );
    assert_eq!(status, 400);
    let (_, after) = route(&mut state, "GET", "/api/encoders/1", "");
    assert_eq!(after["encoder"], before, "failed patch must not mutate");
    let (status, _) = route(&mut state, "PUT", "/api/encoders/1/streams/2", r#"{"framerate":"fast"}"#);
    assert_eq!(status, 400);

    // Duplicate + remove stream.
    let (status, value) = route(&mut state, "POST", "/api/encoders/1/streams/1/copy", "");
    assert_eq!(status, 201);
    assert_eq!(value["stream"]["name"], "H.264 1080p30 copy");
    assert_eq!(value["stream"]["id"], 4);
    let (status, value) = route(&mut state, "DELETE", "/api/encoders/1/streams/3", "");
    ok_json(status, &value);
    assert_eq!(value["id"], 3);
    assert_eq!(value["encoder"]["streams"].as_array().unwrap().len(), 3);
    let (status, _) = route(&mut state, "DELETE", "/api/encoders/1/streams/99", "");
    assert_eq!(status, 404);

    // All presets: bulk add all presets on a second encoder.
    let (status, value) = route(&mut state, "POST", "/api/encoders", r#"{"name":"Bulk"}"#);
    assert_eq!(created(status, &value), 2);
    assert_eq!(value["encoder"]["encoder_type"], "software");
    let (status, value) = route(&mut state, "POST", "/api/encoders/2/streams", r#"{"preset":"*"}"#);
    assert_eq!(status, 201);
    assert_eq!(value["added"], preset_count);
    assert_eq!(value["streams_added"].as_array().unwrap().len(), preset_count);
    assert_eq!(value["encoder"]["streams"].as_array().unwrap().len(), preset_count);
    // Re-adding all presets conflicts on the first duplicate name.
    let (status, value) = route(&mut state, "POST", "/api/encoders/2/streams", r#"{"preset":"all"}"#);
    assert_eq!(status, 400);
    assert!(value["error"].as_str().unwrap().contains("already used"));
    // Custom streams may carry `"preset": null` (as the GUI sends) — treated as custom.
    let (status, value) = route(
        &mut state,
        "POST",
        "/api/encoders/2/streams",
        r#"{"name":"Null preset custom","video_codec":"h264","preset":null}"#,
    );
    assert_eq!(status, 201, "{value}");
    assert_eq!(value["stream"]["preset"], Value::Null);
    assert_eq!(value["stream"]["video_codec"], "h264");

    // Update + copy + remove encoder.
    let (status, value) = route(
        &mut state,
        "PUT",
        "/api/encoders/1",
        r#"{"name":"Main A","encoder_type":"software"}"#,
    );
    ok_json(status, &value);
    assert_eq!(value["encoder"]["name"], "Main A");
    let (status, value) = route(&mut state, "POST", "/api/encoders/1/copy", "");
    assert_eq!(status, 201);
    assert_eq!(value["id"], 3);
    assert_eq!(value["encoder"]["name"], "Main A copy");
    assert_eq!(value["encoder"]["streams"].as_array().unwrap().len(), 3);
    assert_ne!(value["encoder"]["streams"][0]["id"], 1, "copied streams get fresh ids");
    let (status, value) = route(&mut state, "DELETE", "/api/encoders/3", "");
    ok_json(status, &value);
    assert_eq!(value["removed"]["name"], "Main A copy");
    assert_eq!(route(&mut state, "DELETE", "/api/encoders/3", "").0, 404);
    assert_eq!(route(&mut state, "GET", "/api/encoders/99", "").0, 404);
    assert_eq!(route(&mut state, "PUT", "/api/encoders/abc", "{}").0, 400);
    assert_eq!(route(&mut state, "DELETE", "/api/encoders", "").0, 405);

    // Reload from disk: encoders + streams survive with identical JSON view.
    let (status, before) = route(&mut state, "GET", "/api/encoders", "");
    ok_json(status, &before);
    let mut reloaded = AppState::load_or_new(&state_path).unwrap();
    let (status, after) = route(&mut reloaded, "GET", "/api/encoders", "");
    ok_json(status, &after);
    assert_eq!(before, after);
    assert_eq!(after["encoders"].as_array().unwrap().len(), 2);
    assert_eq!(after["encoders"][0]["streams"][0]["video_codec"], "h264");
    // Legacy state without `encoders` still loads.
    let mut legacy = state.to_persist_json();
    legacy.as_object_mut().unwrap().remove("encoders");
    let loaded = AppState::from_persist_json(&legacy).unwrap();
    assert!(loaded.encoders.is_empty());

    let _ = fs::remove_dir_all(&dir);
}

/* ------------------------------------------------------------------------- */
/* Packages: variants, preview, materialization, static preview pages         */
/* ------------------------------------------------------------------------- */

#[test]
fn package_variants_preview_materialization_and_standalone_pages() {
    let dir = temp_dir("packages");
    let pkg_dir = dir.join("packages");
    fs::create_dir_all(&pkg_dir).unwrap();
    std::env::set_var(PACKAGE_DIR_ENV, &pkg_dir);
    let mut state = AppState::new();

    // Create package; variants start empty.
    let (status, value) = route(
        &mut state,
        "POST",
        "/api/packages",
        r#"{"name":"Primary HLS","package_type":"hls","channel_id":2,"config":{"segment_duration":2}}"#,
    );
    assert_eq!(created(status, &value), 1);
    assert_eq!(value["package"]["variants"], json!([]));

    // Variant add + validation.
    let (status, value) = route(
        &mut state,
        "POST",
        "/api/packages/1/variants",
        r#"{"name":" 1080p ","rendition":"1080p","video_stream":"video-0","audio_stream":"audio-0","config":{"playlist":"index.m3u8"}}"#,
    );
    assert_eq!(status, 201);
    assert_eq!(value["variant"]["id"], 1);
    assert_eq!(value["variant"]["name"], "1080p");
    assert_eq!(value["variant"]["rendition"], "1080p");
    assert_eq!(value["variant"]["config"]["playlist"], "index.m3u8");
    assert_eq!(value["package"]["variants"].as_array().unwrap().len(), 1);
    for bad in [
        r#"{}"#,
        r#"{"name":"   "}"#,
        r#"{"name":"1080p"}"#,
        r#"{"name":"x","config":[1]}"#,
        r#"{"name":"x","rendition":5}"#,
    ] {
        let (status, value) = route(&mut state, "POST", "/api/packages/1/variants", bad);
        assert_eq!(status, 400, "body {bad:?} -> {value}");
    }
    assert_eq!(route(&mut state, "POST", "/api/packages/99/variants", r#"{"name":"x"}"#).0, 404);

    // Variant patch keeps unspecified fields, validates config.
    let (status, value) = route(
        &mut state,
        "PUT",
        "/api/packages/1/variants/1",
        r#"{"name":"1080p HD","config":{"dvr":true}}"#,
    );
    ok_json(status, &value);
    assert_eq!(value["variant"]["name"], "1080p HD");
    assert_eq!(value["variant"]["rendition"], "1080p");
    assert_eq!(value["variant"]["config"]["dvr"], true);
    assert_eq!(route(&mut state, "PUT", "/api/packages/1/variants/1", r#"{"config":"nope"}"#).0, 400);
    assert_eq!(route(&mut state, "PUT", "/api/packages/1/variants/1", r#"{"name":""}"#).0, 400);
    assert_eq!(route(&mut state, "PUT", "/api/packages/1/variants/99", r#"{"name":"x"}"#).0, 400);

    // Duplicate + remove variant, list variants.
    let (status, value) = route(&mut state, "POST", "/api/packages/1/variants/1/copy", "");
    assert_eq!(status, 201);
    assert_eq!(value["variant"]["name"], "1080p HD copy");
    assert_eq!(value["variant"]["id"], 2);
    let (status, value) = route(&mut state, "GET", "/api/packages/1/variants", "");
    ok_json(status, &value);
    assert_eq!(value["variants"].as_array().unwrap().len(), 2);
    let (status, value) = route(&mut state, "DELETE", "/api/packages/1/variants/2", "");
    ok_json(status, &value);
    assert_eq!(value["removed"]["name"], "1080p HD copy");
    assert_eq!(value["package"]["variants"].as_array().unwrap().len(), 1);
    assert_eq!(route(&mut state, "DELETE", "/api/packages/1/variants/2", "").0, 400);

    // Materialization status before materializing.
    let (status, value) = route(&mut state, "GET", "/api/packages/1/materialization", "");
    ok_json(status, &value);
    assert_eq!(value["materialized"], false);
    assert_eq!(value["files"], json!([]));
    assert_eq!(value["manifest"], "index.m3u8");
    let (status, value) = route(&mut state, "GET", "/api/packages/1/preview", "");
    ok_json(status, &value);
    assert_eq!(value["materialized"], false);
    assert_eq!(value["preview_page"], "/preview/hls.html?stream=/packages/1/index.m3u8");
    assert_eq!(value["stream_url"], Value::Null);

    // Materialize + status + preview. Variant 1 also produces its own
    // playlist/segment under variants/1/ plus a master playlist.
    let (status, value) = route(&mut state, "POST", "/api/packages/1/materialize", "");
    ok_json(status, &value);
    let written_files = value["files"].as_array().unwrap();
    assert_eq!(written_files.len(), 5, "top-level 2 + variant 2 + master playlist");
    let written_text: Vec<String> = written_files
        .iter()
        .map(|entry| entry.as_str().unwrap().replace('\\', "/"))
        .collect();
    assert!(written_text.iter().any(|path| path.ends_with("1/index.m3u8")));
    assert!(written_text.iter().any(|path| path.ends_with("1/master.m3u8")));
    assert!(written_text.iter().any(|path| path.ends_with("1/variants/1/index.m3u8")));
    assert!(written_text.iter().any(|path| path.ends_with("1/variants/1/seg000000.ts")));
    let (status, value) = route(&mut state, "GET", "/api/packages/1/materialization", "");
    ok_json(status, &value);
    assert_eq!(value["materialized"], true);
    assert_eq!(value["manifest"], "index.m3u8");
    assert_eq!(value["files"].as_array().unwrap().len(), 5);
    assert_eq!(value["stream_url"], "/packages/1/index.m3u8");
    assert_eq!(value["master_url"], "/packages/1/master.m3u8");
    assert_eq!(value["master_preview"], "/preview/hls.html?stream=/packages/1/master.m3u8");
    let variant_status = &value["variants"][0];
    assert_eq!(variant_status["id"], 1);
    assert_eq!(variant_status["name"], "1080p HD");
    assert_eq!(variant_status["materialized"], true);
    assert_eq!(variant_status["manifest"], "index.m3u8");
    assert_eq!(variant_status["files"].as_array().unwrap().len(), 2);
    assert_eq!(
        variant_status["stream_url"],
        "/packages/1/variants/1/index.m3u8"
    );
    assert_eq!(
        variant_status["preview_page"],
        "/preview/hls.html?stream=/packages/1/variants/1/index.m3u8"
    );
    let (status, value) = route(&mut state, "GET", "/api/packages/1/preview", "");
    ok_json(status, &value);
    assert_eq!(value["materialized"], true);
    assert_eq!(value["package"]["variants"][0]["name"], "1080p HD");
    assert_eq!(value["preview_page"], "/preview/hls.html?stream=/packages/1/index.m3u8");
    // Served per-variant playlist, variant segment and master playlist.
    let master = route_http(&mut state, "GET", "/packages/1/master.m3u8", "");
    assert_eq!(master.status, 200);
    match &master.body {
        ResponseBody::File { content_type, bytes } => {
            assert_eq!(content_type, "application/vnd.apple.mpegurl");
            let text = String::from_utf8(bytes.clone()).unwrap();
            assert!(text.starts_with("#EXTM3U"));
            assert!(text.contains("#EXT-X-STREAM-INF:"));
            assert!(text.contains("variants/1/index.m3u8"));
            assert!(text.contains("NAME=\"1080p HD\""));
        }
        other => panic!("expected File, got {other:?}"),
    }
    let variant_playlist = route_http(&mut state, "GET", "/packages/1/variants/1/index.m3u8", "");
    assert_eq!(variant_playlist.status, 200);
    assert!(matches!(&variant_playlist.body, ResponseBody::File { content_type, bytes } if content_type == "application/vnd.apple.mpegurl" && String::from_utf8_lossy(bytes).contains("#EXT-X-ENDLIST")));
    let variant_segment = route_http(&mut state, "GET", "/packages/1/variants/1/seg000000.ts", "");
    assert_eq!(variant_segment.status, 200);
    assert!(matches!(&variant_segment.body, ResponseBody::File { content_type, bytes } if content_type == "video/mp2t" && bytes.len() == 188 && bytes[0] == 0x47));

    // Copy package carries configuration + variants.
    let (status, value) = route(&mut state, "POST", "/api/packages/1/copy", "");
    assert_eq!(status, 201);
    assert_eq!(value["id"], 2);
    assert_eq!(value["package"]["name"], "Primary HLS copy");
    assert_eq!(value["package"]["variants"].as_array().unwrap().len(), 1);
    assert_eq!(value["package"]["variants"][0]["name"], "1080p HD");

    // DASH package materializes a valid MPD and points at the DASH preview page.
    let (status, value) = route(&mut state, "POST", "/api/packages", r#"{"name":"DASH","package_type":"dash"}"#);
    assert_eq!(created(status, &value), 3);
    let (status, _) = route(&mut state, "POST", "/api/packages/3/materialize", "");
    assert_eq!(status, 200);
    let (status, value) = route(&mut state, "GET", "/api/packages/3/preview", "");
    ok_json(status, &value);
    assert_eq!(value["manifest"], "manifest.mpd");
    assert_eq!(value["preview_page"], "/preview/dash.html?stream=/packages/3/manifest.mpd");
    assert_eq!(value["stream_url"], "/packages/3/manifest.mpd");

    // Served artifacts have proper content types and bytes.
    let response = route_http(&mut state, "GET", "/packages/1/index.m3u8", "");
    assert_eq!(response.status, 200);
    match &response.body {
        ResponseBody::File { content_type, bytes } => {
            assert_eq!(content_type, "application/vnd.apple.mpegurl");
            let text = String::from_utf8(bytes.clone()).unwrap();
            assert!(text.starts_with("#EXTM3U"));
            assert!(text.contains("#EXT-X-ENDLIST"));
        }
        other => panic!("expected File, got {other:?}"),
    }
    let response = route_http(&mut state, "GET", "/packages/1/seg000000.ts", "");
    assert_eq!(response.status, 200);
    match &response.body {
        ResponseBody::File { content_type, bytes } => {
            assert_eq!(content_type, "video/mp2t");
            assert_eq!(bytes.len(), 188);
            assert_eq!(bytes[0], 0x47);
        }
        other => panic!("expected File, got {other:?}"),
    }
    let response = route_http(&mut state, "GET", "/packages/3/manifest.mpd", "");
    assert_eq!(response.status, 200);
    match &response.body {
        ResponseBody::File { content_type, bytes } => {
            assert_eq!(content_type, "application/dash+xml");
            assert!(String::from_utf8_lossy(bytes).contains("<MPD"));
        }
        other => panic!("expected File, got {other:?}"),
    }
    // Unknown files, traversal attempts and unmaterialized packages are JSON 404.
    for path in [
        "/packages/1/missing.txt",
        "/packages/1/..",
        "/packages/99/index.m3u8",
        "/packages/abc/index.m3u8",
    ] {
        let response = route_http(&mut state, "GET", path, "");
        assert_eq!(response.status, 404, "path {path}");
        assert!(matches!(response.body, ResponseBody::Json(_)));
    }

    // Standalone preview pages + assets are embedded and served with CSP.
    let hls = route_http(&mut state, "GET", "/preview/hls.html", "");
    assert_eq!(hls.status, 200);
    let hls_body = match &hls.body {
        ResponseBody::Asset(asset) => {
            assert_eq!(asset.path, "/preview/hls.html");
            assert!(asset.content_type.starts_with("text/html"));
            asset.body
        }
        other => panic!("expected Asset, got {other:?}"),
    };
    assert!(hls_body.contains("HLS Live Stream Preview"));
    assert!(hls_body.contains("<video id=\"hls-player\""));
    assert!(hls_body.contains("?stream="));
    assert!(hls_body.contains("/ui/preview.js"));
    let dash = route_http(&mut state, "GET", "/preview/dash.html", "");
    assert_eq!(dash.status, 200);
    let dash_body = match &dash.body {
        ResponseBody::Asset(asset) => {
            assert_eq!(asset.path, "/preview/dash.html");
            asset.body
        }
        other => panic!("expected Asset, got {other:?}"),
    };
    assert!(dash_body.contains("MPEG-DASH Live Stream Preview"));
    assert!(dash_body.contains("<video id=\"dash-player\""));
    assert!(dash_body.contains("?stream="));
    let js = route_http(&mut state, "GET", "/ui/preview.js", "");
    assert!(matches!(&js.body, ResponseBody::Asset(asset) if asset.content_type.starts_with("text/javascript")));
    let css = route_http(&mut state, "GET", "/ui/preview.css", "");
    assert!(matches!(&css.body, ResponseBody::Asset(asset) if asset.content_type.starts_with("text/css")));
    let wrong_method = route_http(&mut state, "POST", "/preview/hls.html", "");
    assert_eq!(wrong_method.status, 405);

    // In-app caption route `/live/captions/<machine>/<channel>` serves the SPA shell.
    let captions = route_http(&mut state, "GET", "/live/captions/local/1", "");
    assert_eq!(captions.status, 200);
    assert!(matches!(captions.body, ResponseBody::Asset(asset) if asset.path == "/"));
    assert_eq!(route_http(&mut state, "GET", "/live/captions/local/abc", "").status, 404);
    assert_eq!(route_http(&mut state, "POST", "/live/captions/local/1", "").status, 405);

    // Package variants + packages persist in the state snapshot.
    let snapshot = state.to_persist_json();
    let restored = AppState::from_persist_json(&snapshot).unwrap();
    assert_eq!(restored.packages.get(1).unwrap().variants.len(), 1);
    assert_eq!(restored.packages.get(1).unwrap().variants[0].name, "1080p HD");
    assert_eq!(restored.packages.list().len(), 3);
    assert_eq!(restored.to_persist_json(), snapshot);

    std::env::remove_var(PACKAGE_DIR_ENV);
    let _ = fs::remove_dir_all(&dir);
}

/* ------------------------------------------------------------------------- */
/* Schedules: structured event editor, recurrence, channel preview            */
/* ------------------------------------------------------------------------- */

#[test]
fn schedule_events_recurrence_and_channel_caption_preview() {
    let mut state = AppState::new();
    let (status, value) = route(
        &mut state,
        "POST",
        "/api/channels",
        r#"{"name":"Studio A","source":"sdi://1","captioning":true,"video_stream":"video-0","audio_stream":"audio-0","program":"Evening News"}"#,
    );
    assert_eq!(created(status, &value), 1);
    route(
        &mut state,
        "POST",
        "/api/channels",
        r#"{"name":"Studio B","source":"sdi://2"}"#,
    );

    // Channel captioning preview: enabled channel returns cues + route.
    let (status, value) = route(&mut state, "POST", "/api/channels/1/preview", "");
    assert_eq!(status, 200, "{value}");
    let preview = &value["preview"];
    assert_eq!(preview["channel_id"], 1);
    assert_eq!(preview["captioning"], true);
    assert_eq!(preview["path"], "/live/captions/local/1");
    assert_eq!(preview["hash"], "#/live/captions/local/1");
    assert_eq!(preview["video_stream"], "video-0");
    let cues = preview["captions"].as_array().unwrap();
    assert!(cues.len() >= 2);
    assert!(cues[0]["text"].as_str().unwrap().contains("Studio A"));
    assert!(preview["program"] == "Evening News");
    // Disabled channel: no cues, captioning false.
    let (status, value) = route(&mut state, "POST", "/api/channels/2/preview", "");
    assert_eq!(status, 200);
    assert_eq!(value["preview"]["captioning"], false);
    assert_eq!(value["preview"]["captions"], json!([]));
    assert_eq!(route(&mut state, "POST", "/api/channels/99/preview", "").0, 404);
    assert_eq!(route(&mut state, "POST", "/api/channels/1/reset", "").0, 404);
    // Preview is read-only: channel stays in Waiting.
    let (_, channels) = route(&mut state, "GET", "/api/channels", "");
    assert_eq!(channels["channels"][0]["state"], "Waiting");

    // Create a weekly structured event; weekdays normalize (sorted, deduped, names accepted).
    let (status, value) = route(
        &mut state,
        "POST",
        "/api/schedules",
        r#"{"channel_id":1,"start_ms":1700000000000,"note":"[Weekly Mon,Wed,Fri] Show","recurrence":"Weekly","weekdays":[5,"mon",3,1,1]}"#,
    );
    assert_eq!(status, 201, "{value}");
    assert_eq!(value["id"], 1);
    assert_eq!(value["schedule"]["recurrence"], "weekly");
    assert_eq!(value["schedule"]["weekdays"], json!([1, 3, 5]));
    assert_eq!(value["schedule"]["fired"], false);

    // Full event fields.
    let start = 1_700_000_000_000u64;
    let body = json!({
        "channel_id": 1,
        "start_ms": start,
        "end_ms": start + 3_600_000,
        "range_start_ms": start,
        "range_end_ms": start + 30 * 86_400_000u64,
        "time_start": "9:05",
        "time_end": "10:30",
        "title": "  Morning News  ",
        "recurrence": "Daily",
        "weekdays": [1, 2, 3, 4, 5],
        "note": "Weekday bulletin"
    })
    .to_string();
    let (status, value) = route(&mut state, "POST", "/api/schedules", &body);
    assert_eq!(status, 201, "{value}");
    assert_eq!(value["id"], 2);
    let schedule = &value["schedule"];
    assert_eq!(schedule["recurrence"], "daily");
    assert_eq!(schedule["weekdays"], json!([1, 2, 3, 4, 5]));
    assert_eq!(schedule["end_ms"], start + 3_600_000);
    assert_eq!(schedule["range_start_ms"], start);
    assert_eq!(schedule["range_end_ms"], start + 30 * 86_400_000u64);
    assert_eq!(schedule["time_start"], "09:05");
    assert_eq!(schedule["time_end"], "10:30");
    assert_eq!(schedule["title"], "Morning News");

    // Event validation errors.
    for bad in [
        json!({"channel_id":1,"start_ms":100,"end_ms":100}),
        json!({"channel_id":1,"start_ms":100,"end_ms":50}),
        json!({"channel_id":1,"start_ms":100,"range_start_ms":200,"range_end_ms":100}),
        json!({"channel_id":1,"start_ms":100,"recurrence":"Yearly"}),
        json!({"channel_id":1,"start_ms":100,"recurrence":7}),
        json!({"channel_id":1,"start_ms":100,"weekdays":[9]}),
        json!({"channel_id":1,"start_ms":100,"weekdays":"Mon"}),
        json!({"channel_id":1,"start_ms":100,"weekdays":["Funday"]}),
        json!({"channel_id":1,"start_ms":100,"time_start":"25:00"}),
        json!({"channel_id":1,"start_ms":100,"time_end":"10:99"}),
        json!({"channel_id":1,"start_ms":100,"title":5}),
        json!({"channel_id":1,"start_ms":100,"title":"x".repeat(201)}),
    ] {
        let (status, value) = route(&mut state, "POST", "/api/schedules", &bad.to_string());
        assert_eq!(status, 400, "body {bad} -> {value}");
        assert!(value["error"].is_string());
    }
    let (status, value) = route(
        &mut state,
        "POST",
        "/api/schedules",
        r#"{"channel_id":1,"start_ms":100,"end_ms":50}"#,
    );
    assert_eq!(status, 400);
    assert!(value["error"].as_str().unwrap().contains("invalid range"));

    // POST /api/schedules/{id} updates event fields without losing others.
    let (status, value) = route(
        &mut state,
        "POST",
        "/api/schedules/2",
        r#"{"title":"Updated News","weekdays":[0,6],"recurrence":"monthly","time_end":"23:45"}"#,
    );
    ok_json(status, &value);
    let updated = &value["schedule"];
    assert_eq!(updated["id"], 2);
    assert_eq!(updated["title"], "Updated News");
    assert_eq!(updated["weekdays"], json!([0, 6]));
    assert_eq!(updated["recurrence"], "monthly");
    assert_eq!(updated["time_start"], "09:05");
    assert_eq!(updated["time_end"], "23:45");
    assert_eq!(updated["note"], "Weekday bulletin");
    assert_eq!(updated["end_ms"], start + 3_600_000);
    assert_eq!(route(&mut state, "POST", "/api/schedules/99", r#"{"title":"x"}"#).0, 404);
    assert_eq!(route(&mut state, "POST", "/api/schedules/2", r#"{"end_ms":1}"#).0, 400);
    assert_eq!(route(&mut state, "POST", "/api/schedules/abc", "{}").0, 400);
    // Existing contract: PUT /api/schedules/{id} stays 405.
    assert_eq!(route(&mut state, "PUT", "/api/schedules/1", "").0, 405);
    assert_eq!(route(&mut state, "POST", "/api/schedules/999", "{}").0, 404);

    // Recurrence: daily tick starts the channel and re-arms on the next day.
    let day = 86_400_000u64;
    let t0 = 1_800_000_000_000u64;
    let (_, ch) = route(&mut state, "POST", "/api/channels", r#"{"name":"Daily","source":"sdi://3"}"#);
    let channel_daily = ch["id"].as_u64().unwrap() as u32;
    let (status, value) = route(
        &mut state,
        "POST",
        "/api/schedules",
        &json!({"channel_id": channel_daily, "start_ms": t0, "recurrence": "daily", "title": "Daily show"}).to_string(),
    );
    assert_eq!(status, 201, "{value}");
    let daily_id = value["id"].as_u64().unwrap();
    let (status, value) = route(&mut state, "POST", "/api/schedules/tick", &json!({"now_ms": t0}).to_string());
    ok_json(status, &value);
    assert!(value["started"].as_array().unwrap().contains(&json!(channel_daily)));
    let (_, list) = route(&mut state, "GET", "/api/schedules", "");
    let daily = list["schedules"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == daily_id)
        .unwrap()
        .clone();
    assert_eq!(daily["fired"], false, "recurring schedule re-arms");
    assert_eq!(daily["start_ms"], t0 + day);

    // Daily with an end bound is exhausted after the bound: stays fired.
    let (_, ch) = route(&mut state, "POST", "/api/channels", r#"{"name":"Bounded","source":"sdi://4"}"#);
    let channel_bounded = ch["id"].as_u64().unwrap() as u32;
    let (status, value) = route(
        &mut state,
        "POST",
        "/api/schedules",
        &json!({"channel_id": channel_bounded, "start_ms": t0, "recurrence": "daily", "end_ms": t0 + day + 1000}).to_string(),
    );
    assert_eq!(status, 201, "{value}");
    let bounded_id = value["id"].as_u64().unwrap();
    // Tick one day later: schedule is due, channel starts, next occurrence (t0+2d) exceeds end_ms.
    let (status, value) = route(&mut state, "POST", "/api/schedules/tick", &json!({"now_ms": t0 + day + 500}).to_string());
    ok_json(status, &value);
    assert!(value["started"].as_array().unwrap().contains(&json!(channel_bounded)));
    let (_, list) = route(&mut state, "GET", "/api/schedules", "");
    let bounded = list["schedules"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == bounded_id)
        .unwrap()
        .clone();
    assert_eq!(bounded["fired"], true, "exhausted recurrence stays fired");
    assert_eq!(bounded["start_ms"], t0, "exhausted schedule keeps its last start");

    // Weekly advances 7 days; monthly advances one calendar month (UTC).
    let (_, ch) = route(&mut state, "POST", "/api/channels", r#"{"name":"Weekly","source":"sdi://5"}"#);
    let channel_weekly = ch["id"].as_u64().unwrap() as u32;
    let week_start = 1_800_000_000_000u64; // 2027-01-15T08:00:00Z (UTC)
    let (_, value) = route(
        &mut state,
        "POST",
        "/api/schedules",
        &json!({"channel_id": channel_weekly, "start_ms": week_start, "recurrence": "weekly"}).to_string(),
    );
    let weekly_id = value["id"].as_u64().unwrap();
    route(&mut state, "POST", "/api/schedules/tick", &json!({"now_ms": week_start}).to_string());
    let (_, list) = route(&mut state, "GET", "/api/schedules", "");
    let weekly = list["schedules"].as_array().unwrap().iter().find(|s| s["id"] == weekly_id).unwrap();
    assert_eq!(weekly["start_ms"], week_start + 7 * day);
    assert_eq!(weekly["fired"], false);

    let (_, ch) = route(&mut state, "POST", "/api/channels", r#"{"name":"Monthly","source":"sdi://6"}"#);
    let channel_monthly = ch["id"].as_u64().unwrap() as u32;
    let month_start = 1_800_000_000_000u64; // 2027-01-15T08:00:00Z -> 2027-02-15T08:00:00Z (+31 days)
    let (_, value) = route(
        &mut state,
        "POST",
        "/api/schedules",
        &json!({"channel_id": channel_monthly, "start_ms": month_start, "recurrence": "monthly"}).to_string(),
    );
    let monthly_id = value["id"].as_u64().unwrap();
    route(&mut state, "POST", "/api/schedules/tick", &json!({"now_ms": month_start}).to_string());
    let (_, list) = route(&mut state, "GET", "/api/schedules", "");
    let monthly = list["schedules"].as_array().unwrap().iter().find(|s| s["id"] == monthly_id).unwrap();
    assert_eq!(monthly["start_ms"], month_start + 31 * day, "January 15 + 1 month = February 15");
    assert_eq!(monthly["fired"], false);

    // Once schedules still fire once and stay fired.
    let (_, ch) = route(&mut state, "POST", "/api/channels", r#"{"name":"Once","source":"sdi://7"}"#);
    let channel_once = ch["id"].as_u64().unwrap() as u32;
    let (_, value) = route(
        &mut state,
        "POST",
        "/api/schedules",
        &json!({"channel_id": channel_once, "start_ms": t0}).to_string(),
    );
    let once_id = value["id"].as_u64().unwrap();
    route(&mut state, "POST", "/api/schedules/tick", &json!({"now_ms": t0}).to_string());
    let (_, list) = route(&mut state, "GET", "/api/schedules", "");
    let once = list["schedules"].as_array().unwrap().iter().find(|s| s["id"] == once_id).unwrap();
    assert_eq!(once["fired"], true);
    assert_eq!(once["start_ms"], t0);
    assert_eq!(once["recurrence"], "once");

    // Persist + reload keeps every structured event field.
    let snapshot = state.to_persist_json();
    let restored = AppState::from_persist_json(&snapshot).unwrap();
    assert_eq!(restored.next_schedule_id, state.next_schedule_id);
    assert_eq!(restored.to_persist_json(), snapshot);
    let restored_id2 = restored.schedules.iter().find(|s| s.id == 2).unwrap();
    assert_eq!(restored_id2.recurrence, "monthly");
    assert_eq!(restored_id2.weekdays, vec![0, 6]);
    assert_eq!(restored_id2.title.as_deref(), Some("Updated News"));
    assert_eq!(restored_id2.time_start.as_deref(), Some("09:05"));
    assert_eq!(restored_id2.time_end.as_deref(), Some("23:45"));
    assert_eq!(restored_id2.end_ms, Some(start + 3_600_000));

    // Legacy state documents (schedules without event fields) still load.
    let mut legacy = state.to_persist_json();
    legacy["schedules"] = json!([{"id": 1, "channel_id": 1, "start_ms": t0, "note": "legacy", "fired": false}]);
    let loaded = AppState::from_persist_json(&legacy).unwrap();
    assert_eq!(loaded.schedules[0].recurrence, "once");
    assert!(loaded.schedules[0].weekdays.is_empty());
    assert!(loaded.schedules[0].end_ms.is_none());
    assert_eq!(loaded.schedules[0].note.as_deref(), Some("legacy"));
}

/* ------------------------------------------------------------------------- */
/* Command protocol + channels regression: AddSchedule still uses defaults     */
/* ------------------------------------------------------------------------- */

#[test]
fn protocol_add_schedule_defaults_to_once_and_keeps_note() {
    let mut state = AppState::new();
    route(&mut state, "POST", "/api/channels", r#"{"name":"C","source":"sdi://1"}"#);
    let reply = ocstream::protocol::handle_command(
        &mut state,
        r#"{"command":"AddSchedule","data":{"channel_id":1,"start_ms":1700000000000,"note":"Opening"}}"#,
    );
    assert_eq!(reply[0]["data"]["schedule"]["recurrence"], "once");
    assert_eq!(reply[0]["data"]["schedule"]["weekdays"], json!([]));
    assert_eq!(reply[0]["data"]["schedule"]["note"], "Opening");
    assert_eq!(state.schedules.len(), 1);
}
