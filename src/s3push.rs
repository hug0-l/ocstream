//! S3 Push / Deploy state machine (LV-OUT-01, LV-Q-05).
//!
//! Pure, network-free model of the observed S3 push behaviour: the object key is
//! `s3Path + fileName`, uploads are retried up to `max_attempts`, and streaming
//! completion is detected from the manifest content (`.m3u8` with `#EXT-X-ENDLIST`,
//! `.mpd` with closing `</MPD>`).  Actual HTTP transport lives outside this model.
use serde_json::{json, Value};

pub const DEFAULT_MAX_ATTEMPTS: u32 = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct S3PushState {
    pub bucket: String,
    /// Normalized prefix: empty or ending in `/`.
    pub s3_path: String,
    pub max_attempts: u32,
    pub uploaded: Vec<String>,
    /// Per-file attempt counters (file name -> attempts).
    pub attempts: Vec<(String, u32)>,
    pub failed: Vec<String>,
    pub manifest_complete: bool,
}

impl S3PushState {
    pub fn new(bucket: &str, s3_path: &str) -> Self {
        let mut prefix = s3_path.trim().to_string();
        if !prefix.is_empty() && !prefix.ends_with('/') {
            prefix.push('/');
        }
        Self {
            bucket: bucket.to_string(),
            s3_path: prefix,
            max_attempts: DEFAULT_MAX_ATTEMPTS,
            uploaded: Vec::new(),
            attempts: Vec::new(),
            failed: Vec::new(),
            manifest_complete: false,
        }
    }

    pub fn with_max_attempts(mut self, n: u32) -> Self {
        self.max_attempts = n.max(1);
        self
    }

    /// Object key: `s3Path + fileName`.
    pub fn object_key(&self, file_name: &str) -> String {
        format!("{}{}", self.s3_path, file_name)
    }

    fn bump(&mut self, file_name: &str) -> u32 {
        if let Some(e) = self.attempts.iter_mut().find(|(f, _)| f == file_name) {
            e.1 += 1;
            e.1
        } else {
            self.attempts.push((file_name.to_string(), 1));
            1
        }
    }

    /// Record a successful upload (idempotent on the uploaded list).
    pub fn upload_ok(&mut self, file_name: &str) {
        self.bump(file_name);
        if !self.uploaded.iter().any(|f| f == file_name) {
            self.uploaded.push(file_name.to_string());
        }
        self.failed.retain(|f| f != file_name);
    }

    /// Record a failed upload; returns `true` when another attempt is allowed.
    pub fn upload_failed(&mut self, file_name: &str) -> bool {
        let n = self.bump(file_name);
        if n >= self.max_attempts {
            if !self.failed.iter().any(|f| f == file_name) {
                self.failed.push(file_name.to_string());
            }
            false
        } else {
            true
        }
    }

    /// Observe a manifest's content; sets `manifest_complete` for finished HLS/DASH manifests.
    pub fn observe_manifest(&mut self, file_name: &str, content: &str) -> bool {
        let lower = file_name.to_ascii_lowercase();
        if lower.ends_with(".m3u8") && content.contains("#EXT-X-ENDLIST") {
            self.manifest_complete = true;
        } else if lower.ends_with(".mpd") && content.contains("</MPD>") {
            self.manifest_complete = true;
        }
        self.manifest_complete
    }

    pub fn is_complete(&self) -> bool {
        self.manifest_complete
    }

    pub fn to_json(&self) -> Value {
        json!({
            "bucket": self.bucket,
            "s3Path": self.s3_path,
            "maxAttempts": self.max_attempts,
            "uploaded": self.uploaded,
            "attempts": self.attempts.iter().map(|(f, n)| json!({"file": f, "attempts": n})).collect::<Vec<_>>(),
            "failed": self.failed,
            "manifestComplete": self.manifest_complete,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn object_key_joins_prefix() {
        let s = S3PushState::new("bucket", "out/cam1");
        assert_eq!(s.object_key("seg0001.ts"), "out/cam1/seg0001.ts");
        let s2 = S3PushState::new("bucket", "out/cam1/");
        assert_eq!(s2.object_key("seg0001.ts"), "out/cam1/seg0001.ts");
        let s3 = S3PushState::new("bucket", "");
        assert_eq!(s3.object_key("seg0001.ts"), "seg0001.ts");
    }

    #[test]
    fn retries_then_fails_at_max_attempts() {
        let mut s = S3PushState::new("b", "p").with_max_attempts(3);
        assert!(s.upload_failed("a.ts"));
        assert!(s.upload_failed("a.ts"));
        assert!(!s.upload_failed("a.ts"));
        assert!(s.failed.contains(&"a.ts".to_string()));
        let j = s.to_json();
        assert_eq!(j["attempts"][0]["attempts"], 3);
        // a later success clears failed and is recorded once
        s.upload_ok("a.ts");
        s.upload_ok("a.ts");
        assert!(!s.failed.contains(&"a.ts".to_string()));
        assert_eq!(s.uploaded.iter().filter(|f| *f == "a.ts").count(), 1);
    }

    #[test]
    fn manifest_completion_detection() {
        let mut s = S3PushState::new("b", "");
        assert!(!s.observe_manifest("master.m3u8", "#EXTM3U\nseg.ts\n"));
        assert!(s.observe_manifest("master.m3u8", "#EXTM3U\n#EXT-X-ENDLIST\n"));
        assert!(s.is_complete());
        let mut d = S3PushState::new("b", "");
        assert!(!d.observe_manifest("manifest.mpd", "<MPD><Period/>"));
        assert!(!d.observe_manifest("manifest.m3u8", "#EXTM3U"));
        assert!(d.observe_manifest("manifest.mpd", "<MPD></MPD>"));
        assert!(d.is_complete());
    }
}
