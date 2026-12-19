//! Live-style HLS segmenter backed by ffmpeg: splits an input (file/URL) into
//! `seg%06d.ts` segments plus an `index.m3u8` playlist.

use std::path::Path;
use std::process::Command;

use serde_json::{json, Value};

fn ffmpeg() -> String {
    std::env::var("FFMPEG_BIN").unwrap_or_else(|_| "ffmpeg".to_string())
}

/// Segment `input` into `out_dir` for `duration_secs` (bounded) or until the
/// source ends when `duration_secs` is `None`.
pub fn segment_hls(
    input: &str,
    out_dir: &Path,
    segment_secs: f64,
    duration_secs: Option<f64>,
    copy: bool,
) -> Result<Value, String> {
    let input = input.trim();
    if input.is_empty() {
        return Err("input is required".into());
    }
    if !(1.0..=60.0).contains(&segment_secs) {
        return Err("segment_secs must be 1..=60".into());
    }
    std::fs::create_dir_all(out_dir).map_err(|e| format!("create {}: {e}", out_dir.display()))?;
    let playlist = out_dir.join("index.m3u8");
    let seg_pattern = out_dir.join("seg%06d.ts");
    let mut cmd = Command::new(ffmpeg());
    cmd.args(["-hide_banner", "-loglevel", "error", "-y"]);
    if let Some(spec) = input.strip_prefix("lavfi:") {
        cmd.args(["-f", "lavfi", "-i", spec]);
    } else {
        cmd.args(["-i", input]);
    }
    if let Some(d) = duration_secs {
        cmd.arg("-t").arg(format!("{d}"));
    }
    if copy {
        cmd.args(["-c", "copy"]);
    } else {
        cmd.args(["-c:v", "libx264", "-preset", "veryfast", "-c:a", "aac"]);
    }
    cmd.args(["-f", "hls", "-hls_time", &format!("{segment_secs}"), "-hls_list_size", "0", "-hls_playlist_type", "vod", "-hls_segment_filename"])
        .arg(&seg_pattern)
        .arg(&playlist);
    let output = cmd.output().map_err(|e| format!("run ffmpeg: {e}"))?;
    if !output.status.success() {
        return Err(format!("ffmpeg hls failed: {}", String::from_utf8_lossy(&output.stderr).trim()));
    }
    let mut segments = Vec::new();
    let mut total = 0u64;
    if let Ok(entries) = std::fs::read_dir(out_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with("seg") && name.ends_with(".ts") {
                total += entry.metadata().map(|m| m.len()).unwrap_or(0);
                segments.push(name);
            }
        }
    }
    segments.sort();
    if segments.is_empty() || !playlist.is_file() {
        return Err("ffmpeg produced no HLS segments".into());
    }
    let playlist_text = std::fs::read_to_string(&playlist).unwrap_or_default();
    Ok(json!({
        "ok": true,
        "out_dir": out_dir.display().to_string(),
        "playlist": playlist.display().to_string(),
        "segments": segments,
        "segment_bytes": total,
        "has_endlist": playlist_text.contains("#EXT-X-ENDLIST"),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segments_real_media_into_hls() {
        let tmp = std::env::temp_dir().join(format!("ocstream-hls-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let src = tmp.join("src.ts");
        let status = Command::new(ffmpeg())
            .args([
                "-hide_banner", "-loglevel", "error", "-y",
                "-f", "lavfi", "-i", "testsrc2=size=320x180:rate=25:duration=3",
                "-f", "lavfi", "-i", "sine=frequency=1000:sample_rate=48000:duration=3",
                "-c:v", "mpeg2video", "-c:a", "mp2", "-f", "mpegts",
            ])
            .arg(&src)
            .status()
            .expect("ffmpeg available");
        assert!(status.success());
        let out_dir = tmp.join("hls");
        let report = segment_hls(src.to_string_lossy().as_ref(), &out_dir, 1.0, Some(3.0), true).unwrap();
        let segs = report["segments"].as_array().unwrap();
        assert!(segs.len() >= 2, "{segs:?}");
        assert_eq!(report["ok"], true);
        assert!(report["segment_bytes"].as_u64().unwrap() > 1000);
        let playlist = std::fs::read_to_string(out_dir.join("index.m3u8")).unwrap();
        assert!(playlist.starts_with("#EXTM3U"));
        assert!(playlist.contains("#EXTINF"));
        assert!(segment_hls("", &out_dir, 1.0, None, true).is_err());
        assert!(segment_hls("x", &out_dir, 0.1, None, true).is_err());
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
