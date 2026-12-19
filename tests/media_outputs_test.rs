//! Real ffmpeg-backed output package materialization tests.
//!
//! A short H.264/AAC source clip is generated with lavfi and materialized into
//! TransportStream, MP3 (including encoder fallback), CMAF (fragmented MP4 HLS
//! + DASH) and the pre-existing HLS/DASH/MP4 outputs. Outputs are verified with
//! container magic bytes / box structure, ffprobe codec and format queries and
//! full decode-to-null checks. Live/platform package materialization is checked
//! to emit only an explicit destination descriptor (never fake media).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use ocstream::http::{route, route_http, AppState, ResponseBody};
use ocstream::packages::{Package, PackageType, PACKAGE_DIR_ENV};
use serde_json::{json, Value};

static ENV_LOCK: Mutex<()> = Mutex::new(());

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

fn temp_dir(tag: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "ocstream-media-out-{tag}-{}-{stamp}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn ffmpeg_available() -> bool {
    Command::new("ffmpeg")
        .arg("-version")
        .output()
        .map(|out| out.status.success())
        .unwrap_or(false)
}

/// Generate a 2-second 320x180 H.264 + AAC 48 kHz source clip with lavfi.
fn generate_source(dir: &Path) -> PathBuf {
    let source = dir.join("source.mp4");
    let output = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=320x180:rate=15:duration=2",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000:duration=2",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-b:a",
            "64k",
            "-shortest",
        ])
        .arg(&source)
        .output()
        .expect("run ffmpeg to generate the lavfi source clip");
    assert!(
        output.status.success(),
        "ffmpeg source generation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(source.is_file() && fs::metadata(&source).unwrap().len() > 0);
    source
}

fn ffprobe_streams(path: &Path) -> String {
    let output = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "stream=codec_type,codec_name,width,height",
            "-of",
            "default=nw=1",
        ])
        .arg(path)
        .output()
        .expect("run ffprobe");
    assert!(
        output.status.success(),
        "ffprobe failed on {}: {}",
        path.display(),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn ffprobe_format(path: &Path) -> String {
    let output = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=format_name,duration",
            "-of",
            "default=nw=1",
        ])
        .arg(path)
        .output()
        .expect("run ffprobe format");
    assert!(
        output.status.success(),
        "ffprobe format failed on {}: {}",
        path.display(),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn decodes_cleanly(path: &Path) -> bool {
    Command::new("ffmpeg")
        .args(["-hide_banner", "-v", "error", "-i"])
        .arg(path)
        .args(["-f", "null", "-"])
        .output()
        .map(|out| out.status.success())
        .unwrap_or(false)
}

/// Parse the 4-character type of each top-level ISO-BMFF box.
fn top_level_boxes(bytes: &[u8]) -> Vec<String> {
    let mut boxes = Vec::new();
    let mut offset = 0usize;
    while offset + 8 <= bytes.len() {
        let size = u32::from_be_bytes([
            bytes[offset],
            bytes[offset + 1],
            bytes[offset + 2],
            bytes[offset + 3],
        ]) as usize;
        let kind = String::from_utf8_lossy(&bytes[offset + 4..offset + 8]).into_owned();
        boxes.push(kind);
        if size < 8 {
            break;
        }
        offset = match offset.checked_add(size) {
            Some(next) if next <= bytes.len() => next,
            _ => break,
        };
    }
    boxes
}

fn mp3_magic(bytes: &[u8]) -> bool {
    bytes.starts_with(b"ID3")
        || (bytes.len() >= 2 && bytes[0] == 0xFF && (bytes[1] & 0xE0) == 0xE0)
}

fn ts_packets_synced(bytes: &[u8]) -> bool {
    if bytes.len() < 188 * 3 || bytes[0] != 0x47 {
        return false;
    }
    let mut offset = 0usize;
    let mut checked = 0usize;
    while offset < bytes.len() && checked < 8 {
        if bytes[offset] != 0x47 {
            return false;
        }
        offset += 188;
        checked += 1;
    }
    checked >= 3
}

fn package_file(paths: &[PathBuf], suffix: &str) -> PathBuf {
    paths
        .iter()
        .find(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.ends_with(suffix))
        })
        .unwrap_or_else(|| panic!("no materialized file ending with {suffix}: {paths:?}"))
        .clone()
}

