//! MediaFramework push policy recovered from the streaming service side.
//!
//! * A file's first attempt round gets 2 tries; every later round gets 1 try.
//! * Failed files wait 10 s between outer attempts and are dropped after 3 outer
//!   attempts.
//! * The master playlist is pushed once. Variant/media playlists are released only
//!   once every segment they reference has been pushed.
//! * MPD pushes are throttled to one per 6 s and must carry a strictly newer
//!   `publishTime` than the last accepted manifest.
//! * The first permanent failure emits a log/SNMP event.
//! * Backoff after a failed manifest push is 1 s; other segments 500 ms.

use std::collections::HashSet;

pub const FIRST_ATTEMPT_TRIES: u32 = 2;
pub const LATER_ATTEMPT_TRIES: u32 = 1;
pub const OUTER_ATTEMPT_LIMIT: u32 = 3;
pub const RETRY_INTERVAL_SECS: f64 = 10.0;
pub const MPD_PUBLISH_INTERVAL_SECS: f64 = 6.0;
pub const MANIFEST_BACKOFF_SECS: f64 = 1.0;
pub const SEGMENT_BACKOFF_SECS: f64 = 0.5;

pub fn local_try_budget(first_attempt: bool) -> u32 {
    if first_attempt {
        FIRST_ATTEMPT_TRIES
    } else {
        LATER_ATTEMPT_TRIES
    }
}

pub fn backoff_secs(file_name: &str) -> f64 {
    let lower = file_name.to_ascii_lowercase();
    if lower.ends_with(".m3u8") || lower.ends_with(".mpd") {
        MANIFEST_BACKOFF_SECS
    } else {
        SEGMENT_BACKOFF_SECS
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoundOutcome {
    /// Try the same file again right away within the current round.
    RetryLocal,
    /// Wait `RETRY_INTERVAL_SECS` and start a new round.
    ScheduleRetry,
    /// No outer attempts remain: drop the file.
    Drop,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileRetryState {
    /// Outer attempts started so far.
    pub outer_attempts: u32,
    /// Local tries left in the current round.
    pub tries_left: u32,
    pub dropped: bool,
}

impl FileRetryState {
    pub fn new() -> Self {
        Self { outer_attempts: 0, tries_left: 0, dropped: false }
    }

    /// Start a new outer attempt round (caller must wait the retry interval
    /// between rounds).
    pub fn begin_round(&mut self) {
        let first = self.outer_attempts == 0;
        self.outer_attempts += 1;
        self.tries_left = local_try_budget(first);
    }

    /// Report one local failure.
    pub fn local_failure(&mut self) -> RoundOutcome {
        if self.tries_left > 0 {
            self.tries_left -= 1;
        }
        if self.tries_left > 0 {
            RoundOutcome::RetryLocal
        } else if self.outer_attempts >= OUTER_ATTEMPT_LIMIT {
            self.dropped = true;
            RoundOutcome::Drop
        } else {
            RoundOutcome::ScheduleRetry
        }
    }
}

impl Default for FileRetryState {
    fn default() -> Self {
        Self::new()
    }
}

/// Master-playlist-once + variant release gating.
#[derive(Debug, Clone, Default)]
pub struct ManifestGate {
    pub master_pushed: bool,
    pub pushed_files: HashSet<String>,
}

impl ManifestGate {
    pub fn new() -> Self {
        Self::default()
    }

    /// Master playlists are pushed once; subsequent attempts are a no-op (`false`).
    pub fn push_master(&mut self, master_name: &str) -> bool {
        if self.master_pushed {
            return false;
        }
        self.master_pushed = true;
        self.pushed_files.insert(master_name.to_string());
        true
    }

    pub fn mark_pushed(&mut self, file_name: &str) {
        self.pushed_files.insert(file_name.to_string());
    }

    /// A variant playlist can be released only when every segment it references
    /// has already been pushed.
    pub fn variant_ready(&self, referenced_segments: &[String]) -> bool {
        referenced_segments
            .iter()
            .all(|seg| self.pushed_files.contains(seg))
    }
}

/// MPD 6 s throttle plus `publishTime` staleness guard.
#[derive(Debug, Clone, Default)]
pub struct MpdThrottle {
    pub last_publish_time: Option<String>,
    pub last_push_at_secs: Option<f64>,
    pub accepted_count: u32,
}

impl MpdThrottle {
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns true when the MPD with `publish_time` may be pushed at `now_secs`.
    pub fn allow(&self, publish_time: &str, now_secs: f64) -> bool {
        if let Some(last) = &self.last_publish_time {
            if publish_time <= last.as_str() {
                return false;
            }
        }
        if let Some(last_at) = self.last_push_at_secs {
            if now_secs - last_at < MPD_PUBLISH_INTERVAL_SECS {
                return false;
            }
        }
        true
    }

    /// Record an accepted push; returns false if it was throttled/stale.
    pub fn accept(&mut self, publish_time: &str, now_secs: f64) -> bool {
        if !self.allow(publish_time, now_secs) {
            return false;
        }
        self.last_publish_time = Some(publish_time.to_string());
        self.last_push_at_secs = Some(now_secs);
        self.accepted_count += 1;
        true
    }
}

/// First-failure event latch.
#[derive(Debug, Clone, Default)]
pub struct FirstFailureLatch {
    pub emitted: bool,
}

impl FirstFailureLatch {
    pub fn note_failure(&mut self, file_name: &str) -> Option<String> {
        if self.emitted {
            None
        } else {
            self.emitted = true;
            Some(format!("push failed: {file_name}"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_budget_and_three_outer_attempts() {
        let mut s = FileRetryState::new();
        s.begin_round(); // first round: 2 tries
        assert_eq!(s.tries_left, 2);
        assert_eq!(s.local_failure(), RoundOutcome::RetryLocal);
        assert_eq!(s.local_failure(), RoundOutcome::ScheduleRetry);
        assert_eq!(s.outer_attempts, 1);
        s.begin_round(); // later rounds: 1 try
        assert_eq!(s.tries_left, 1);
        assert_eq!(s.local_failure(), RoundOutcome::ScheduleRetry);
        s.begin_round();
        assert_eq!(s.local_failure(), RoundOutcome::Drop);
        assert!(s.dropped);
        assert_eq!(RETRY_INTERVAL_SECS, 10.0);
        assert_eq!(backoff_secs("index.m3u8"), 1.0);
        assert_eq!(backoff_secs("manifest.mpd"), 1.0);
        assert_eq!(backoff_secs("seg1.ts"), 0.5);
    }

    #[test]
    fn master_once_and_variant_release_gating() {
        let mut gate = ManifestGate::new();
        assert!(gate.push_master("master.m3u8"));
        assert!(!gate.push_master("master.m3u8"));
        let refs = vec!["seg1.ts".to_string(), "seg2.ts".to_string()];
        assert!(!gate.variant_ready(&refs));
        gate.mark_pushed("seg1.ts");
        assert!(!gate.variant_ready(&refs));
        gate.mark_pushed("seg2.ts");
        assert!(gate.variant_ready(&refs));
        assert!(gate.variant_ready(&[]));
    }

    #[test]
    fn mpd_throttle_and_publish_time_ordering() {
        let mut t = MpdThrottle::new();
        assert!(t.accept("2026-12-19T10:00:00Z", 100.0));
        // Stale publish time rejected regardless of interval.
        assert!(!t.accept("2026-12-19T10:00:00Z", 200.0));
        // Newer publish time but under 6 s since last push rejected.
        assert!(!t.accept("2026-12-19T10:00:06Z", 105.0));
        assert!(t.accept("2026-12-19T10:00:06Z", 106.0));
        assert!(!t.accept("2026-12-19T10:00:05Z", 120.0));
        assert_eq!(t.accepted_count, 2);
    }

    #[test]
    fn first_failure_latch_logs_once() {
        let mut latch = FirstFailureLatch::default();
        assert_eq!(latch.note_failure("seg0.ts").as_deref(), Some("push failed: seg0.ts"));
        assert_eq!(latch.note_failure("seg1.ts"), None);
    }
}