#[test]
fn ffmpeg_materializes_transportstream_mp3_cmaf_and_existing_formats() {
    if !ffmpeg_available() {
        eprintln!("skipping real ffmpeg materialization test: ffmpeg not available");
        return;
    }
    let dir = temp_dir("formats");
    let source = generate_source(&dir);
    let src_text = source.to_string_lossy().to_string();
    let base = dir.join("packages");

    let make = |id: u32, name: &str, kind: PackageType, config: Value| Package {
        id,
        name: name.into(),
        package_type: kind,
        channel_id: None,
        config,
        variants: Vec::new(),
    };

    // --- TransportStream (.ts always when source_file is configured) ---
    let ts_pkg = make(
        1,
        "TS Out",
        PackageType::TransportStream,
        json!({"source_file": src_text}),
    );
    let ts_files = ts_pkg.materialize_in(&base).expect("materialize TS");
    let ts_path = package_file(&ts_files, ".ts");
    assert_eq!(ts_path.file_name().unwrap(), "TS_Out.ts");
    let ts_bytes = fs::read(&ts_path).unwrap();
    assert!(ts_bytes.len() >= 188 * 3);
    assert!(ts_packets_synced(&ts_bytes), "TS sync bytes at 188-byte packet boundaries");
    let ts_probe = ffprobe_streams(&ts_path);
    assert!(ts_probe.contains("codec_name=h264"), "{ts_probe}");
    assert!(ts_probe.contains("codec_name=aac"), "{ts_probe}");
    let ts_format = ffprobe_format(&ts_path);
    assert!(ts_format.contains("mpegts"), "{ts_format}");
    assert!(decodes_cleanly(&ts_path), "TS output decodes cleanly");

    // TS variant ladder transcodes to the variant target size/bitrate.
    let mut ts_variant_pkg = make(
        2,
        "TS Ladder",
        PackageType::TransportStream,
        json!({}),
    );
    ts_variant_pkg.variants.push(ocstream::packages::PackageVariant {
        id: 1,
        name: "Small".into(),
        rendition: "90p".into(),
        video_stream: String::new(),
        audio_stream: String::new(),
        config: json!({"width": 160, "height": 90, "video_bitrate_kbps": 180, "source_file": src_text}),
    });
    let ts_variant_files = ts_variant_pkg
        .materialize_in(&base)
        .expect("materialize TS variant");
    let variant_ts = package_file(&ts_variant_files, "Small.ts");
    let variant_probe = ffprobe_streams(&variant_ts);
    assert!(variant_probe.contains("width=160"), "{variant_probe}");
    assert!(variant_probe.contains("height=90"), "{variant_probe}");
    assert!(decodes_cleanly(&variant_ts));

    // --- MP3 (real libmp3lame encode) ---
    let mp3_pkg = make(
        3,
        "MP3 Out",
        PackageType::Mp3,
        json!({"source_file": src_text, "audio_bitrate_kbps": 128}),
    );
    let mp3_files = mp3_pkg.materialize_in(&base).expect("materialize MP3");
    let mp3_path = package_file(&mp3_files, ".mp3");
    assert_eq!(mp3_path.file_name().unwrap(), "MP3_Out.mp3");
    let mp3_bytes = fs::read(&mp3_path).unwrap();
    assert!(mp3_bytes.len() > 4096, "MP3 output bytes {}", mp3_bytes.len());
    assert!(mp3_magic(&mp3_bytes), "MP3 starts with ID3 tag or MPEG frame sync");
    let mp3_probe = ffprobe_streams(&mp3_path);
    assert!(mp3_probe.contains("codec_name=mp3"), "{mp3_probe}");
    assert!(!mp3_probe.contains("codec_type=video"), "MP3 must be audio-only: {mp3_probe}");
    let mp3_format = ffprobe_format(&mp3_path);
    assert!(mp3_format.contains("mp3"), "{mp3_format}");
    let duration: f64 = mp3_format
        .lines()
        .find_map(|line| line.strip_prefix("duration="))
        .and_then(|value| value.parse().ok())
        .unwrap_or(0.0);
    assert!((1.5..=2.6).contains(&duration), "MP3 duration {duration} for 2 s source ({mp3_format})");
    assert!(decodes_cleanly(&mp3_path), "MP3 decodes cleanly");

    // MP3 encoder fallback: an unavailable configured encoder must fall back
    // to a working MP3 encoder (libmp3lame / libshine / mp3) and still produce
    // a real MP3 file.
    let mp3_fallback = make(
        4,
        "MP3 Fallback",
        PackageType::Mp3,
        json!({
            "source_file": src_text,
            "mp3_encoder": "ocstream_definitely_missing_mp3_encoder"
        }),
    );
    let fallback_files = mp3_fallback
        .materialize_in(&base)
        .expect("MP3 fallback succeeds when configured encoder is missing");
    let fallback_path = package_file(&fallback_files, "MP3_Fallback.mp3");
    let fallback_bytes = fs::read(&fallback_path).unwrap();
    assert!(mp3_magic(&fallback_bytes));
    let fallback_probe = ffprobe_streams(&fallback_path);
    assert!(fallback_probe.contains("codec_name=mp3"), "{fallback_probe}");
    assert!(decodes_cleanly(&fallback_path));

    // --- CMAF (fragmented MP4 HLS + DASH) ---
    let cmaf_pkg = make(
        5,
        "CMAF Out",
        PackageType::Cmaf,
        json!({"source_file": src_text}),
    );
    let cmaf_files = cmaf_pkg.materialize_in(&base).expect("materialize CMAF");
    assert!(!cmaf_files.is_empty());
    let cmaf_dir = base.join("5");
    let cmaf_playlist = cmaf_dir.join("index.m3u8");
    let cmaf_init = cmaf_dir.join("init.mp4");
    let cmaf_mpd = cmaf_dir.join("manifest.mpd");
    for required in [&cmaf_playlist, &cmaf_init, &cmaf_mpd] {
        assert!(required.is_file(), "missing CMAF file {}", required.display());
    }
    let playlist_text = fs::read_to_string(&cmaf_playlist).unwrap();
    assert!(playlist_text.starts_with("#EXTM3U"), "{playlist_text}");
    assert!(playlist_text.contains("#EXT-X-MAP:URI=\"init.mp4\""), "{playlist_text}");
    assert!(playlist_text.contains("#EXT-X-ENDLIST"), "{playlist_text}");
    assert!(playlist_text.contains(".m4s"), "{playlist_text}");
    let mpd_text = fs::read_to_string(&cmaf_mpd).unwrap();
    assert!(mpd_text.contains("<MPD "), "{mpd_text}");
    assert!(mpd_text.contains("</MPD>"), "{mpd_text}");
    assert!(mpd_text.contains("mimeType=\"video/mp4\""), "{mpd_text}");

    let init_bytes = fs::read(&cmaf_init).unwrap();
    let init_boxes = top_level_boxes(&init_bytes);
    assert_eq!(init_boxes.first().map(String::as_str), Some("ftyp"), "{init_boxes:?}");
    assert!(init_boxes.iter().any(|kind| kind == "moov"), "{init_boxes:?}");
    assert!(init_bytes.windows(4).any(|w| w == b"ftyp"));
    assert!(init_bytes.windows(4).any(|w| w == b"moov"));

    let media_segments: Vec<PathBuf> = fs::read_dir(&cmaf_dir)
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension().and_then(|e| e.to_str()) == Some("m4s")
                && path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|name| name.starts_with("seg"))
        })
        .collect();
    assert!(!media_segments.is_empty(), "CMAF HLS media segments present");
    let mut seg_bytes = Vec::new();
    for segment in &media_segments {
        let bytes = fs::read(segment).unwrap();
        assert!(bytes.len() > 1000, "segment {} too small", segment.display());
        let boxes = top_level_boxes(&bytes);
        assert!(boxes.iter().any(|kind| kind == "moof"), "{segment:?}: {boxes:?}");
        assert!(boxes.iter().any(|kind| kind == "mdat"), "{segment:?}: {boxes:?}");
        if seg_bytes.is_empty() {
            seg_bytes = bytes;
        }
    }
    assert!(seg_bytes.windows(4).any(|w| w == b"moof"));
    assert!(seg_bytes.windows(4).any(|w| w == b"mdat"));

    // DASH side of CMAF also has fMP4 init + media chunks + MPD template.
    let dash_init = cmaf_dir.join("init-stream0.m4s");
    let dash_chunk = cmaf_dir.join("chunk-stream0-00001.m4s");
    assert!(dash_init.is_file(), "DASH init-stream0.m4s missing");
    assert!(dash_chunk.is_file(), "DASH chunk-stream0-00001.m4s missing");
    let dash_init_boxes = top_level_boxes(&fs::read(&dash_init).unwrap());
    assert_eq!(dash_init_boxes.first().map(String::as_str), Some("ftyp"));
    assert!(dash_init_boxes.iter().any(|kind| kind == "moov"));
    let dash_chunk_boxes = top_level_boxes(&fs::read(&dash_chunk).unwrap());
    assert!(dash_chunk_boxes.iter().any(|kind| kind == "moof"));
    assert!(dash_chunk_boxes.iter().any(|kind| kind == "mdat"));
    assert!(mpd_text.contains("init-stream$RepresentationID$.m4s"), "{mpd_text}");
    assert!(mpd_text.contains("chunk-stream$RepresentationID$-$Number%05d$.m4s"), "{mpd_text}");

    // ffprobe + full decode of the CMAF fMP4 HLS playlist.
    let cmaf_probe = ffprobe_streams(&cmaf_playlist);
    assert!(cmaf_probe.contains("codec_name=h264"), "{cmaf_probe}");
    assert!(cmaf_probe.contains("codec_name=aac"), "{cmaf_probe}");
    assert!(decodes_cleanly(&cmaf_playlist), "CMAF HLS playlist decodes cleanly");

    // --- Pre-existing HLS / DASH / MP4 outputs remain real ffmpeg outputs ---
    let hls_pkg = make(6, "HLS Out", PackageType::Hls, json!({"source_file": src_text}));
    let hls_files = hls_pkg.materialize_in(&base).expect("materialize HLS");
    let hls_playlist = base.join("6").join("index.m3u8");
    let hls_text = fs::read_to_string(&hls_playlist).unwrap();
    assert!(hls_text.contains("#EXTINF"), "{hls_text}");
    assert!(hls_text.contains("#EXT-X-ENDLIST"), "{hls_text}");
    let hls_segment = package_file(&hls_files, ".ts");
    assert!(hls_segment.starts_with(base.join("6")));
    assert_eq!(fs::read(&hls_segment).unwrap()[0], 0x47);
    let hls_probe = ffprobe_streams(&hls_playlist);
    assert!(hls_probe.contains("codec_name=h264"), "{hls_probe}");
    assert!(hls_probe.contains("codec_name=aac"), "{hls_probe}");
    assert!(decodes_cleanly(&hls_playlist));

    let dash_pkg = make(7, "DASH Out", PackageType::Dash, json!({"source_file": src_text}));
    dash_pkg.materialize_in(&base).expect("materialize DASH");
    let dash_mpd = base.join("7").join("manifest.mpd");
    let dash_text = fs::read_to_string(&dash_mpd).unwrap();
    assert!(dash_text.contains("<MPD "), "{dash_text}");
    assert!(dash_text.contains("</MPD>"), "{dash_text}");
    assert!(base.join("7").join("init-stream0.m4s").is_file());
    assert!(base.join("7").join("chunk-stream0-00001.m4s").is_file());
    let dash_chunk_bytes = fs::read(base.join("7").join("chunk-stream0-00001.m4s")).unwrap();
    let dash_chunk_kinds = top_level_boxes(&dash_chunk_bytes);
    assert!(dash_chunk_kinds.iter().any(|kind| kind == "moof"), "{dash_chunk_kinds:?}");
    assert!(dash_chunk_kinds.iter().any(|kind| kind == "mdat"), "{dash_chunk_kinds:?}");

    let mp4_pkg = make(8, "MP4 Out", PackageType::Mp4, json!({"source_file": src_text}));
    let mp4_files = mp4_pkg.materialize_in(&base).expect("materialize MP4");
    let mp4_path = package_file(&mp4_files, "MP4_Out.mp4");
    let mp4_boxes = top_level_boxes(&fs::read(&mp4_path).unwrap());
    assert_eq!(mp4_boxes.first().map(String::as_str), Some("ftyp"), "{mp4_boxes:?}");
    assert!(mp4_boxes.iter().any(|kind| kind == "moov"), "{mp4_boxes:?}");
    let mp4_probe = ffprobe_streams(&mp4_path);
    assert!(mp4_probe.contains("width=320"), "{mp4_probe}");
    assert!(mp4_probe.contains("height=180"), "{mp4_probe}");
    assert!(mp4_probe.contains("codec_name=h264"), "{mp4_probe}");
    assert!(mp4_probe.contains("codec_name=aac"), "{mp4_probe}");
    assert!(decodes_cleanly(&mp4_path));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn routes_serve_real_outputs_and_report_live_platform_destinations_honestly() {
    if !ffmpeg_available() {
        eprintln!("skipping route materialization test: ffmpeg not available");
        return;
    }
    let _lock = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = temp_dir("routes");
    let source = generate_source(&dir);
    let src_text = source.to_string_lossy().to_string();
    let pkg_root = dir.join("packages");
    fs::create_dir_all(&pkg_root).unwrap();
    let _env = EnvGuard::set(PACKAGE_DIR_ENV, pkg_root.as_os_str());

    let mut state = AppState::new();

    // Real TS, MP3 and CMAF packages through the REST API.
    for (name, kind, expected_manifest, expected_url_suffix) in [
        ("TS Route", "transportstream", "TS_Route.ts", "/TS_Route.ts"),
        ("MP3 Route", "mp3", "MP3_Route.mp3", "/MP3_Route.mp3"),
        ("CMAF Route", "cmaf", "index.m3u8", "/index.m3u8"),
    ] {
        let body = json!({
            "name": name,
            "package_type": kind,
            "config": {"source_file": src_text},
        });
        let (status, created) = route(&mut state, "POST", "/api/packages", &body.to_string());
        assert_eq!(status, 201, "create {kind}: {created}");
        let id = created["id"].as_u64().unwrap();
        let (status, materialized) = route(
            &mut state,
            "POST",
            &format!("/api/packages/{id}/materialize"),
            "",
        );
        assert_eq!(status, 200, "materialize {kind}: {materialized}");
        let (status, status_json) = route(
            &mut state,
            "GET",
            &format!("/api/packages/{id}/materialization"),
            "",
        );
        assert_eq!(status, 200, "{status_json}");
        assert_eq!(status_json["materialized"], true, "{kind}: {status_json}");
        assert_eq!(status_json["manifest"], expected_manifest, "{kind}: {status_json}");
        let url = status_json["stream_url"].as_str().unwrap_or_else(|| panic!("{kind}: no stream_url {}", status_json));
        assert!(url.ends_with(expected_url_suffix), "{kind}: {url}");
        if kind == "cmaf" {
            assert_eq!(status_json["preview_page"], format!("/preview/hls.html?stream=/packages/{id}/index.m3u8"));
        }
        let response = route_http(&mut state, "GET", url, "");
        assert_eq!(response.status, 200, "{kind} artifact {url}");
        match response.body {
            ResponseBody::File { content_type, bytes } => {
                let expected_ct = match kind {
                    "transportstream" => "video/mp2t",
                    "mp3" => "audio/mpeg",
                    _ => "application/vnd.apple.mpegurl",
                };
                assert_eq!(content_type, expected_ct, "{kind}");
                assert!(!bytes.is_empty());
                if kind == "mp3" {
                    assert!(mp3_magic(&bytes));
                } else if kind == "transportstream" {
                    assert!(ts_packets_synced(&bytes));
                } else {
                    assert!(String::from_utf8_lossy(&bytes).contains("#EXT-X-MAP:URI=\"init.mp4\""));
                }
            }
            other => panic!("expected File, got {other:?}"),
        }
    }
    // CMAF init and media segment content types are served correctly.
    let (_, cmaf_status) = route(&mut state, "GET", "/api/packages/3/materialization", "");
    assert_eq!(cmaf_status["manifest"], "index.m3u8", "{cmaf_status}");
    let cmaf_init = route_http(&mut state, "GET", "/packages/3/init.mp4", "");
    assert_eq!(cmaf_init.status, 200);
    assert!(matches!(cmaf_init.body, ResponseBody::File { content_type, .. } if content_type == "video/mp4"));
    let cmaf_seg = route_http(&mut state, "GET", "/packages/3/seg000000.m4s", "");
    assert_eq!(cmaf_seg.status, 200);
    assert!(matches!(cmaf_seg.body, ResponseBody::File { content_type, .. } if content_type == "video/iso.segment"));

    // Live/platform package materialization without a target writes only an
    // explicit destination descriptor that says no media was produced.
    let (status, created) = route(
        &mut state,
        "POST",
        "/api/packages",
        &json!({"name": "RTMP Out", "package_type": "rtmp"}).to_string(),
    );
    assert_eq!(status, 201, "{created}");
    let live_id = created["id"].as_u64().unwrap();
    let (status, materialized) = route(
        &mut state,
        "POST",
        &format!("/api/packages/{live_id}/materialize"),
        "",
    );
    assert_eq!(status, 200, "{materialized}");
    let files: Vec<String> = materialized["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value.as_str().unwrap().to_string())
        .collect();
    assert_eq!(files.len(), 1, "{files:?}");
    assert!(files[0].ends_with("/descriptor.json"));
    let descriptor_path = PathBuf::from(&files[0]);
    let descriptor: Value =
        serde_json::from_str(&fs::read_to_string(&descriptor_path).unwrap()).unwrap();
    assert_eq!(descriptor["package_type"], "rtmp");
    assert_eq!(descriptor["kind"], "live_publish_destination");
    assert_eq!(descriptor["media_produced"], false);
    assert_eq!(descriptor["requires_live_publish"], true);
    assert_eq!(descriptor["publish_endpoint"], "/api/live/publish");
    assert!(descriptor["supported_protocols"]
        .as_array()
        .unwrap()
        .iter()
        .any(|value| value == "rtmp"));
    let text = descriptor["descriptor"].as_str().unwrap();
    assert!(text.contains("no media file materialized"), "{text}");
    assert!(!text.contains("placeholder"), "must not claim a placeholder media file: {text}");

    // With a publish target configured, materialization refuses for every
    // live/platform package type and never writes a fake media file.
    for kind in ["rtmp", "youtubelive", "facebooklive", "periscope", "rtmpazure"] {
        let body = json!({
            "name": format!("{kind} targeted"),
            "package_type": kind,
            "config": {
                "source_file": src_text,
                "target": format!("rtmp://127.0.0.1:1935/live/{kind}")
            },
        });
        let (status, created) = route(&mut state, "POST", "/api/packages", &body.to_string());
        assert_eq!(status, 201, "{kind}: {created}");
        let id = created["id"].as_u64().unwrap();
        let (status, value) = route(
            &mut state,
            "POST",
            &format!("/api/packages/{id}/materialize"),
            "",
        );
        assert_eq!(status, 500, "{kind}: {value}");
        let error = value["error"].as_str().unwrap();
        assert!(error.contains("live publish destination"), "{kind}: {error}");
        assert!(error.contains("POST /api/live/publish"), "{kind}: {error}");
        let materialized_dir = pkg_root.join(id.to_string());
        let entries: Vec<_> = fs::read_dir(&materialized_dir)
            .map(|iter| iter.flatten().map(|entry| entry.file_name()).collect())
            .unwrap_or_default();
        assert!(entries.is_empty(), "{kind}: no fake files written, found {entries:?}");
    }

    let _ = fs::remove_dir_all(&dir);
}
