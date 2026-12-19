//! Std-only HTTP/1.1 JSON server and routing table for OpenCapture Stream.
//!
//! Supported routes:
//!
//! | Method | Path | Purpose |
//! |--------|------|---------|
//! | GET    | `/health` | liveness + own product/service identity |
//! | GET    | `/api/version` | own product name/version (LV-ID-01) |
//! | GET    | `/api/channels` | list channels |
//! | POST   | `/api/channels` | create a channel (`name`, `source`, optional metadata) |
//! | PUT    | `/api/channels/{id}` | update a channel's configuration |
//! | POST   | `/api/channels/{id}/start` | `Waiting -> Queued -> Recording`, spawn all workers |
//! | POST   | `/api/channels/{id}/stop` | `Recording -> Pending`, exit program/preview, encode drains |
//! | POST   | `/api/channels/{id}/complete` | `Pending -> Complete`, exit encode |
//! | GET    | `/api/workers` | per-channel worker snapshot |
//! | GET/POST/PUT/DELETE | `/api/sources[/{id}]` | capture source store |
//! | GET/POST/PUT/DELETE | `/api/programs[/{id}]` | program store (renditions may be strings or structured trees) |
//! | GET/POST | `/api/programs/{id}/copy`, `/api/programs/{id}/renditions/{ri}/…` | program copy, segment trigger conditions, rendition audio tracks |
//! | GET/POST/PUT/DELETE | `/api/encoders[/{id}]`, `/api/encoders/presets`, `/api/encoders/{id}/copy` | encoders, guards, built-in stream presets |
//! | GET/POST/PUT/DELETE | `/api/encoders/{id}/streams[/{sid}[/copy]]` | validated encoder streams (preset, all presets, custom) |
//! | GET/POST/PUT/DELETE | `/api/packages[/{id}]`, `/api/packages/{id}/copy`, `/api/packages/{id}/variants[/{vid}[/copy]]` | output packages and variants |
//! | POST/GET | `/api/packages/{id}/materialize`, `/api/packages/{id}/materialization`, `/api/packages/{id}/preview` | materialized files, status and URL preview |
//! | GET/POST/PUT/DELETE | `/api/schedules[/{id}]`, `/api/schedules/tick` | scheduled channel activations with recurrence events |
//! | GET/POST/PUT/DELETE | `/api/assets[/{name}]` | uploaded asset library (`data/assets/`) |
//! | GET | `/packages/{id}/{file}`, `/live/captions/{machine}/{channel}` | materialized artifacts, SPA captions route |
//! | GET    | `/api/settings`, POST `/api/settings` | seven-section runtime settings |
//! | GET/POST | `/api/packages` | list / create output packages |
//! | GET/PUT/DELETE | `/api/packages/{id}` | read / update / remove one package |
//! | POST   | `/api/packages/{id}/materialize` | write real minimal files to `data/packages/<id>/` |
//! | GET    | `/api/outputs/config` | current S3 push/deploy output configuration |
//! | PUT/POST | `/api/outputs/config` | validate and replace the output configuration |
//! | POST   | `/api/outputs/push` | SigV4-signed HTTP(S) PUT of one object to the configured S3 endpoint |
//! | GET/POST | `/api/live/publish`, `/api/live/publish/{id}`, `/api/live/publish/{id}/{stop\|cancel}` | bounded outbound ffmpeg live publish jobs (RTMP/RTMPS/SRT/RIST/MPEG-TS/UDP/RTP/TCP) |
//! | POST   | `/api/config/import` | validate and apply configuration sections atomically |
//! | GET    | `/api/snmp` | current SNMP agent + OID map configuration and validation |
//! | GET/POST | `/api/snmp/agent`, `/api/snmp/agent/start`, `/api/snmp/agent/stop` | SNMPv2c UDP agent status / start / stop |
//! | GET    | `/api/pipelines` | per-channel media pipeline snapshots (ffmpeg HLS child, playlist, segments) |
//! | POST   | `/api/preview/replay` | fMP4 `ftyp`+`moov` init replay with duration patched at offset 32 |
//! | GET/POST/DELETE | `/api/preview/subscribers[/{id}[/poll]]` | preview polling subscribers (auto-close after 300 empty polls) |
//! | GET/POST | `/api/users`, `/api/users/{id}` | user store (GUID identifiers, PBKDF2 password hashes, permissions) |
//! | GET/POST | `/api/auth` | optional REST `token` requirement (`require_api_token`, default off) |
//! | GET/POST | `/api/push/queue`, `/api/push/queue/process` | push scheduler status / directory queue pass |
//! | GET    | `/` | embedded Web GUI (`text/html`) |
//! | GET    | `/ui/app.js` | embedded Web GUI script (`text/javascript`) |
//! | GET    | `/ui/style.css` | embedded Web GUI stylesheet (`text/css`) |
//!
//! The HTTP listener itself is plain HTTP/1.1 with one request per connection,
//! `Content-Length` bodies only, bounded header/body sizes and
//! `Connection: close` responses. Outbound network I/O is explicit: the
//! `POST /api/outputs/push` (and push queue) routes send SigV4-signed `PUT`
//! requests to `http://` or verified-TLS `https://` endpoints, and the
//! `/api/live/publish` routes start/stop bounded outbound ffmpeg publishers.

use std::fs;
use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{json, Map, Value};

use crate::captions;
use crate::channel::{ChannelDetails, ChannelError, ChannelManager, ChannelState, ChannelUpdate};
use crate::encoders::{self, EncoderError, EncoderStore, StreamPatch};
use crate::identity;
use crate::live_publish::{self, LivePublishError, LivePublisher};
use crate::outputs::S3OutputConfig;
use crate::packages::{
    self, PackageError, PackageStore, PackageType, PackageUpdate,
};
use crate::preview::{self, PreviewSubscriber};
use crate::push_daemon::{self, PushDaemon};
use std::collections::BTreeMap;
use crate::s3push::{self, PushError, S3PushState};
use crate::snmp::{OidMap, SnmpAgentConfig};
use crate::snmp_agent::{AgentRuntime, AgentView};
use crate::store::{
    self, ProgramPatch, ProgramStore, ScheduledChannel, SourcePatch, SourceStore, StoreError,
};
use crate::ui::{self, UiAsset};
use crate::users::{self, AuthSettings, SessionLookup, SessionStore, TokenAuth, UserError, UserStore};
use crate::webhooks::{self, WebhookCreate, WebhookError, WebhookPatch, WebhookStore};

/// Environment variable overriding the state file path used by `serve`/`serve-ws`.
pub const STATE_PATH_ENV: &str = "OCSTREAM_STATE_PATH";
/// Default state file path (relative to the process working directory).
pub const DEFAULT_STATE_PATH: &str = "./data/ocstream-state.json";
/// Optional etcd v3 gateway endpoint; when set, state is saved/loaded there
/// (key [`ETCD_STATE_KEY`]) before falling back to the local JSON file.
pub const ETCD_ENDPOINT_ENV: &str = "OCSTREAM_ETCD_ENDPOINT";
pub const ETCD_STATE_KEY: &str = "OpenCaptureStream\u{0}State";
/// Idle poll interval of [`serve`]: the accept loop wakes at least this often to
/// run the schedule executor.
pub const SERVE_POLL_INTERVAL: Duration = Duration::from_millis(200);
/// Version tag written into state files and accepted on load.
pub const STATE_FORMAT_VERSION: u64 = 1;

/// Read timeout applied to accepted connections.
pub const READ_TIMEOUT: Duration = Duration::from_secs(10);
/// Write timeout applied to accepted connections.
pub const WRITE_TIMEOUT: Duration = Duration::from_secs(10);
/// Maximum request header block size (excluding the terminating blank line).
pub const MAX_HEADER_BYTES: usize = 64 * 1024;
/// Maximum request body size accepted through `Content-Length`.
///
/// Sized to hold the JSON/base64 envelope of a maximum-size asset upload
/// (5 MiB decoded is roughly 7 MiB of base64 plus JSON overhead).
pub const MAX_BODY_BYTES: usize = 8 * 1024 * 1024;

/// Shared state behind the HTTP API. Cloneable for embedding/tests.
#[derive(Debug, Clone)]
pub struct AppState {
    pub channels: ChannelManager,
    pub outputs: S3OutputConfig,
    pub snmp: SnmpAgentConfig,
    pub oids: OidMap,
    /// Background SNMPv2c UDP agent (runtime only, not written to the state file).
    pub snmp_agent: AgentRuntime,
    pub sources: SourceStore,
    pub programs: ProgramStore,
    /// Output packages (`hls`, `dash`, `rtmp`, ...), persisted in the state file.
    pub packages: PackageStore,
    /// Encoders and their validated output streams, persisted in the state file.
    pub encoders: EncoderStore,
    /// Result of the most recent `POST /api/outputs/push` attempt (runtime only,
    /// not written to the state file).
    pub last_push: Option<S3PushState>,
    /// Live preview polling subscribers (runtime only, keyed by subscriber id).
    pub preview_subscribers: BTreeMap<String, PreviewSubscriber>,
    pub next_preview_id: u32,
    pub schedules: Vec<ScheduledChannel>,
    pub next_schedule_id: u32,
    pub settings: Value,
    /// Stored users whose GUIDs act as REST `token` header values.
    pub users: UserStore,
    /// Optional REST authentication settings (`require_api_token`).
    pub auth: AuthSettings,
    /// Runtime-only server-side login sessions issued by `POST /api/login`
    /// (not persisted; restart signs sessions out).
    pub sessions: SessionStore,
    /// Runtime push-queue scheduler state (not persisted in the state file).
    pub push_queue: PushDaemon,
    /// Bounded outbound live publisher jobs (runtime only, not persisted).
    pub live_publisher: LivePublisher,
    /// Outbound event webhook subscriptions, delivery stats and bounded
    /// runtime delivery log. Subscriptions + stats are persisted in the state
    /// file; the log and delivery worker queue are runtime-only. Cloneable
    /// shared handle.
    pub webhooks: WebhookStore,
    /// State file written after every successful mutating route/command.
    /// `None` keeps the state purely in memory (used by `AppState::new()`).
    state_path: Option<PathBuf>,
}

/// Build a live publisher whose terminal transitions (`completed`, `failed`,
/// `stopped`) are emitted through `webhooks`.
fn live_publisher_with_webhooks(webhooks: &WebhookStore) -> LivePublisher {
    let publisher = LivePublisher::new();
    publisher.set_event_sink(webhooks::live_publish_event_sink(webhooks.clone()));
    publisher
}

impl Default for AppState {
    fn default() -> Self {
        let webhooks = WebhookStore::new();
        let live_publisher = live_publisher_with_webhooks(&webhooks);
        Self {
            channels: ChannelManager::new(),
            outputs: S3OutputConfig::default(),
            snmp: SnmpAgentConfig::default(),
            oids: OidMap::default(),
            snmp_agent: AgentRuntime::new(),
            sources: SourceStore::new(),
            programs: ProgramStore::new(),
            packages: PackageStore::new(),
            encoders: EncoderStore::new(),
            last_push: None,
            preview_subscribers: BTreeMap::new(),
            next_preview_id: 1,
            schedules: Vec::new(),
            next_schedule_id: 1,
            settings: store::default_settings(),
            users: UserStore::new(),
            auth: AuthSettings::default(),
            sessions: SessionStore::new(),
            push_queue: PushDaemon::new(),
            live_publisher,
            webhooks,
            state_path: None,
        }
    }
}

/// Current wall-clock time as unsigned epoch milliseconds (0 before the epoch).
pub fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

fn etcd_client() -> Option<crate::etcd_v3::EtcdV3Client> {
    std::env::var(ETCD_ENDPOINT_ENV)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .map(crate::etcd_v3::EtcdV3Client::new)
}

static ETCD_STATE_LEASE: std::sync::OnceLock<std::sync::Mutex<Option<(i64, crate::etcd_v3::LeaseKeeper)>>> =
    std::sync::OnceLock::new();

/// Save the state document to etcd under a kept-alive lease. Reuses the running
/// [`LeaseKeeper`] and re-grants a 5 s lease if it expired or a put failed.
fn etcd_save_state(client: &crate::etcd_v3::EtcdV3Client, bytes: &[u8]) -> Result<(), String> {
    let cell = ETCD_STATE_LEASE.get_or_init(|| std::sync::Mutex::new(None));
    let mut guard = cell.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((lease, keeper)) = guard.as_ref() {
        if keeper.last_error().is_none() && client.put(ETCD_STATE_KEY, bytes, Some(*lease)).is_ok() {
            return Ok(());
        }
    }
    let lease = match client.lease_grant(crate::etcd_v3::DEFAULT_LEASE_TTL_SECS) {
        Ok(id) => id,
        Err(_) => return client.put(ETCD_STATE_KEY, bytes, None),
    };
    let keeper = crate::etcd_v3::LeaseKeeper::spawn(&client.endpoint, lease, Duration::from_secs(1));
    match client.put(ETCD_STATE_KEY, bytes, Some(lease)) {
        Ok(()) => {
            *guard = Some((lease, keeper));
            Ok(())
        }
        Err(e) => Err(e),
    }
}

impl AppState {
    /// New empty in-memory state using the built-in output and SNMP defaults.
    pub fn new() -> Self {
        Self::default()
    }

    /// Default state file path: `OCSTREAM_STATE_PATH` when set and non-empty,
    /// otherwise `./data/ocstream-state.json` relative to the working directory.
    pub fn default_state_path() -> PathBuf {
        match std::env::var_os(STATE_PATH_ENV) {
            Some(value) if !value.is_empty() => PathBuf::from(value),
            _ => PathBuf::from(DEFAULT_STATE_PATH),
        }
    }

    /// The state file this value persists to, if any.
    pub fn state_path(&self) -> Option<&Path> {
        self.state_path.as_deref()
    }

    /// Attach a state file path so later successful mutations are saved there.
    pub fn with_state_path(mut self, path: impl AsRef<Path>) -> Self {
        self.state_path = Some(path.as_ref().to_path_buf());
        self
    }

    /// Load state from `path`, or return fresh defaults bound to `path` when the
    /// file does not exist yet.
    ///
    /// A file that exists but cannot be read, is not valid JSON or fails
    /// validation returns `Err` and is left untouched on disk. Unknown fields
    /// are ignored on load.
    pub fn load_or_new(path: impl AsRef<Path>) -> Result<Self, String> {
        let path = path.as_ref();
        if let Some(client) = etcd_client() {
            match client.range(ETCD_STATE_KEY, "") {
                Ok(kvs) if !kvs.is_empty() => {
                    let value: Value = serde_json::from_slice(&kvs[0].value)
                        .map_err(|err| format!("etcd state is not valid JSON: {err}"))?;
                    let mut state = Self::from_persist_json(&value)
                        .map_err(|err| format!("etcd state is not a valid state document: {err}"))?;
                    state.state_path = Some(path.to_path_buf());
                    return Ok(state);
                }
                Ok(_) => {}
                Err(err) => {
                    eprintln!("ocstream: etcd load failed ({err}); falling back to file");
                }
            }
        }
        if !path.exists() {
            return Ok(Self::new().with_state_path(path));
        }
        let text = fs::read_to_string(path)
            .map_err(|err| format!("cannot read {}: {err}", path.display()))?;
        let value: Value = serde_json::from_str(&text)
            .map_err(|err| format!("{} is not valid JSON: {err}", path.display()))?;
        let mut state = Self::from_persist_json(&value)
            .map_err(|err| format!("{} is not a valid state document: {err}", path.display()))?;
        state.state_path = Some(path.to_path_buf());
        Ok(state)
    }

    /// Serialize the full runtime state (everything except asset bytes, which
    /// live as files under `data/assets/`) into the persistable JSON document.
    pub fn to_persist_json(&self) -> Value {
        let schedules: Vec<Value> = self
            .schedules
            .iter()
            .map(ScheduledChannel::to_json)
            .collect();
        json!({
            "format_version": STATE_FORMAT_VERSION,
            "channels": self.channels.snapshot_json(),
            "sources": self.sources.snapshot_json(),
            "programs": self.programs.snapshot_json(),
            "packages": self.packages.snapshot_json(),
            "encoders": self.encoders.snapshot_json(),
            "schedules": schedules,
            "next_schedule_id": self.next_schedule_id,
            "settings": self.settings,
            "outputs": self.outputs.to_json(),
            "snmp": self.snmp.to_json(),
            "oids": self.oids.to_json(),
            "users": self.users.snapshot_json(),
            "auth": self.auth.to_json(),
            "webhooks": self.webhooks.snapshot_json(),
        })
    }

    /// Build state from a persisted JSON document. Unknown fields are ignored;
    /// invalid or inconsistent known sections are rejected without partial loads.
    pub fn from_persist_json(value: &Value) -> Result<Self, String> {
        let obj = value
            .as_object()
            .ok_or_else(|| "state document must be a JSON object".to_string())?;
        match obj.get("format_version") {
            None | Some(Value::Null) => {}
            Some(version) => match version.as_u64() {
                Some(STATE_FORMAT_VERSION) => {}
                Some(other) => {
                    return Err(format!("unsupported state format_version {other}"));
                }
                None => return Err("state format_version must be an integer".into()),
            },
        }

        let channels = ChannelManager::from_snapshot_json(
            required_section(obj, "channels")?,
        )?;
        let sources = SourceStore::from_snapshot_json(
            required_section(obj, "sources")?,
        )?;
        let programs = ProgramStore::from_snapshot_json(
            required_section(obj, "programs")?,
        )?;
        // `packages` is optional on load so state files written before the
        // package store existed still load (as an empty package collection).
        let packages = match obj.get("packages") {
            None | Some(Value::Null) => PackageStore::new(),
            Some(value) => PackageStore::from_snapshot_json(value)
                .map_err(|err| format!("packages: {err}"))?,
        };
        // `encoders` is likewise optional so pre-encoder state files still load.
        let encoders = match obj.get("encoders") {
            None | Some(Value::Null) => EncoderStore::new(),
            Some(value) => EncoderStore::from_snapshot_json(value)
                .map_err(|err| format!("encoders: {err}"))?,
        };

        let schedule_items = match obj.get("schedules") {
            Some(Value::Array(items)) => items,
            Some(_) => return Err("field 'schedules' must be an array".into()),
            None => return Err("field 'schedules' is required".into()),
        };
        let mut schedules: Vec<ScheduledChannel> = Vec::with_capacity(schedule_items.len());
        let mut max_schedule_id: u32 = 0;
        for (index, item) in schedule_items.iter().enumerate() {
            let schedule = ScheduledChannel::from_json(item)
                .map_err(|err| format!("schedules[{index}]: {err}"))?;
            if schedules.iter().any(|existing| existing.id == schedule.id) {
                return Err(format!(
                    "schedules[{index}]: duplicate schedule id {}",
                    schedule.id
                ));
            }
            if channels.get(schedule.channel_id).is_none() {
                return Err(format!(
                    "schedules[{index}]: channel {} not found",
                    schedule.channel_id
                ));
            }
            max_schedule_id = max_schedule_id.max(schedule.id);
            schedules.push(schedule);
        }
        let declared_next_schedule = match obj.get("next_schedule_id") {
            None | Some(Value::Null) => None,
            Some(raw) => Some(
                raw.as_u64()
                    .and_then(|n| u32::try_from(n).ok())
                    .ok_or_else(|| {
                        "field 'next_schedule_id' must be a non-negative integer".to_string()
                    })?,
            ),
        };
        let next_schedule_id = match declared_next_schedule {
            Some(declared) => declared.max(max_schedule_id.saturating_add(1)),
            None => max_schedule_id.saturating_add(1).max(1),
        };

        let settings = match obj.get("settings") {
            Some(settings) => settings.clone(),
            None => return Err("field 'settings' is required".into()),
        };
        store::validate_settings(&settings).map_err(|err| format!("settings: {err}"))?;

        let outputs = S3OutputConfig::from_json(required_section(obj, "outputs")?)
            .map_err(|err| format!("outputs: {err}"))?;
        outputs
            .validate()
            .map_err(|err| format!("outputs: {err}"))?;
        let snmp = SnmpAgentConfig::from_json(required_section(obj, "snmp")?)
            .map_err(|err| format!("snmp: {err}"))?;
        let oids = OidMap::from_json(required_section(obj, "oids")?)
            .map_err(|err| format!("oids: {err}"))?;
        // `users` and `auth` are optional on load for state files written
        // before the user store / REST token check existed.
        let users = match obj.get("users") {
            None | Some(Value::Null) => UserStore::new(),
            Some(value) => UserStore::from_snapshot_json(value)
                .map_err(|err| format!("users: {err}"))?,
        };
        let auth = match obj.get("auth") {
            None | Some(Value::Null) => AuthSettings::default(),
            Some(value) => AuthSettings::from_json(value).map_err(|err| format!("auth: {err}"))?,
        };
        // `webhooks` is optional on load for state files written before the
        // webhook subscription store existed (defaults to an empty store).
        let webhooks = match obj.get("webhooks") {
            None | Some(Value::Null) => WebhookStore::new(),
            Some(value) => WebhookStore::from_snapshot_json(value)
                .map_err(|err| format!("webhooks: {err}"))?,
        };
        let live_publisher = live_publisher_with_webhooks(&webhooks);

        Ok(Self {
            channels,
            outputs,
            snmp,
            oids,
            snmp_agent: AgentRuntime::new(),
            sources,
            programs,
            packages,
            encoders,
            last_push: None,
            preview_subscribers: BTreeMap::new(),
            next_preview_id: 1,
            schedules,
            next_schedule_id,
            settings,
            users,
            auth,
            sessions: SessionStore::new(),
            push_queue: PushDaemon::new(),
            live_publisher,
            webhooks,
            state_path: None,
        })
    }

    /// Persist the state document to `state_path` (no-op when in-memory only).
    /// The write is atomic: a temporary file in the same directory is written,
    /// synced and renamed over the target.
    pub fn save(&self) -> Result<(), String> {
        let mut text = serde_json::to_string_pretty(&self.to_persist_json())
            .map_err(|err| format!("cannot serialize state: {err}"))?;
        text.push('\n');
        if let Some(client) = etcd_client() {
            match etcd_save_state(&client, text.as_bytes()) {
                Ok(()) => return Ok(()),
                Err(err) => eprintln!("ocstream: etcd save failed ({err}); falling back to file"),
            }
        }
        let Some(path) = self.state_path.as_deref() else {
            return Ok(());
        };
        atomic_write(path, text.as_bytes())
    }

    /// Push the current live view (product/channel values over the configured
    /// OID map) into the running SNMP agent, if any.
    pub fn refresh_snmp_agent_view(&self) {
        if self.snmp_agent.is_running() {
            let view = AgentView::from_state(self, &self.oids);
            self.snmp_agent.update_view(view);
        }
    }

    /// Run due schedules at `now_ms`.
    ///
    /// For every not-yet-fired schedule whose `start_ms <= now_ms`:
    /// - recurring schedules are normalized to their occurrence time-of-day
    ///   (`time_start` when set) and skipped forward to `range_start_ms` when
    ///   their stored start precedes the range;
    /// - occurrences whose event-time window (`time_start`..`time_end`) has
    ///   already closed by `now_ms` are treated as missed: they are advanced to
    ///   the next matching occurrence (or marked fired when exhausted) and do
    ///   not start the channel;
    /// - otherwise, if the channel exists and is `Waiting`, the channel starts,
    ///   one-off schedules become fired and recurring schedules re-arm on their
    ///   next matching occurrence (recurrence, weekdays, time-of-day and
    ///   end/range bounds all honored).
    ///
    /// Channels in any other state are skipped and their schedules stay
    /// unfired. Returns the ids of channels actually started, in schedule
    /// order.
    pub fn tick_schedules(&mut self, now_ms: u64) -> Vec<u32> {
        let mut started = Vec::new();
        let due: Vec<usize> = self
            .schedules
            .iter()
            .enumerate()
            .filter(|(_, schedule)| !schedule.fired && schedule.start_ms <= now_ms)
            .map(|(index, _)| index)
            .collect();
        for index in due {
            let mut schedule = self.schedules[index].clone();
            if schedule.fired {
                continue;
            }
            // Normalize recurring occurrences to their configured time-of-day.
            if schedule.recurrence != "once" {
                let normalized = schedule.normalized_occurrence_start();
                if normalized != schedule.start_ms {
                    schedule.start_ms = normalized;
                }
                // A stored start that does not fall on a matching weekday/
                // recurrence day is skipped forward without starting anything.
                if !schedule.matches_day(schedule.local_day_of_ms(schedule.start_ms)) {
                    match schedule.first_occurrence_at_or_after(schedule.start_ms) {
                        Some(next) => schedule.start_ms = next,
                        None => {
                            schedule.fired = true;
                            self.schedules[index] = schedule;
                            continue;
                        }
                    }
                }
            }
            // Skip forward to the range start when the stored start precedes it.
            if let Some(range_start) = schedule.range_start_ms {
                if schedule.start_ms < range_start {
                    match schedule.first_occurrence_at_or_after(range_start) {
                        Some(next) => schedule.start_ms = next,
                        None => {
                            schedule.fired = true;
                            self.schedules[index] = schedule;
                            continue;
                        }
                    }
                }
            }
            if schedule.start_ms > now_ms {
                self.schedules[index] = schedule;
                continue;
            }
            // Missed event-time window: advance without starting the channel.
            if let Some(window_end) = schedule.window_end_ms(schedule.start_ms) {
                if now_ms > window_end {
                    if schedule.recurrence == "once" {
                        schedule.fired = true;
                    } else if let Some(next) = schedule.next_occurrence_after(now_ms) {
                        schedule.start_ms = next;
                        schedule.fired = false;
                    } else {
                        schedule.fired = true;
                    }
                    self.schedules[index] = schedule;
                    continue;
                }
            }
            let channel_id = schedule.channel_id;
            let waiting = self
                .channels
                .get(channel_id)
                .is_some_and(|channel| channel.state == ChannelState::Waiting);
            if !waiting {
                self.schedules[index] = schedule;
                continue;
            }
            if self.channels.start(channel_id).is_ok() {
                if schedule.recurrence == "once" {
                    schedule.fired = true;
                } else if let Some(next_ms) = schedule.next_occurrence_after(now_ms) {
                    // Recurring schedule re-arms on its next matching occurrence.
                    schedule.start_ms = next_ms;
                    schedule.fired = false;
                } else {
                    // Recurrence exhausted (end/range bound reached).
                    schedule.fired = true;
                }
                self.schedules[index] = schedule;
                started.push(channel_id);
            } else {
                self.schedules[index] = schedule;
            }
        }
        started
    }
}

fn required_section<'a>(obj: &'a Map<String, Value>, key: &str) -> Result<&'a Value, String> {
    obj.get(key)
        .ok_or_else(|| format!("field '{key}' is required"))
}

/// Write `bytes` to `path` via a sibling temporary file and rename, creating
/// missing parent directories. On failure the temporary file is removed and
/// any existing target file is left intact.
fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|err| format!("cannot create {}: {err}", parent.display()))?;
        }
    }
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "ocstream-state.json".into());
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or(0);
    let temp_name = format!(".{file_name}.tmp-{}-{stamp}", std::process::id());
    let temp_path = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join(&temp_name),
        _ => PathBuf::from(&temp_name),
    };

    let result = (|| -> io::Result<()> {
        let mut file = fs::File::create(&temp_path)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        let mut last_error = None;
        for attempt in 0..5 {
            match fs::rename(&temp_path, path) {
                Ok(()) => return Ok(()),
                // Windows can briefly deny replacement while another handle
                // (indexer, antivirus) is inspecting the target.
                Err(err) if err.kind() == io::ErrorKind::PermissionDenied && attempt < 4 => {
                    last_error = Some(err);
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(err) => return Err(err),
            }
        }
        Err(last_error.unwrap_or_else(|| io::Error::other("rename failed")))
    })();

    if let Err(err) = result {
        let _ = fs::remove_file(&temp_path);
        return Err(format!("cannot write {}: {err}", path.display()));
    }
    Ok(())
}

/// Route one JSON API request and return `(HTTP status, JSON body)`.
///
/// `path` may include a query string; it is ignored for matching. Request method
/// matching is ASCII case-insensitive for direct callers, while the HTTP parser
/// accepts standard uppercase tokens. Static Web GUI routes (`/`, `/ui/app.js`,
/// `/ui/style.css`) are served by [`route_http`]; this function only produces
/// JSON and reports them as `404`.
///
/// When the state is bound to a state file, every successful mutating request
/// (`POST`/`PUT`/`DELETE`, excluding `/api/command` which persists inside the
/// protocol handler, asset routes, package materialization and outputs push which
/// do not change persisted state) is saved
/// atomically. If that save fails, the in-memory state is rolled back to its
/// pre-request snapshot and the response is `500 {"error": "state save failed: ..."}`.
pub fn route(state: &mut AppState, method: &str, path: &str, body: &str) -> (u16, Value) {
    route_with_token(state, method, path, body, None)
}

/// [`route`] with an optional request `token` header value (supplied by
/// [`route_http_with_headers`]) so logout / password-change / session lookup
/// can read the caller's token from the header instead of the JSON body.
pub fn route_with_token(
    state: &mut AppState,
    method: &str,
    path: &str,
    body: &str,
    auth_token: Option<&str>,
) -> (u16, Value) {
    let path_only = path.split('?').next().unwrap_or(path);
    let parts: Vec<&str> = path_only.trim_matches('/').split('/').collect();
    let method_upper = method.to_ascii_uppercase();
    let is_mutating_method = matches!(method_upper.as_str(), "POST" | "PUT" | "DELETE");
    let is_command = matches!((method_upper.as_str(), parts.as_slice()), ("POST", ["api", "command"]));
    if !is_mutating_method || is_command {
        let result = route_inner(state, method, path, body, auth_token);
        state.refresh_snmp_agent_view();
        return result;
    }
    // Routes that never change the persisted JSON state: asset file operations,
    // package materialization (files only) and S3 push (runtime `last_push` only).
    let is_file_only_route = matches!(
        parts.as_slice(),
        ["api", "assets"]
            | ["api", "assets", _]
            | ["api", "packages", _, "materialize"]
            | ["api", "outputs", "push"]
            | ["api", "preview", "replay"]
            | ["api", "preview", "subscribers"]
            | ["api", "preview", "subscribers", _]
            | ["api", "preview", "subscribers", _, "poll"]
            | ["api", "snmp", "agent", "start"]
            | ["api", "snmp", "agent", "stop"]
            | ["api", "push", "queue", "process"]
            | ["api", "live", "publish"]
            | ["api", "live", "publish", _]
            | ["api", "live", "publish", _, _]
            | ["api", "qr"]
            | ["api", "channels", _, "captions", "export"]
    );
    let is_tick = matches!(
        (method_upper.as_str(), parts.as_slice()),
        ("POST", ["api", "schedules", "tick"])
    );

    // Only pay for a rollback snapshot when the request can actually persist.
    let backup = state.state_path().map(|_| state.clone());
    // `WebhookStore` clones share one handle, so capture its persisted
    // subscriptions separately to roll them back on a failed state save.
    let webhook_backup = state.state_path().map(|_| state.webhooks.snapshot_persist());
    let (status, value) = route_inner(state, method, path, body, auth_token);
    let success = (200..300).contains(&status);
    let mutated = if is_tick {
        value
            .get("started")
            .and_then(Value::as_array)
            .is_some_and(|started| !started.is_empty())
    } else {
        true
    };
    if success && mutated && !is_file_only_route {
        if let Err(err) = state.save() {
            if let Some(backup) = backup {
                *state = backup;
                if let Some(snapshot) = webhook_backup.clone() {
                    state.webhooks.restore_persist(snapshot);
                }
                // Clones share the child-process table; terminate any worker
                // spawned by the rolled-back request.
                state.channels.reconcile_processes();
                state.snmp_agent.stop();
            }
            state.refresh_snmp_agent_view();
            return (500, json!({ "error": format!("state save failed: {err}") }));
        }
    }
    state.refresh_snmp_agent_view();
    (status, value)
}

fn route_inner(
    state: &mut AppState,
    method: &str,
    path: &str,
    body: &str,
    auth_token: Option<&str>,
) -> (u16, Value) {
    let path_only = path.split('?').next().unwrap_or(path);
    let parts: Vec<&str> = path_only.trim_matches('/').split('/').collect();
    let method_upper = method.to_ascii_uppercase();

    match (method_upper.as_str(), parts.as_slice()) {
        ("GET", ["health"]) => (
            200,
            json!({
                "status": "ok",
                "product": identity::PRODUCT_NAME,
                "service": identity::SERVICE_NAME,
            }),
        ),
        ("GET", ["api", "version"]) => (200, identity::version_json()),
        ("GET", ["api", "channels"]) => {
            let channels: Vec<Value> = state
                .channels
                .list()
                .iter()
                .map(|channel| channel.to_json())
                .collect();
            (200, json!({ "channels": channels }))
        }
        ("POST", ["api", "channels"]) => create_channel(state, body),
        ("PUT", ["api", "channels", id]) => update_channel(state, id, body),
        ("GET", ["api", "channels", id, "captions"]) => get_channel_captions(state, id),
        ("GET", ["api", "channels", id, "captions", "export"]) => {
            export_channel_captions(state, id, path, None)
        }
        ("POST", ["api", "channels", id, "captions", "export"]) => {
            export_channel_captions(state, id, path, Some(body))
        }
        ("PUT", ["api", "channels", id, "captions"]) | ("POST", ["api", "channels", id, "captions"]) => {
            put_channel_captions(state, id, body)
        }
        ("DELETE", ["api", "channels", id, "captions"]) => delete_channel_captions(state, id),
        ("POST", ["api", "channels", id, action]) => channel_action(state, id, action),
        ("POST", ["api", "qr"]) => qr_route(body),
        ("GET", ["api", "workers"]) => (200, state.channels.workers_json()),
        ("GET", ["api", "pipelines"]) => (200, state.channels.pipelines_json()),
        ("GET", ["api", "hwaccel"]) => (200, crate::hwaccel::capabilities_json(false)),
        ("GET", ["api", "hwaccel", "probe"]) => (200, crate::hwaccel::capabilities_json(true)),
        ("GET", ["api", "sources"]) => (200, sources_json(state)),
        ("POST", ["api", "sources"]) => create_source(state, body),
        ("PUT", ["api", "sources", id]) => update_source(state, id, body),
        ("DELETE", ["api", "sources", id]) => remove_source(state, id),
        ("GET", ["api", "programs"]) => (200, programs_json(state)),
        ("POST", ["api", "programs"]) => create_program(state, body),
        ("GET", ["api", "programs", id]) => get_program(state, id),
        ("PUT", ["api", "programs", id]) => update_program(state, id, body),
        ("DELETE", ["api", "programs", id]) => remove_program(state, id),
        ("POST", ["api", "programs", id, "copy"]) => copy_program(state, id),
        (
            "PUT",
            ["api", "programs", id, "renditions", ri, "segments", si, "conditions"],
        ) => set_segment_conditions(state, id, ri, si, body),
        ("PUT", ["api", "programs", id, "renditions", ri, "audio-tracks"]) => {
            set_rendition_audio_tracks(state, id, ri, body)
        },
        ("GET", ["api", "encoders"]) => (200, encoders_json(state)),
        ("GET", ["api", "encoders", "presets"]) => (
            200,
            json!({
                "presets": encoders::presets()
                    .iter()
                    .map(encoders::EncoderStream::to_json)
                    .collect::<Vec<_>>(),
            }),
        ),
        ("POST", ["api", "encoders"]) => create_encoder(state, body),
        ("GET", ["api", "encoders", id]) => get_encoder(state, id),
        ("PUT", ["api", "encoders", id]) => update_encoder(state, id, body),
        ("DELETE", ["api", "encoders", id]) => remove_encoder(state, id),
        ("POST", ["api", "encoders", id, "copy"]) => copy_encoder(state, id),
        ("POST", ["api", "encoders", id, "streams"]) => add_encoder_stream(state, id, body),
        ("PUT", ["api", "encoders", id, "streams", sid]) => {
            update_encoder_stream(state, id, sid, body)
        }
        ("DELETE", ["api", "encoders", id, "streams", sid]) => {
            remove_encoder_stream(state, id, sid)
        }
        ("POST", ["api", "encoders", id, "streams", sid, "copy"]) => {
            copy_encoder_stream(state, id, sid)
        }
        ("GET", ["api", "packages"]) => (200, packages_json(state)),
        ("POST", ["api", "packages"]) => create_package(state, body),
        ("GET", ["api", "packages", id]) => get_package(state, id),
        ("PUT", ["api", "packages", id]) => update_package(state, id, body),
        ("DELETE", ["api", "packages", id]) => remove_package(state, id),
        ("POST", ["api", "packages", id, "materialize"]) => materialize_package(state, id),
        ("GET", ["api", "packages", id, "materialization"]) => {
            package_materialize_status(state, id)
        }
        ("GET", ["api", "packages", id, "preview"]) => package_preview(state, id),
        ("POST", ["api", "packages", id, "copy"]) => copy_package(state, id),
        ("GET", ["api", "packages", id, "variants"]) => list_package_variants(state, id),
        ("POST", ["api", "packages", id, "variants"]) => add_package_variant(state, id, body),
        ("PUT", ["api", "packages", id, "variants", vid]) => {
            update_package_variant(state, id, vid, body)
        }
        ("DELETE", ["api", "packages", id, "variants", vid]) => {
            remove_package_variant(state, id, vid)
        }
        ("POST", ["api", "packages", id, "variants", vid, "copy"]) => {
            copy_package_variant(state, id, vid)
        }
        ("GET", ["api", "assets"]) => list_assets_route(),
        ("POST", ["api", "assets"]) => upload_asset(body),
        ("DELETE", ["api", "assets", name]) => delete_asset_route(name),
        ("GET", ["api", "schedules"]) => (200, schedules_json(state)),
        ("POST", ["api", "schedules"]) => create_schedule(state, body),
        ("POST", ["api", "hls", "segment"]) => segment_hls_route(body),
        ("POST", ["api", "preview", "replay"]) => preview_replay_route(body),
        ("GET", ["api", "preview", "subscribers"]) => (200, preview_subscribers_json(state)),
        ("POST", ["api", "preview", "subscribers"]) => preview_subscriber_create(state, body),
        ("POST", ["api", "preview", "subscribers", id, "poll"]) => {
            preview_subscriber_poll(state, id, body)
        }
        ("DELETE", ["api", "preview", "subscribers", id]) => preview_subscriber_delete(state, id),
        ("POST", ["api", "schedules", "tick"]) => tick_schedules_route(state, body),
        ("POST", ["api", "schedules", id]) => update_schedule(state, id, body),
        ("DELETE", ["api", "schedules", id]) => remove_schedule(state, id),
        ("GET", ["api", "settings"]) => (200, json!({ "settings": state.settings })),
        ("POST", ["api", "settings"]) => update_settings(state, body),
        ("GET", ["api", "outputs", "config"]) => {
            (200, json!({ "outputs": state.outputs.to_json() }))
        }
        ("PUT", ["api", "outputs", "config"]) | ("POST", ["api", "outputs", "config"]) => {
            update_outputs(state, body)
        }
        ("POST", ["api", "outputs", "push"]) => push_output(state, body),
        ("POST", ["api", "config", "import"]) => import_config(state, body),
        ("GET", ["api", "snmp"]) => (200, snmp_json(state)),
        ("GET", ["api", "snmp", "agent"]) => snmp_agent_status_route(state),
        ("POST", ["api", "snmp", "agent", "start"]) => snmp_agent_start_route(state, body),
        ("POST", ["api", "snmp", "agent", "stop"]) => snmp_agent_stop_route(state),
        ("GET", ["api", "users"]) => (
            200,
            json!({
                "users": state.users.list().iter().map(|user| user.to_json()).collect::<Vec<_>>(),
            }),
        ),
        ("POST", ["api", "users"]) => create_user_route(state, body),
        ("GET", ["api", "users", id]) => get_user_route(state, id),
        ("GET", ["api", "auth"]) => (200, auth_json(state)),
        ("POST", ["api", "auth"]) => update_auth_route(state, body),
        ("POST", ["api", "login"]) => login_route(state, body),
        ("POST", ["api", "logout"]) => logout_route(state, body, auth_token),
        ("POST", ["api", "password"]) => change_password_route(state, body, auth_token),
        ("GET", ["api", "session"]) => session_route(state, auth_token),
        ("GET", ["api", "push", "queue"]) => push_queue_status_route(state),
        ("POST", ["api", "push", "queue", "process"]) => push_queue_process_route(state, body),
        ("GET", ["api", "webhooks"]) => list_webhooks_route(state),
        ("POST", ["api", "webhooks"]) => create_webhook_route(state, body),
        ("GET", ["api", "webhooks", "events"]) => webhook_events_route(),
        ("GET", ["api", "webhooks", "deliveries"]) => {
            webhook_deliveries_route(state, None, path)
        }
        ("GET", ["api", "webhooks", id]) => get_webhook_route(state, id),
        ("PUT", ["api", "webhooks", id]) | ("POST", ["api", "webhooks", id]) => {
            update_webhook_route(state, id, body)
        }
        ("DELETE", ["api", "webhooks", id]) => remove_webhook_route(state, id),
        ("POST", ["api", "webhooks", id, "test"]) => test_webhook_route(state, id, body),
        ("GET", ["api", "webhooks", id, "deliveries"]) => {
            webhook_deliveries_route(state, Some(id), path)
        }
        ("GET", ["api", "live", "publish"]) => (200, state.live_publisher.list_json()),
        ("POST", ["api", "live", "publish"]) => live_publish_start_route(state, body),
        ("GET", ["api", "live", "publish", id]) => live_publish_status_route(state, id),
        ("POST", ["api", "live", "publish", id, action]) => {
            live_publish_control_route(state, id, action)
        }
        ("POST", ["api", "command"]) => {
            if body.trim().is_empty() {
                return (400, json!({ "error": "request body is empty" }));
            }
            match crate::protocol::handle_command(state, body)
                .into_iter()
                .next()
            {
                Some(reply) => (200, reply),
                None => (200, json!({ "replies": [] })),
            }
        }
        _ => {
            if known_path(parts.as_slice()) {
                (405, json!({ "error": "method not allowed" }))
            } else {
                (404, json!({ "error": "not found" }))
            }
        }
    }
}

fn known_path(parts: &[&str]) -> bool {
    matches!(
        parts,
        ["health"]
            | ["api", "version"]
            | ["api", "channels"]
            | ["api", "qr"]
            | ["api", "workers"]
            | ["api", "pipelines"]
            | ["api", "hwaccel"]
            | ["api", "hwaccel", "probe"]
            | ["api", "preview", "replay"]
            | ["api", "preview", "subscribers"]
            | ["api", "sources"]
            | ["api", "programs"]
            | ["api", "encoders"]
            | ["api", "encoders", "presets"]
            | ["api", "packages"]
            | ["api", "assets"]
            | ["api", "schedules"]
            | ["api", "schedules", "tick"]
            | ["api", "settings"]
            | ["api", "outputs", "config"]
            | ["api", "outputs", "push"]
            | ["api", "config", "import"]
            | ["api", "snmp"]
            | ["api", "snmp", "agent"]
            | ["api", "snmp", "agent", "start"]
            | ["api", "snmp", "agent", "stop"]
            | ["api", "users"]
            | ["api", "auth"]
            | ["api", "login"]
            | ["api", "logout"]
            | ["api", "password"]
            | ["api", "session"]
            | ["api", "push", "queue"]
            | ["api", "push", "queue", "process"]
            | ["api", "webhooks"]
            | ["api", "webhooks", "events"]
            | ["api", "webhooks", "deliveries"]
            | ["api", "live", "publish"]
            | ["api", "command"]
    ) || matches!(
        parts,
        ["api", "webhooks", id] if id.parse::<u32>().is_ok()
    ) || matches!(
        parts,
        ["api", "webhooks", id, "test"] | ["api", "webhooks", id, "deliveries"]
            if id.parse::<u32>().is_ok()
    ) || matches!(
        parts,
        ["api", "live", "publish", id]
            if !id.is_empty()
    ) || matches!(
        parts,
        ["api", "live", "publish", id, action]
            if !id.is_empty() && matches!(*action, "stop" | "cancel")
    ) || matches!(
        parts,
        ["api", "users", id] if !id.is_empty()
    ) || matches!(
        parts,
        ["api", "channels", id, "captions"] if id.parse::<u32>().is_ok()
    ) || matches!(
        parts,
        ["api", "channels", id, "captions", "export"] if id.parse::<u32>().is_ok()
    ) || matches!(
        parts,
        ["api", "channels", id, action]
            if id.parse::<u32>().is_ok()
                && matches!(*action, "start" | "stop" | "complete" | "preview" | "captions")
    ) || matches!(
        parts,
        ["api", "channels", id] if id.parse::<u32>().is_ok()
    ) || matches!(
        parts,
        ["api", "sources", id] | ["api", "programs", id] | ["api", "schedules", id]
            if id.parse::<u32>().is_ok()
    ) || matches!(
        parts,
        ["api", "programs", id, "copy"] if id.parse::<u32>().is_ok()
    ) || matches!(
        parts,
        ["api", "programs", id, "renditions", ri, "audio-tracks"]
            if id.parse::<u32>().is_ok() && !ri.is_empty()
    ) || matches!(
        parts,
        ["api", "programs", id, "renditions", ri, "segments", si, "conditions"]
            if id.parse::<u32>().is_ok() && !ri.is_empty() && !si.is_empty()
    ) || matches!(
        parts,
        ["api", "encoders", id]
            | ["api", "encoders", id, "copy"]
            | ["api", "encoders", id, "streams"]
            if id.parse::<u32>().is_ok()
    ) || matches!(
        parts,
        ["api", "encoders", id, "streams", sid]
            | ["api", "encoders", id, "streams", sid, "copy"]
            if id.parse::<u32>().is_ok() && sid.parse::<u32>().is_ok()
    ) || matches!(
        parts,
        ["api", "packages", id]
            | ["api", "packages", id, "materialize"]
            | ["api", "packages", id, "materialization"]
            | ["api", "packages", id, "preview"]
            | ["api", "packages", id, "copy"]
            | ["api", "packages", id, "variants"]
            if id.parse::<u32>().is_ok()
    ) || matches!(
        parts,
        ["api", "packages", id, "variants", vid]
            | ["api", "packages", id, "variants", vid, "copy"]
            if id.parse::<u32>().is_ok() && vid.parse::<u32>().is_ok()
    ) || matches!(
        parts,
        ["api", "assets", name] if !name.is_empty()
    ) || matches!(
        parts,
        ["api", "preview", "subscribers", id] | ["api", "preview", "subscribers", id, "poll"]
            if !id.is_empty()
    )
}

/// Current SNMP agent + OID map configuration with a combined validation verdict.
fn snmp_json(state: &AppState) -> Value {
    let error = state
        .snmp
        .validate()
        .err()
        .map(|err| err.to_string())
        .or_else(|| state.oids.validate().err().map(|err| err.to_string()));
    json!({
        "snmp": state.snmp.to_json(),
        "snmp_oids": state.oids.to_json(),
        "valid": error.is_none(),
        "error": error,
    })
}

/* ------------------------------------------------------------------------- */
/* Users and REST token authentication                                       */
/* ------------------------------------------------------------------------- */

/// Effective REST token requirement: the persisted `require_api_token`
/// setting OR the `OCSTREAM_REQUIRE_API_TOKEN` environment override.
pub fn effective_require_api_token(state: &AppState) -> bool {
    state.auth.require_api_token || users::env_require_api_token()
}

fn auth_json(state: &AppState) -> Value {
    json!({
        "require_api_token": state.auth.require_api_token,
        "env_override": users::env_require_api_token(),
        "effective_require_api_token": effective_require_api_token(state),
        "users_configured": !state.users.is_empty(),
        "users_count": state.users.len(),
        "demo_fallback": state.users.is_empty(),
        "session_ttl_ms": users::SESSION_TTL_MS,
        "session_remember_ttl_ms": users::SESSION_REMEMBER_TTL_MS,
        "token_header": "token",
        "required_permission": users::PERMISSION_API_ACCESS,
        "unauthorized_body": users::UNAUTHORIZED_BODY,
    })
}

/// Resolve a `token` header value to an authorized user for protected REST
/// access: either a stored user GUID carrying `ApiAccess` or an unexpired
/// server-side session whose user still carries `ApiAccess`.
fn token_authorized_user(state: &mut AppState, token: &str) -> Option<users::User> {
    if let TokenAuth::Authorized(user) = state.users.authorize_token(token) {
        return Some(user.clone());
    }
    let now = now_epoch_ms();
    let SessionLookup::Valid(session) = state.sessions.validate(token, now) else {
        return None;
    };
    let user = state.users.get(&session.user_identifier)?;
    user.has_permission(users::PERMISSION_API_ACCESS)
        .then(|| user.clone())
}

/// Resolve a `token` header/body value to the calling user, accepting both a
/// static user GUID token and a valid login session token (no ApiAccess check;
/// used by password change and session introspection).
fn token_identity(state: &mut AppState, token: &str) -> Option<(users::User, Option<users::Session>)> {
    if let Some(user) = state.users.get(token) {
        return Some((user.clone(), None));
    }
    let now = now_epoch_ms();
    match state.sessions.validate(token, now) {
        SessionLookup::Valid(session) => {
            let user = state.users.get(&session.user_identifier)?.clone();
            Some((user, Some(session)))
        }
        _ => None,
    }
}

fn body_token(obj: &Map<String, Value>) -> Option<String> {
    match obj.get("token") {
        Some(Value::String(text)) if !text.trim().is_empty() => Some(text.trim().to_string()),
        _ => None,
    }
}

/// `POST /api/login`: verify a stored user's password with PBKDF2 and issue an
/// opaque server-side session token with an absolute expiry. Public even when
/// `require_api_token` is enabled (otherwise no client could sign in). When the
/// user store is empty the client keeps its local demo sign-in fallback and
/// receives `409` with `demo_fallback: true`.
fn login_route(state: &mut AppState, body: &str) -> (u16, Value) {
    if state.users.is_empty() {
        return (
            409,
            json!({
                "error": "no users configured; local demo sign-in applies",
                "demo_fallback": true,
            }),
        );
    }
    let obj = match parse_body_object(body) {
        Ok(obj) => obj,
        Err(err) => return err,
    };
    let username = match obj
        .get("username")
        .or_else(|| obj.get("user_name"))
        .or_else(|| obj.get("name"))
    {
        Some(Value::String(value)) if !value.trim().is_empty() => value.trim().to_string(),
        Some(Value::String(_)) | None => {
            return (400, json!({ "error": "field 'username' is required" }))
        }
        Some(_) => return (400, json!({ "error": "field 'username' must be a string" })),
    };
    let password = match obj.get("password") {
        Some(Value::String(value)) if !value.is_empty() => value.clone(),
        Some(Value::String(_)) | None => {
            return (400, json!({ "error": "field 'password' is required" }))
        }
        Some(_) => return (400, json!({ "error": "field 'password' must be a string" })),
    };
    let remember = match obj.get("remember").or_else(|| obj.get("remember_me")) {
        None | Some(Value::Null) => false,
        Some(Value::Bool(flag)) => *flag,
        Some(_) => return (400, json!({ "error": "field 'remember' must be a boolean" })),
    };
    let Some(user) = state.users.verify_credentials(&username, &password) else {
        return (401, json!({ "error": "Invalid credentials." }));
    };
    let user = user.clone();
    let now = now_epoch_ms();
    let (token, session) = state.sessions.create(&user.identifier, now, remember);
    (
        200,
        json!({
            "ok": true,
            "token": token,
            "expires_at_ms": session.expires_ms,
            "expires_in_ms": session.expires_ms.saturating_sub(now),
            "remember": remember,
            "role": user.role,
            "api_access": user.has_permission(users::PERMISSION_API_ACCESS),
            "user": user.to_json(),
        }),
    )
}

/// `POST /api/logout`: revoke the presented session token (header or body
/// `token`). Idempotent and public so an expired/absent session can still sign out.
fn logout_route(state: &mut AppState, body: &str, auth_token: Option<&str>) -> (u16, Value) {
    let mut token = auth_token.map(str::trim).filter(|t| !t.is_empty()).map(str::to_string);
    if token.is_none() && !body.trim().is_empty() {
        match parse_body_object(body) {
            Ok(obj) => token = body_token(&obj),
            Err(err) => return err,
        }
    }
    let revoked = token
        .as_deref()
        .map(|value| state.sessions.revoke(value))
        .unwrap_or(false);
    (200, json!({ "ok": true, "revoked": revoked }))
}

/// `POST /api/password`: change the signed-in user's password after verifying
/// the current one, revoke all of that user's sessions and issue a fresh token.
fn change_password_route(state: &mut AppState, body: &str, auth_token: Option<&str>) -> (u16, Value) {
    if state.users.is_empty() {
        return (
            409,
            json!({
                "error": "no users configured; local demo sign-in applies",
                "demo_fallback": true,
            }),
        );
    }
    let obj = match parse_body_object(body) {
        Ok(obj) => obj,
        Err(err) => return err,
    };
    let token = auth_token
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
        .or_else(|| body_token(&obj));
    let Some(token) = token else {
        return (401, json!({ "error": "Authentication required." }));
    };
    let Some((user, existing_session)) = token_identity(state, &token) else {
        return (401, json!({ "error": "Invalid or expired session." }));
    };
    let old_password = match obj
        .get("old_password")
        .or_else(|| obj.get("current_password"))
        .or_else(|| obj.get("old"))
    {
        Some(Value::String(value)) if !value.is_empty() => value.clone(),
        Some(Value::String(_)) | None => {
            return (400, json!({ "error": "field 'old_password' is required" }))
        }
        Some(_) => return (400, json!({ "error": "field 'old_password' must be a string" })),
    };
    let new_password = match obj
        .get("new_password")
        .or_else(|| obj.get("new"))
    {
        Some(Value::String(value)) if !value.is_empty() => value.clone(),
        Some(Value::String(_)) | None => {
            return (400, json!({ "error": "field 'new_password' is required" }))
        }
        Some(_) => return (400, json!({ "error": "field 'new_password' must be a string" })),
    };
    if new_password == old_password {
        return (
            400,
            json!({ "error": "new password must differ from the current password" }),
        );
    }
    if !users::verify_password(&old_password, &user.password_hash) {
        return (403, json!({ "error": "Current password is incorrect." }));
    }
    if let Err(err) = state.users.set_password(&user.identifier, &new_password) {
        return (400, json!({ "error": err.to_string() }));
    }
    state.sessions.revoke_user(&user.identifier);
    let remember = existing_session.map(|session| session.remember).unwrap_or(false);
    let now = now_epoch_ms();
    let (new_token, session) = state.sessions.create(&user.identifier, now, remember);
    let refreshed = state
        .users
        .get(&user.identifier)
        .map(|item| item.to_json())
        .unwrap_or(Value::Null);
    (
        200,
        json!({
            "ok": true,
            "token": new_token,
            "expires_at_ms": session.expires_ms,
            "expires_in_ms": session.expires_ms.saturating_sub(now),
            "remember": remember,
            "role": user.role,
            "api_access": user.has_permission(users::PERMISSION_API_ACCESS),
            "user": refreshed,
        }),
    )
}

/// `GET /api/session`: report the caller's identity and session expiry for the
/// presented token (header or `?token=` query).
fn session_route(state: &mut AppState, auth_token: Option<&str>) -> (u16, Value) {
    let Some(token) = auth_token.map(str::trim).filter(|text| !text.is_empty()) else {
        return (401, json!({ "error": "no session token provided" }));
    };
    let Some((user, session)) = token_identity(state, token) else {
        return (401, json!({ "error": "invalid or expired session" }));
    };
    (
        200,
        json!({
            "ok": true,
            "user": user.to_json(),
            "role": user.role,
            "api_access": user.has_permission(users::PERMISSION_API_ACCESS),
            "session": session.is_some(),
            "expires_at_ms": session.as_ref().map(|item| item.expires_ms),
            "remember": session.as_ref().map(|item| item.remember).unwrap_or(false),
        }),
    )
}

fn update_auth_route(state: &mut AppState, body: &str) -> (u16, Value) {
    let obj = match parse_body_object(body) {
        Ok(obj) => obj,
        Err(err) => return err,
    };
    let require = match obj.get("require_api_token") {
        Some(Value::Bool(flag)) => *flag,
        Some(_) => {
            return (
                400,
                json!({ "error": "field 'require_api_token' must be a boolean" }),
            )
        }
        None => {
            return (
                400,
                json!({ "error": "field 'require_api_token' is required" }),
            )
        }
    };
    state.auth.require_api_token = require;
    (200, auth_json(state))
}

fn create_user_route(state: &mut AppState, body: &str) -> (u16, Value) {
    if body.trim().is_empty() {
        return (400, json!({ "error": "User details required." }));
    }
    let obj = match parse_body_object(body) {
        Ok(obj) => obj,
        Err(_) => return (400, json!({ "error": "User details required." })),
    };
    let name = match obj.get("user_name").or_else(|| obj.get("name")) {
        Some(Value::String(value)) => value.trim().to_string(),
        Some(_) => return (400, json!({ "error": "field 'user_name' must be a string" })),
        None => return (400, json!({ "error": "User name required." })),
    };
    if name.is_empty() {
        return (400, json!({ "error": "User name required." }));
    }
    let password = match obj.get("password") {
        Some(Value::String(value)) if !value.is_empty() => value.clone(),
        Some(Value::String(_)) | None => return (400, json!({ "error": "Password required." })),
        Some(_) => return (400, json!({ "error": "field 'password' must be a string" })),
    };
    let role = match obj.get("role").or_else(|| obj.get("user_role")) {
        None | Some(Value::Null) => None,
        Some(Value::String(value)) => Some(value.clone()),
        Some(_) => return (400, json!({ "error": "field 'role' must be a string" })),
    };
    let permissions = match obj.get("permissions") {
        None | Some(Value::Null) => None,
        Some(Value::Array(items)) => {
            let mut list = Vec::new();
            for item in items {
                match item {
                    Value::String(text) if !text.trim().is_empty() => list.push(text.clone()),
                    _ => {
                        return (
                            400,
                            json!({ "error": "field 'permissions' must be an array of non-empty strings" }),
                        )
                    }
                }
            }
            Some(list)
        }
        Some(_) => {
            return (
                400,
                json!({ "error": "field 'permissions' must be an array of strings" }),
            )
        }
    };
    match state
        .users
        .create(&name, &password, role.as_deref(), permissions)
    {
        Ok(user) => (
            201,
            json!({
                "ok": true,
                "id": user.identifier,
                "identifier": user.identifier,
                "name": user.name,
                "description": user.description,
                "user": user.to_json(),
            }),
        ),
        Err(UserError::InvalidInput(message)) => (400, json!({ "error": message })),
        Err(err @ UserError::DuplicateName(_)) => (409, json!({ "error": err.to_string() })),
    }
}

fn get_user_route(state: &AppState, id: &str) -> (u16, Value) {
    match state.users.get(id) {
        Some(user) => (200, json!({ "ok": true, "user": user.to_json() })),
        None => (
            404,
            json!({ "error": format!("Could not find user with identifier {id}") }),
        ),
    }
}

/* ------------------------------------------------------------------------- */
/* Push queue scheduler (push_policy + gzip/prefix manifest upload)          */
/* ------------------------------------------------------------------------- */

fn push_queue_status_route(state: &AppState) -> (u16, Value) {
    let env = push_daemon::env_queue_config().map(|(dir, prefix, interval_ms)| {
        json!({
            "dir": dir.to_string_lossy().replace('\\', "/"),
            "prefix": prefix,
            "interval_ms": interval_ms,
        })
    });
    (
        200,
        json!({
            "ok": true,
            "queue": state.push_queue.status_json(),
            "env_queue": env,
        }),
    )
}

/// `POST /api/push/queue/process`
///
/// Body: `{"dir": "<queue dir>", "prefix"?: "out/run", "compress_manifest"?:
/// true, "now_secs"?: <f64>, "retry_interval_secs"?: <f64>}`. Scans the
/// directory and pushes pending files to the configured S3-compatible output
/// under the push policy (2 local tries in round 1, 1 in later rounds, 3 outer
/// rounds then drop; master once; variant gating; gzip manifests).
fn push_queue_process_route(state: &mut AppState, body: &str) -> (u16, Value) {
    let obj = match parse_body_object(body) {
        Ok(obj) => obj,
        Err(err) => return err,
    };
    let dir = match obj.get("dir") {
        Some(Value::String(value)) if !value.trim().is_empty() => value.trim().to_string(),
        Some(Value::String(_)) | None => {
            return (400, json!({ "error": "field 'dir' is required" }))
        }
        Some(_) => return (400, json!({ "error": "field 'dir' must be a string" })),
    };
    let path = Path::new(&dir);
    if !path.is_dir() {
        return (
            400,
            json!({ "error": format!("queue directory '{dir}' does not exist or is not a directory") }),
        );
    }
    let prefix = match obj.get("prefix") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(value)) => value.clone(),
        Some(_) => return (400, json!({ "error": "field 'prefix' must be a string" })),
    };
    let compress_manifest = match obj.get("compress_manifest") {
        None | Some(Value::Null) => true,
        Some(Value::Bool(flag)) => *flag,
        Some(_) => return (400, json!({ "error": "field 'compress_manifest' must be a boolean" })),
    };
    let now_secs = match obj.get("now_secs") {
        None | Some(Value::Null) => (now_epoch_ms() as f64) / 1000.0,
        Some(Value::Number(number)) => match number.as_f64() {
            Some(value) if value.is_finite() => value,
            _ => return (400, json!({ "error": "field 'now_secs' must be a finite number" })),
        },
        Some(_) => return (400, json!({ "error": "field 'now_secs' must be a number" })),
    };
    let retry_interval_secs = match obj.get("retry_interval_secs") {
        None | Some(Value::Null) => push_daemon::DEFAULT_RETRY_INTERVAL_SECS,
        Some(Value::Number(number)) => match number.as_f64() {
            Some(value) if value.is_finite() && value >= 0.0 => value,
            _ => {
                return (
                    400,
                    json!({ "error": "field 'retry_interval_secs' must be a non-negative number" }),
                )
            }
        },
        Some(_) => {
            return (
                400,
                json!({ "error": "field 'retry_interval_secs' must be a number" }),
            )
        }
    };
    if let Err(err) = state.outputs.validate() {
        return (400, json!({ "error": format!("outputs: {err}") }));
    }
    let report = state.push_queue.process(
        &state.outputs,
        path,
        &prefix,
        compress_manifest,
        now_secs,
        retry_interval_secs,
    );
    (200, report)
}

/* ------------------------------------------------------------------------- */
/* Outbound event webhooks                                                   */
/* ------------------------------------------------------------------------- */

fn parse_webhook_id(id_text: &str) -> Result<u32, (u16, Value)> {
    id_text
        .parse::<u32>()
        .ok()
        .filter(|id| *id > 0)
        .ok_or_else(|| {
            (
                400,
                json!({ "error": format!("invalid webhook id '{id_text}'") }),
            )
        })
}

fn webhook_error_response(err: WebhookError) -> (u16, Value) {
    match err {
        WebhookError::Invalid(message) => (400, json!({ "error": message })),
        WebhookError::NotFound(id) => (404, json!({ "error": format!("webhook {id} not found") })),
    }
}

fn webhook_events_route() -> (u16, Value) {
    (
        200,
        json!({
            "ok": true,
            "events": webhooks::KNOWN_EVENTS,
            "test_event": webhooks::TEST_EVENT,
            "signature_header": webhooks::SIGNATURE_HEADER,
            "events_headers": [
                webhooks::EVENT_HEADER,
                webhooks::DELIVERY_HEADER,
                webhooks::TIMESTAMP_HEADER,
            ],
        }),
    )
}

/// Parse the `events` filter field. `events` may be an array of event type
/// strings or a single string; it defaults to `["*"]` on create.
fn parse_webhook_events_field(
    obj: &Map<String, Value>,
    default_all: bool,
) -> Result<Option<Vec<String>>, (u16, Value)> {
    match obj.get("events") {
        None | Some(Value::Null) => Ok(if default_all {
            Some(vec!["*".to_string()])
        } else {
            None
        }),
        Some(Value::String(text)) => Ok(Some(vec![text.clone()])),
        Some(Value::Array(items)) => {
            let mut events = Vec::with_capacity(items.len());
            for item in items {
                match item {
                    Value::String(text) => events.push(text.clone()),
                    _ => {
                        return Err((
                            400,
                            json!({ "error": "field 'events' must contain event type strings" }),
                        ))
                    }
                }
            }
            Ok(Some(events))
        }
        Some(_) => Err((
            400,
            json!({ "error": "field 'events' must be an array of event type strings" }),
        )),
    }
}

/// `GET /api/webhooks` — list redacted subscriptions, known events and
/// delivery semantics bounds.
fn list_webhooks_route(state: &AppState) -> (u16, Value) {
    (200, state.webhooks.list_json())
}

/// `POST /api/webhooks` — create a subscription.
///
/// Body: `{"name","url","secret","events"?:["*"|event...],"enabled"?:bool}`.
/// The signing secret is required on create and never returned by the API.
fn create_webhook_route(state: &AppState, body: &str) -> (u16, Value) {
    let obj = match parse_body_object(body) {
        Ok(obj) => obj,
        Err(err) => return err,
    };
    let name = match parse_required_string(&obj, "name") {
        Ok(value) => value.to_string(),
        Err(err) => return err,
    };
    let url = match parse_required_string(&obj, "url") {
        Ok(value) => value.to_string(),
        Err(err) => return err,
    };
    let secret = match parse_required_string(&obj, "secret") {
        Ok(value) => value.to_string(),
        Err(err) => return err,
    };
    let events = match parse_webhook_events_field(&obj, true) {
        Ok(Some(events)) => events,
        Ok(None) => vec!["*".to_string()],
        Err(err) => return err,
    };
    let enabled = match obj.get("enabled") {
        None | Some(Value::Null) => true,
        Some(Value::Bool(flag)) => *flag,
        Some(_) => return (400, json!({ "error": "field 'enabled' must be a boolean" })),
    };
    match state.webhooks.create(
        WebhookCreate {
            name,
            url,
            secret,
            events,
            enabled,
        },
        now_epoch_ms(),
    ) {
        Ok(webhook) => (201, json!({ "ok": true, "webhook": webhook })),
        Err(err) => webhook_error_response(err),
    }
}

/// `GET /api/webhooks/{id}` — one redacted subscription.
fn get_webhook_route(state: &AppState, id_text: &str) -> (u16, Value) {
    let id = match parse_webhook_id(id_text) {
        Ok(id) => id,
        Err(err) => return err,
    };
    match state.webhooks.get_json(id) {
        Some(webhook) => (200, json!({ "ok": true, "webhook": webhook })),
        None => (404, json!({ "error": format!("webhook {id} not found") })),
    }
}

fn is_reserved_webhook_segment(id_text: &str) -> bool {
    matches!(id_text, "events" | "deliveries")
}

/// `PUT/POST /api/webhooks/{id}` — partial update. Omitted or blank `secret`
/// preserves the stored signing secret; a non-empty `secret` rotates it.
fn update_webhook_route(state: &AppState, id_text: &str, body: &str) -> (u16, Value) {
    if is_reserved_webhook_segment(id_text) {
        return (405, json!({ "error": "method not allowed" }));
    }
    let id = match parse_webhook_id(id_text) {
        Ok(id) => id,
        Err(err) => return err,
    };
    let obj = match parse_body_object(body) {
        Ok(obj) => obj,
        Err(err) => return err,
    };
    let mut patch = WebhookPatch::default();
    match obj.get("name") {
        None | Some(Value::Null) => {}
        Some(Value::String(text)) => patch.name = Some(text.clone()),
        Some(_) => return (400, json!({ "error": "field 'name' must be a string" })),
    }
    match obj.get("url") {
        None | Some(Value::Null) => {}
        Some(Value::String(text)) => patch.url = Some(text.clone()),
        Some(_) => return (400, json!({ "error": "field 'url' must be a string" })),
    }
    match obj.get("secret") {
        None | Some(Value::Null) => {}
        Some(Value::String(text)) if text.trim().is_empty() => {}
        Some(Value::String(text)) => patch.secret = Some(text.clone()),
        Some(_) => return (400, json!({ "error": "field 'secret' must be a string" })),
    }
    match parse_webhook_events_field(&obj, false) {
        Ok(events) => patch.events = events,
        Err(err) => return err,
    }
    match obj.get("enabled") {
        None | Some(Value::Null) => {}
        Some(Value::Bool(flag)) => patch.enabled = Some(*flag),
        Some(_) => return (400, json!({ "error": "field 'enabled' must be a boolean" })),
    }
    match state.webhooks.update(id, patch, now_epoch_ms()) {
        Ok(webhook) => (200, json!({ "ok": true, "webhook": webhook })),
        Err(err) => webhook_error_response(err),
    }
}

/// `DELETE /api/webhooks/{id}` — remove a subscription.
fn remove_webhook_route(state: &AppState, id_text: &str) -> (u16, Value) {
    if is_reserved_webhook_segment(id_text) {
        return (405, json!({ "error": "method not allowed" }));
    }
    let id = match parse_webhook_id(id_text) {
        Ok(id) => id,
        Err(err) => return err,
    };
    match state.webhooks.remove(id) {
        Some(removed) => (200, json!({ "ok": true, "id": id, "removed": removed })),
        None => (404, json!({ "error": format!("webhook {id} not found") })),
    }
}

/// `POST /api/webhooks/{id}/test` — enqueue a `webhook.test` delivery to one
/// subscription (works even when disabled; returns `202` with the delivery id
/// and envelope; delivery completes asynchronously in the background worker).
fn test_webhook_route(state: &AppState, id_text: &str, body: &str) -> (u16, Value) {
    let id = match parse_webhook_id(id_text) {
        Ok(id) => id,
        Err(err) => return err,
    };
    let mut note: Option<String> = None;
    if !body.trim().is_empty() {
        let obj = match parse_body_object(body) {
            Ok(obj) => obj,
            Err(err) => return err,
        };
        match obj.get("note") {
            None | Some(Value::Null) => {}
            Some(Value::String(text)) => note = Some(text.clone()),
            Some(_) => return (400, json!({ "error": "field 'note' must be a string" })),
        }
    }
    match state.webhooks.enqueue_test(id, note.as_deref()) {
        Ok(reply) => (202, reply),
        Err(err) => webhook_error_response(err),
    }
}

fn query_value<'a>(path: &'a str, key: &str) -> Option<&'a str> {
    let (_, query) = path.split_once('?')?;
    for pair in query.split('&') {
        let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
        if name == key {
            return Some(value);
        }
    }
    None
}

/// `GET /api/webhooks/deliveries` and `GET /api/webhooks/{id}/deliveries` —
/// bounded in-memory delivery log, newest first. Optional `?limit=N`
/// (clamped to `1..=200`, default 50).
fn webhook_deliveries_route(
    state: &AppState,
    webhook_id_text: Option<&str>,
    path: &str,
) -> (u16, Value) {
    let webhook_id = match webhook_id_text {
        Some(text) => {
            let id = match parse_webhook_id(text) {
                Ok(id) => id,
                Err(err) => return err,
            };
            if state.webhooks.get_json(id).is_none() {
                return (404, json!({ "error": format!("webhook {id} not found") }));
            }
            Some(id)
        }
        None => None,
    };
    let limit = match query_value(path, "limit") {
        None => None,
        Some(raw) => match raw.trim().parse::<usize>() {
            Ok(value) if value > 0 => Some(value),
            _ => {
                return (
                    400,
                    json!({ "error": "query parameter 'limit' must be a positive integer" }),
                )
            }
        },
    };
    let mut value = state.webhooks.deliveries_json(webhook_id, limit);
    if let Some(id) = webhook_id {
        value["webhook_id"] = json!(id);
    }
    (200, value)
}

/// Map live publisher errors to HTTP status and a JSON error envelope.
fn live_publish_error_response(err: LivePublishError) -> (u16, Value) {
    let status = match &err {
        LivePublishError::Validation(_) => 400,
        LivePublishError::Capacity(_) => 429,
        LivePublishError::Spawn(_) => 500,
        LivePublishError::NotFound(_) => 404,
    };
    (status, json!({ "ok": false, "error": err.to_string() }))
}

fn parse_live_publish_id(id_text: &str) -> Result<u32, (u16, Value)> {
    id_text
        .parse::<u32>()
        .ok()
        .filter(|id| *id > 0)
        .ok_or_else(|| {
            (
                400,
                json!({ "ok": false, "error": format!("invalid publish job id '{id_text}'") }),
            )
        })
}

/// `POST /api/live/publish`
///
/// Body: `{"protocol"?: "rtmp|rtmps|srt|rist|mpegts|udp|rtp|tcp", "target":
/// "<scheme>://...", "source_file"?: "<path>" | "source_url"?: "<url>|lavfi:<graph>",
/// "loop"?: bool, "timeout_secs"?: u32, "video_bitrate"?: "2500k",
/// "audio_bitrate"?: "128k", "keyframe_secs"?: u32, "package_id"?: u32,
/// "name"?: "...", "encode"?: {...}}`. Starts a bounded outbound ffmpeg
/// publish job; returns HTTP 201 with the job snapshot (pid, status, args,
/// stderr). Capacity exhaustion returns 429, validation errors 400.
fn emit_publish_failed(state: &AppState, data: Value) {
    state
        .webhooks
        .emit(webhooks::EVENT_LIVE_PUBLISH_FAILED, data);
}

/// Best-effort protocol/target/name extraction from a raw publish body, used
/// for `live.publish.failed` events when request validation fails.
fn raw_publish_identity(value: &Value) -> Value {
    let target = live_publish::TARGET_KEYS
        .iter()
        .find_map(|key| value.get(*key).and_then(Value::as_str))
        .or_else(|| value.get("target").and_then(Value::as_str));
    json!({
        "protocol": value.get("protocol").and_then(Value::as_str),
        "target": target,
        "name": value.get("name").and_then(Value::as_str),
    })
}

fn live_publish_start_route(state: &AppState, body: &str) -> (u16, Value) {
    if body.trim().is_empty() {
        emit_publish_failed(
            state,
            json!({ "stage": "validate", "error": "request body is empty" }),
        );
        return (
            400,
            json!({ "ok": false, "error": "request body is empty" }),
        );
    }
    let value: Value = match serde_json::from_str(body) {
        Ok(value) => value,
        Err(err) => {
            let message = format!("invalid JSON: {err}");
            emit_publish_failed(
                state,
                json!({ "stage": "validate", "error": message }),
            );
            return (
                400,
                json!({ "ok": false, "error": message }),
            );
        }
    };
    let request = match live_publish::PublishRequest::from_json(&value) {
        Ok(request) => request,
        Err(message) => {
            let mut data = raw_publish_identity(&value);
            data["stage"] = json!("validate");
            data["error"] = json!(message);
            emit_publish_failed(state, data);
            return (400, json!({ "ok": false, "error": message }));
        }
    };
    let request_data = json!({
        "protocol": request.protocol.as_str(),
        "target": request.target,
        "name": request.name,
        "package_id": request.package_id,
    });
    if let Some(package_id) = request.package_id {
        if state.packages.get(package_id).is_none() {
            let message = format!("package {package_id} not found");
            let mut data = request_data.clone();
            data["stage"] = json!("validate");
            data["error"] = json!(message);
            emit_publish_failed(state, data);
            return (
                400,
                json!({
                    "ok": false,
                    "error": message,
                }),
            );
        }
    }
    match state.live_publisher.start(&request) {
        Ok(job) => {
            state.webhooks.emit(
                webhooks::EVENT_LIVE_PUBLISH_STARTED,
                json!({ "job": job }),
            );
            (201, json!({ "ok": true, "job": job }))
        }
        Err(err) => {
            let mut data = request_data;
            data["stage"] = json!("start");
            data["error"] = json!(err.to_string());
            emit_publish_failed(state, data);
            live_publish_error_response(err)
        }
    }
}

/// `GET /api/live/publish/{id}` — one job snapshot with live status, pid,
/// exit code, elapsed time and bounded stderr tail.
fn live_publish_status_route(state: &AppState, id_text: &str) -> (u16, Value) {
    let id = match parse_live_publish_id(id_text) {
        Ok(id) => id,
        Err(err) => return err,
    };
    match state.live_publisher.status_json(id) {
        Ok(value) => (200, value),
        Err(err) => live_publish_error_response(err),
    }
}

/// `POST /api/live/publish/{id}/stop` (graceful `q` then kill) or
/// `POST /api/live/publish/{id}/cancel` (immediate kill). Finished jobs are
/// reported unchanged with `already_finished: true`.
fn live_publish_control_route(state: &AppState, id_text: &str, action: &str) -> (u16, Value) {
    let id = match parse_live_publish_id(id_text) {
        Ok(id) => id,
        Err(err) => return err,
    };
    let outcome = match action {
        "stop" => state.live_publisher.stop(id),
        "cancel" => state.live_publisher.cancel(id),
        _ => {
            return (
                405,
                json!({ "error": format!("unsupported live publish action '{action}'") }),
            )
        }
    };
    match outcome {
        Ok(value) => (200, value),
        Err(err) => live_publish_error_response(err),
    }
}

fn snmp_agent_status_route(state: &AppState) -> (u16, Value) {
    let error = snmp_validation_error(state);
    state.refresh_snmp_agent_view();
    (
        200,
        state
            .snmp_agent
            .status_json(&state.snmp, &state.oids, error.as_deref()),
    )
}

/// `POST /api/snmp/agent/start`
///
/// Optional body overrides persisted agent settings before starting:
/// `{"bind": "127.0.0.1:0", "community": "public"}`. Starts the UDP serve
/// thread with the current [`OidMap`] and live channel values.
fn snmp_agent_start_route(state: &mut AppState, body: &str) -> (u16, Value) {
    if !body.trim().is_empty() {
        let obj = match parse_body_object(body) {
            Ok(obj) => obj,
            Err(err) => return err,
        };
        let mut next = state.snmp.clone();
        for key in ["bind", "community", "trap_destination"] {
            match obj.get(key) {
                None => {}
                Some(Value::String(value)) => match key {
                    "bind" => next.bind = value.trim().to_string(),
                    "community" => next.community = value.clone(),
                    _ => next.trap_destination = value.trim().to_string(),
                },
                Some(_) => {
                    return (
                        400,
                        json!({ "error": format!("field '{key}' must be a string") }),
                    )
                }
            }
        }
        if let Some(value) = obj.get("enabled") {
            match value {
                Value::Bool(flag) => next.enabled = *flag,
                _ => return (400, json!({ "error": "field 'enabled' must be a boolean" })),
            }
        } else {
            next.enabled = true;
        }
        if let Err(err) = next.validate() {
            return (400, json!({ "error": err.to_string() }));
        }
        // The OID map must also be valid, otherwise the agent has nothing sane
        // to serve.
        if let Err(err) = state.oids.validate() {
            return (400, json!({ "error": err.to_string() }));
        }
        state.snmp = next;
    }
    if let Err(err) = state.snmp.validate() {
        return (400, json!({ "error": err.to_string() }));
    }
    if let Err(err) = state.oids.validate() {
        return (400, json!({ "error": err.to_string() }));
    }
    let view = AgentView::from_state(state, &state.oids);
    match state.snmp_agent.start(&state.snmp, view) {
        Ok(bound) => {
            let error = snmp_validation_error(state);
            let (status, mut value) = snmp_agent_status_route(state);
            value["started"] = json!(true);
            value["bound"] = json!(bound.to_string());
            let _ = error;
            (status, value)
        }
        Err(err) => (500, json!({ "error": err })),
    }
}

fn snmp_agent_stop_route(state: &mut AppState) -> (u16, Value) {
    state.snmp_agent.stop();
    let error = snmp_validation_error(state);
    let (status, mut value) = (
        200,
        state
            .snmp_agent
            .status_json(&state.snmp, &state.oids, error.as_deref()),
    );
    value["stopped"] = json!(true);
    (status, value)
}

fn snmp_validation_error(state: &AppState) -> Option<String> {
    state
        .snmp
        .validate()
        .err()
        .map(|err| err.to_string())
        .or_else(|| state.oids.validate().err().map(|err| err.to_string()))
}

/// Body of one response produced by [`route_http`]: either JSON or an embedded
/// Web GUI asset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResponseBody {
    Json(Value),
    Asset(UiAsset),
    /// Plain-text body sent verbatim (used by the 401 token failure).
    Text(String),
    /// Raw bytes with an explicit content type (materialized package artifacts).
    File { content_type: String, bytes: Vec<u8> },
}

/// Complete logical response for one request, before wire formatting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    pub body: ResponseBody,
}

impl HttpResponse {
    fn json(status: u16, value: Value) -> Self {
        Self {
            status,
            body: ResponseBody::Json(value),
        }
    }
}

/// Full HTTP router: serves the embedded Web GUI on `GET /`, `GET /ui/app.js`
/// and `GET /ui/style.css`, and delegates every other path to [`route`].
///
/// Non-GET requests to an asset path return `405` with a JSON error body, like
/// any other known route called with the wrong method.
pub fn route_http(state: &mut AppState, method: &str, path: &str, body: &str) -> HttpResponse {
    route_http_with_headers(state, method, path, body, &[])
}

/// Whether a request target is subject to REST token auth when enabled.
/// Every `/api` route requires a token except the public `GET /api/auth`
/// status probe, `POST /api/login`, `POST /api/logout` and non-API paths such
/// as `/health` or the UI.
pub fn api_path_requires_auth(method: &str, path: &str) -> bool {
    let path_only = path.split('?').next().unwrap_or(path);
    if !(path_only == "/api" || path_only.starts_with("/api/")) {
        return false;
    }
    if method.eq_ignore_ascii_case("GET") && path_only == "/api/auth" {
        return false;
    }
    if method.eq_ignore_ascii_case("POST")
        && (path_only == "/api/login" || path_only == "/api/logout")
    {
        return false;
    }
    true
}

/// Look up the `token` header (case-insensitive name) in `headers`.
fn token_header<'a>(headers: &'a [(String, String)]) -> Option<&'a str> {
    headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("token"))
        .map(|(_, value)| value.as_str())
}

/// Full HTTP router with request headers: enforces the optional REST token
/// check before delegating to the embedded UI router / [`route`].
///
/// When [`effective_require_api_token`] is true, an `/api` request must carry
/// a `token` header equal to the GUID of a stored user with `ApiAccess`;
/// otherwise the response is HTTP 401 with the exact plain-text body
/// [`users::UNAUTHORIZED_BODY`].
pub fn route_http_with_headers(
    state: &mut AppState,
    method: &str,
    path: &str,
    body: &str,
    headers: &[(String, String)],
) -> HttpResponse {
    let header_token = token_header(headers).map(str::to_string);
    if effective_require_api_token(state) && api_path_requires_auth(method, path) {
        let authorized = header_token
            .as_deref()
            .and_then(|token| token_authorized_user(state, token))
            .is_some();
        if !authorized {
            return HttpResponse {
                status: 401,
                body: ResponseBody::Text(users::UNAUTHORIZED_BODY.to_string()),
            };
        }
    }
    let path_only = path.split('?').next().unwrap_or(path);
    let trimmed = path_only.trim_matches('/');
    let parts: Vec<&str> = if trimmed.is_empty() {
        Vec::new()
    } else {
        trimmed.split('/').collect()
    };
    if let Some(asset) = ui::asset_for(parts.as_slice()) {
        if method.eq_ignore_ascii_case("GET") {
            return HttpResponse {
                status: 200,
                body: ResponseBody::Asset(asset),
            };
        }
        return HttpResponse::json(405, json!({ "error": "method not allowed" }));
    }
    // Materialized package artifacts (`/packages/<id>/<file>`) are served
    // read-only from `<packages dir>/<id>/` with an allow-listed file name.
    if (3..=5).contains(&parts.len()) && parts[0] == "packages" {
        let relative = parts[2..].join("/");
        if method.eq_ignore_ascii_case("GET") {
            if let Some((content_type, bytes)) = read_package_file(parts[1], &relative) {
                return HttpResponse {
                    status: 200,
                    body: ResponseBody::File {
                        content_type,
                        bytes,
                    },
                };
            }
        } else if read_package_file(parts[1], &relative).is_some() {
            return HttpResponse::json(405, json!({ "error": "method not allowed" }));
        }
    }
    // Live channel HLS preview playlist/segments: `/channels/{id}/live/{file}`.
    if parts.len() == 4
        && parts[0] == "channels"
        && parts[2] == "live"
        && parts[1].parse::<u32>().ok().is_some_and(|id| id > 0)
        && is_safe_package_file(parts[3])
    {
        if !method.eq_ignore_ascii_case("GET") {
            return HttpResponse::json(405, json!({ "error": "method not allowed" }));
        }
        let id: u32 = parts[1].parse().unwrap_or(0);
        if let Some(channel) = state.channels.get(id) {
            let dir = if channel.output_dir.trim().is_empty() {
                crate::media_pipeline::default_output_dir(id)
            } else {
                std::path::PathBuf::from(channel.output_dir.trim())
            };
            let path = dir.join(parts[3]);
            if path.is_file() {
                if let Ok(bytes) = fs::read(&path) {
                    let name = parts[3];
                    let content_type = if name.ends_with(".m3u8") {
                        "application/vnd.apple.mpegurl"
                    } else if name.ends_with(".ts") {
                        "video/mp2t"
                    } else if name.ends_with(".m4s") {
                        "video/iso.segment"
                    } else if name.ends_with(".mp4") {
                        "video/mp4"
                    } else {
                        "application/octet-stream"
                    };
                    return HttpResponse {
                        status: 200,
                        body: ResponseBody::File {
                            content_type: content_type.to_string(),
                            bytes,
                        },
                    };
                }
            }
        }
        return HttpResponse::json(404, json!({ "error": "live preview file not found" }));
    }
    // In-app caption preview route `/live/captions/<machine>/<channel>` serves
    // the SPA shell; the client maps the path onto its `#/live/captions/...`
    // hash screen.
    if parts.len() == 4
        && parts[0] == "live"
        && parts[1] == "captions"
        && !parts[2].is_empty()
        && parts[3].parse::<u32>().is_ok()
    {
        if method.eq_ignore_ascii_case("GET") {
            return HttpResponse {
                status: 200,
                body: ResponseBody::Asset(ui::INDEX),
            };
        }
        return HttpResponse::json(405, json!({ "error": "method not allowed" }));
    }
    let (status, value) = route_with_token(state, method, path, body, header_token.as_deref());
    HttpResponse::json(status, value)
}

fn parse_body_object(body: &str) -> Result<Map<String, Value>, (u16, Value)> {
    if body.trim().is_empty() {
        return Err((400, json!({ "error": "request body is empty" })));
    }
    let value: Value = match serde_json::from_str(body) {
        Ok(value) => value,
        Err(err) => return Err((400, json!({ "error": format!("invalid JSON: {err}") }))),
    };
    match value {
        Value::Object(obj) => Ok(obj),
        _ => Err((
            400,
            json!({ "error": "request body must be a JSON object" }),
        )),
    }
}

fn optional_string_field(obj: &Map<String, Value>, key: &str) -> Result<Option<String>, String> {
    match obj.get(key) {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(String::new())),
        Some(Value::String(value)) => Ok(Some(value.trim().to_string())),
        Some(_) => Err(format!("field '{key}' must be a string")),
    }
}

/// Program may arrive as a numeric program id or as a name string.
fn optional_id_text_field(obj: &Map<String, Value>, key: &str) -> Result<Option<String>, String> {
    match obj.get(key) {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(String::new())),
        Some(Value::String(value)) => Ok(Some(value.trim().to_string())),
        Some(Value::Number(value)) => Ok(Some(value.to_string())),
        Some(_) => Err(format!("field '{key}' must be a string or number")),
    }
}

fn channel_detail_string(obj: &Map<String, Value>, key: &str) -> Result<String, String> {
    if key == "program" {
        return Ok(optional_id_text_field(obj, key)?.unwrap_or_default());
    }
    Ok(optional_string_field(obj, key)?.unwrap_or_default())
}

fn parse_channel_encode(obj: &Map<String, Value>) -> Result<Option<crate::hwaccel::EncodeOptions>, String> {
    if let Some(v) = obj.get("encode").or_else(|| obj.get("Encode")) {
        return match v {
            Value::Null => Ok(None),
            Value::Object(map) => crate::hwaccel::EncodeOptions::from_json(map).map(Some),
            _ => Err("field 'encode' must be an object".into()),
        };
    }
    // Also accept encode-policy keys at the top level of the channel body.
    let mut policy = Map::new();
    for key in ["codec", "prefer", "force_gpu", "threads", "filter_threads", "bitrate", "low_priority", "encoder", "device", "gpu"] {
        if let Some(v) = obj.get(key) {
            policy.insert(key.to_string(), v.clone());
        }
    }
    if policy.is_empty() {
        Ok(None)
    } else {
        crate::hwaccel::EncodeOptions::from_json(&policy).map(Some)
    }
}

fn parse_channel_details(obj: &Map<String, Value>) -> Result<ChannelDetails, String> {
    let captioning = match obj.get("captioning") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(value)) => *value,
        Some(_) => return Err("field 'captioning' must be a boolean".into()),
    };
    Ok(ChannelDetails {
        description: channel_detail_string(obj, "description")?,
        program: channel_detail_string(obj, "program")?,
        video_stream: channel_detail_string(obj, "video_stream")?,
        audio_stream: channel_detail_string(obj, "audio_stream")?,
        captioning,
        caption_cues: Vec::new(),
        package: channel_detail_string(obj, "package")?,
        outputs: channel_detail_string(obj, "outputs")?,
        source_url: channel_detail_string(obj, "source_url")?,
        output_dir: channel_detail_string(obj, "output_dir")?,
        segment_secs: optional_segment_secs(obj)?,
        encode: parse_channel_encode(obj)?,
    })
}

fn optional_segment_secs(obj: &Map<String, Value>) -> Result<Option<u32>, String> {
    match obj.get("segment_secs") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(number)) => number
            .as_u64()
            .and_then(|value| u32::try_from(value).ok())
            .filter(|value| (1..=60).contains(value))
            .map(Some)
            .ok_or_else(|| "field 'segment_secs' must be an integer in 1..=60".to_string()),
        Some(_) => Err("field 'segment_secs' must be an integer".to_string()),
    }
}

fn parse_required_string<'a>(
    obj: &'a Map<String, Value>,
    key: &str,
) -> Result<&'a str, (u16, Value)> {
    match obj.get(key) {
        Some(Value::String(value)) => Ok(value.as_str()),
        Some(_) => Err((
            400,
            json!({ "error": format!("field '{key}' must be a string") }),
        )),
        None => Err((
            400,
            json!({ "error": format!("field '{key}' is required") }),
        )),
    }
}

fn create_channel(state: &mut AppState, body: &str) -> (u16, Value) {
    let obj = match parse_body_object(body) {
        Ok(obj) => obj,
        Err(err) => return err,
    };
    let name = match parse_required_string(&obj, "name") {
        Ok(name) => name,
        Err(err) => return err,
    };
    let source = match parse_required_string(&obj, "source") {
        Ok(source) => source,
        Err(err) => return err,
    };
    let details = match parse_channel_details(&obj) {
        Ok(details) => details,
        Err(message) => return (400, json!({ "error": message })),
    };

    match state.channels.create_with_details(name, source, details) {
        Ok(id) => {
            let channel = state
                .channels
                .get(id)
                .map(|channel| channel.to_json())
                .unwrap_or(Value::Null);
            state
                .webhooks
                .emit(webhooks::EVENT_CHANNEL_CREATED, json!({ "channel": channel }));
            (201, json!({ "ok": true, "id": id, "channel": channel }))
        }
        Err(ChannelError::InvalidInput(message)) => (400, json!({ "error": message })),
        Err(err) => (400, json!({ "error": err.to_string() })),
    }
}

fn update_channel(state: &mut AppState, id_text: &str, body: &str) -> (u16, Value) {
    let id: u32 = match id_text.parse() {
        Ok(id) => id,
        Err(_) => return (400, json!({ "error": "invalid channel id" })),
    };
    let obj = match parse_body_object(body) {
        Ok(obj) => obj,
        Err(err) => return err,
    };
    let mut update = ChannelUpdate::default();
    update.name = match optional_string_field(&obj, "name") {
        Ok(value) => value,
        Err(message) => return (400, json!({ "error": message })),
    };
    update.source = match optional_string_field(&obj, "source") {
        Ok(value) => value,
        Err(message) => return (400, json!({ "error": message })),
    };
    match optional_string_field(&obj, "description") {
        Ok(value) => update.description = value,
        Err(message) => return (400, json!({ "error": message })),
    }
    match optional_id_text_field(&obj, "program") {
        Ok(value) => update.program = value,
        Err(message) => return (400, json!({ "error": message })),
    }
    match optional_string_field(&obj, "video_stream") {
        Ok(value) => update.video_stream = value,
        Err(message) => return (400, json!({ "error": message })),
    }
    match optional_string_field(&obj, "audio_stream") {
        Ok(value) => update.audio_stream = value,
        Err(message) => return (400, json!({ "error": message })),
    }
    match optional_string_field(&obj, "package") {
        Ok(value) => update.package = value,
        Err(message) => return (400, json!({ "error": message })),
    }
    match optional_string_field(&obj, "outputs") {
        Ok(value) => update.outputs = value,
        Err(message) => return (400, json!({ "error": message })),
    }
    match optional_string_field(&obj, "source_url") {
        Ok(value) => update.source_url = value,
        Err(message) => return (400, json!({ "error": message })),
    }
    match optional_string_field(&obj, "output_dir") {
        Ok(value) => update.output_dir = value,
        Err(message) => return (400, json!({ "error": message })),
    }
    match optional_segment_secs(&obj) {
        Ok(value) => update.segment_secs = value,
        Err(message) => return (400, json!({ "error": message })),
    }
    match parse_channel_encode(&obj) {
        Ok(value) => update.encode = value,
        Err(message) => return (400, json!({ "error": message })),
    }
    match obj.get("captioning") {
        None => {}
        Some(Value::Bool(value)) => update.captioning = Some(*value),
        Some(_) => {
            return (
                400,
                json!({ "error": "field 'captioning' must be a boolean" }),
            )
        }
    }

    match state.channels.update(id, update) {
        Ok(()) => match state.channels.get(id) {
            Some(channel) => (200, json!({ "ok": true, "channel": channel.to_json() })),
            None => (
                500,
                json!({ "error": "channel state unavailable after update" }),
            ),
        },
        Err(ChannelError::NotFound(missing)) => (
            404,
            json!({ "error": format!("channel {missing} not found") }),
        ),
        Err(ChannelError::InvalidInput(message)) => (400, json!({ "error": message })),
        Err(err) => (409, json!({ "error": err.to_string() })),
    }
}

/* ------------------------------------------------------------------------- */
/* Sources                                                                   */
/* ------------------------------------------------------------------------- */

fn sources_json(state: &AppState) -> Value {
    let sources: Vec<Value> = state
        .sources
        .list()
        .iter()
        .map(|source| source.to_json())
        .collect();
    json!({ "sources": sources })
}

fn create_source(state: &mut AppState, body: &str) -> (u16, Value) {
    let obj = match parse_body_object(body) {
        Ok(obj) => obj,
        Err(err) => return err,
    };
    let name = match parse_required_string(&obj, "name") {
        Ok(name) => name,
        Err(err) => return err,
    };
    let kind = match parse_required_string(&obj, "kind") {
        Ok(kind) => kind,
        Err(err) => return err,
    };
    let url = match optional_string_field(&obj, "url") {
        Ok(url) => url.unwrap_or_default(),
        Err(message) => return (400, json!({ "error": message })),
    };
    let config = obj.get("config").cloned();
    match state.sources.create(name, kind, &url, config) {
        Ok(id) => {
            let source = state
                .sources
                .get(id)
                .map(|source| source.to_json())
                .unwrap_or(Value::Null);
            (201, json!({ "ok": true, "id": id, "source": source }))
        }
        Err(StoreError::Invalid(message)) => (400, json!({ "error": message })),
        Err(err) => (400, json!({ "error": err.to_string() })),
    }
}

fn update_source(state: &mut AppState, id_text: &str, body: &str) -> (u16, Value) {
    let id: u32 = match id_text.parse() {
        Ok(id) => id,
        Err(_) => return (400, json!({ "error": "invalid source id" })),
    };
    let obj = match parse_body_object(body) {
        Ok(obj) => obj,
        Err(err) => return err,
    };
    let patch = SourcePatch {
        name: match optional_string_field(&obj, "name") {
            Ok(value) => value,
            Err(message) => return (400, json!({ "error": message })),
        },
        kind: match optional_string_field(&obj, "kind") {
            Ok(value) => value,
            Err(message) => return (400, json!({ "error": message })),
        },
        url: match optional_string_field(&obj, "url") {
            Ok(value) => value,
            Err(message) => return (400, json!({ "error": message })),
        },
        config: obj.get("config").cloned(),
    };
    match state.sources.update(id, patch) {
        Ok(source) => (200, json!({ "ok": true, "source": source.to_json() })),
        Err(StoreError::NotFound(message)) => (404, json!({ "error": message })),
        Err(StoreError::Invalid(message)) => (400, json!({ "error": message })),
    }
}

fn remove_source(state: &mut AppState, id_text: &str) -> (u16, Value) {
    let id: u32 = match id_text.parse() {
        Ok(id) => id,
        Err(_) => return (400, json!({ "error": "invalid source id" })),
    };
    match state.sources.remove(id) {
        Ok(source) => (
            200,
            json!({ "ok": true, "id": id, "removed": source.to_json() }),
        ),
        Err(StoreError::NotFound(message)) => (404, json!({ "error": message })),
        Err(StoreError::Invalid(message)) => (400, json!({ "error": message })),
    }
}

/* ------------------------------------------------------------------------- */
/* Programs                                                                  */
/* ------------------------------------------------------------------------- */

fn programs_json(state: &AppState) -> Value {
    let programs: Vec<Value> = state
        .programs
        .list()
        .iter()
        .map(|program| program.to_json())
        .collect();
    json!({ "programs": programs })
}

fn parse_renditions(obj: &Map<String, Value>) -> Result<Vec<Value>, String> {
    match obj.get("renditions") {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(items)) => Ok(items.clone()),
        Some(_) => Err("field 'renditions' must be an array".into()),
    }
}

fn create_program(state: &mut AppState, body: &str) -> (u16, Value) {
    let obj = match parse_body_object(body) {
        Ok(obj) => obj,
        Err(err) => return err,
    };
    let name = match parse_required_string(&obj, "name") {
        Ok(name) => name,
        Err(err) => return err,
    };
    let description = match optional_string_field(&obj, "description") {
        Ok(description) => description.unwrap_or_default(),
        Err(message) => return (400, json!({ "error": message })),
    };
    let renditions = match parse_renditions(&obj) {
        Ok(renditions) => renditions,
        Err(message) => return (400, json!({ "error": message })),
    };
    match state.programs.create(name, &description, renditions) {
        Ok(id) => {
            let program = state
                .programs
                .get(id)
                .map(|program| program.to_json())
                .unwrap_or(Value::Null);
            (201, json!({ "ok": true, "id": id, "program": program }))
        }
        Err(StoreError::Invalid(message)) => (400, json!({ "error": message })),
        Err(err) => (400, json!({ "error": err.to_string() })),
    }
}

fn update_program(state: &mut AppState, id_text: &str, body: &str) -> (u16, Value) {
    let id: u32 = match id_text.parse() {
        Ok(id) => id,
        Err(_) => return (400, json!({ "error": "invalid program id" })),
    };
    let obj = match parse_body_object(body) {
        Ok(obj) => obj,
        Err(err) => return err,
    };
    let patch = ProgramPatch {
        name: match optional_string_field(&obj, "name") {
            Ok(value) => value,
            Err(message) => return (400, json!({ "error": message })),
        },
        description: match optional_string_field(&obj, "description") {
            Ok(value) => value,
            Err(message) => return (400, json!({ "error": message })),
        },
        renditions: match parse_renditions(&obj) {
            Ok(renditions) => {
                if obj.contains_key("renditions") {
                    Some(renditions)
                } else {
                    None
                }
            }
            Err(message) => return (400, json!({ "error": message })),
        },
    };
    match state.programs.update(id, patch) {
        Ok(program) => (200, json!({ "ok": true, "program": program.to_json() })),
        Err(StoreError::NotFound(message)) => (404, json!({ "error": message })),
        Err(StoreError::Invalid(message)) => (400, json!({ "error": message })),
    }
}

fn remove_program(state: &mut AppState, id_text: &str) -> (u16, Value) {
    let id: u32 = match id_text.parse() {
        Ok(id) => id,
        Err(_) => return (400, json!({ "error": "invalid program id" })),
    };
    match state.programs.remove(id) {
        Ok(program) => (
            200,
            json!({ "ok": true, "id": id, "removed": program.to_json() }),
        ),
        Err(StoreError::NotFound(message)) => (404, json!({ "error": message })),
        Err(StoreError::Invalid(message)) => (400, json!({ "error": message })),
    }
}

fn parse_program_id(id_text: &str) -> Result<u32, (u16, Value)> {
    id_text
        .parse::<u32>()
        .ok()
        .filter(|id| *id > 0)
        .ok_or_else(|| (400, json!({ "error": "invalid program id" })))
}

fn get_program(state: &AppState, id_text: &str) -> (u16, Value) {
    let id = match parse_program_id(id_text) {
        Ok(id) => id,
        Err(err) => return err,
    };
    match state.programs.get(id) {
        Some(program) => (200, json!({ "program": program.to_json() })),
        None => (404, json!({ "error": format!("program {id} not found") })),
    }
}

fn copy_program(state: &mut AppState, id_text: &str) -> (u16, Value) {
    let id = match parse_program_id(id_text) {
        Ok(id) => id,
        Err(err) => return err,
    };
    match state.programs.copy(id) {
        Ok(new_id) => {
            let program = state
                .programs
                .get(new_id)
                .map(|program| program.to_json())
                .unwrap_or(Value::Null);
            (201, json!({ "ok": true, "id": new_id, "program": program }))
        }
        Err(StoreError::NotFound(message)) => (404, json!({ "error": message })),
        Err(StoreError::Invalid(message)) => (400, json!({ "error": message })),
    }
}

/// Validate one segment trigger condition (`{type, value?, offset_ms?, ...}`).
pub(crate) fn normalize_condition(value: &Value, field: &str) -> Result<Value, String> {
    match value {
        Value::Null => Ok(Value::Null),
        Value::Object(obj) => {
            let kind = match obj.get("type") {
                None | Some(Value::Null) => "manual".to_string(),
                Some(Value::String(text)) => {
                    let trimmed = text.trim();
                    if trimmed.is_empty() || trimmed.chars().count() > 60 {
                        return Err(format!(
                            "field '{field}.type' must be 1..=60 characters"
                        ));
                    }
                    trimmed.to_string()
                }
                Some(_) => return Err(format!("field '{field}.type' must be a string")),
            };
            if let Some(raw) = obj.get("value") {
                if !(raw.is_null() || raw.is_string() || raw.is_number() || raw.is_boolean()) {
                    return Err(format!(
                        "field '{field}.value' must be a string, number, boolean or null"
                    ));
                }
            }
            if let Some(raw) = obj.get("offset_ms") {
                if raw.as_i64().is_none() && raw.as_u64().is_none() {
                    return Err(format!("field '{field}.offset_ms' must be an integer"));
                }
            }
            let mut out = obj.clone();
            out.insert("type".into(), Value::String(kind));
            Ok(Value::Object(out))
        }
        _ => Err(format!("field '{field}' must be a JSON object or null")),
    }
}

fn set_segment_conditions(
    state: &mut AppState,
    id_text: &str,
    rendition_text: &str,
    segment_text: &str,
    body: &str,
) -> (u16, Value) {
    let id = match parse_program_id(id_text) {
        Ok(id) => id,
        Err(err) => return err,
    };
    let ri: usize = match rendition_text.parse() {
        Ok(value) => value,
        Err(_) => return (400, json!({ "error": "invalid rendition index" })),
    };
    let si: usize = match segment_text.parse() {
        Ok(value) => value,
        Err(_) => return (400, json!({ "error": "invalid segment index" })),
    };
    let obj = match parse_body_object(body) {
        Ok(obj) => obj,
        Err(err) => return err,
    };
    let start_present = obj.contains_key("start") || obj.contains_key("start_condition");
    let end_present = obj.contains_key("end") || obj.contains_key("end_condition");
    if !start_present && !end_present {
        return (
            400,
            json!({ "error": "provide 'start' and/or 'end' condition objects" }),
        );
    }
    let start = if start_present {
        let raw = obj
            .get("start")
            .or_else(|| obj.get("start_condition"))
            .unwrap_or(&Value::Null);
        match normalize_condition(raw, "start") {
            Ok(value) => Some(value),
            Err(message) => return (400, json!({ "error": message })),
        }
    } else {
        None
    };
    let end = if end_present {
        let raw = obj
            .get("end")
            .or_else(|| obj.get("end_condition"))
            .unwrap_or(&Value::Null);
        match normalize_condition(raw, "end") {
            Ok(value) => Some(value),
            Err(message) => return (400, json!({ "error": message })),
        }
    } else {
        None
    };
    let Some(program) = state.programs.get(id).cloned() else {
        return (404, json!({ "error": format!("program {id} not found") }));
    };
    let mut renditions = program.renditions.clone();
    let Some(rendition) = renditions.get_mut(ri) else {
        return (
            400,
            json!({ "error": format!("rendition index {ri} is out of range") }),
        );
    };
    let Some(rendition_obj) = rendition.as_object_mut() else {
        return (
            400,
            json!({ "error": format!("rendition {ri} is not a structured rendition object") }),
        );
    };
    let Some(segments) = rendition_obj
        .get_mut("segments")
        .and_then(Value::as_array_mut)
    else {
        return (
            400,
            json!({ "error": format!("rendition {ri} has no segments array") }),
        );
    };
    let segment_count = segments.len();
    let Some(segment) = segments.get_mut(si).and_then(Value::as_object_mut) else {
        return (
            400,
            json!({ "error": format!("segment index {si} is out of range for rendition {ri}") }),
        );
    };
    if let Some(value) = start {
        segment.insert("start_condition".into(), value);
    }
    if let Some(value) = end {
        segment.insert("end_condition".into(), value);
    }
    // Partial edits still leave both condition slots present with a manual
    // default for the side that was never configured (an explicit null stays null).
    segment
        .entry("start_condition".to_string())
        .or_insert_with(|| json!({"type": "manual", "value": "", "offset_ms": 0}));
    segment
        .entry("end_condition".to_string())
        .or_insert_with(|| json!({"type": "manual", "value": "", "offset_ms": 0}));
    let segment_value = segment.clone();
    let _ = segment_count;
    let patch = ProgramPatch {
        renditions: Some(renditions),
        ..Default::default()
    };
    match state.programs.update(id, patch) {
        Ok(program) => (
            200,
            json!({
                "ok": true,
                "program": program.to_json(),
                "rendition_index": ri,
                "segment_index": si,
                "segment": Value::Object(segment_value),
            }),
        ),
        Err(StoreError::NotFound(message)) => (404, json!({ "error": message })),
        Err(StoreError::Invalid(message)) => (400, json!({ "error": message })),
    }
}

/// Validate and normalize a rendition audio-track list.
pub(crate) fn normalize_audio_tracks(value: &Value) -> Result<Vec<Value>, String> {
    let items = value
        .as_array()
        .ok_or_else(|| "field 'audio_tracks' must be an array".to_string())?;
    if items.len() > 32 {
        return Err("at most 32 audio tracks are allowed".into());
    }
    let mut out = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let obj = item
            .as_object()
            .ok_or_else(|| format!("audio_tracks[{index}] must be a JSON object"))?;
        let name = match obj.get("name") {
            Some(Value::String(text)) => text.trim(),
            Some(_) => return Err(format!("audio_tracks[{index}].name must be a string")),
            None => return Err(format!("audio_tracks[{index}].name is required")),
        };
        if name.is_empty() {
            return Err(format!("audio_tracks[{index}].name must not be empty"));
        }
        if name.chars().count() > 120 {
            return Err(format!(
                "audio_tracks[{index}].name must be at most 120 characters"
            ));
        }
        let language = match obj.get("language") {
            None | Some(Value::Null) => String::new(),
            Some(Value::String(text)) => text.trim().to_ascii_lowercase(),
            Some(_) => return Err(format!("audio_tracks[{index}].language must be a string")),
        };
        if language.chars().count() > 35 {
            return Err(format!(
                "audio_tracks[{index}].language must be at most 35 characters"
            ));
        }
        let channels = match obj.get("channels") {
            None | Some(Value::Null) => 2,
            Some(raw) => raw
                .as_u64()
                .filter(|n| (1..=16).contains(n))
                .ok_or_else(|| {
                    format!("audio_tracks[{index}].channels must be an integer in 1..=16")
                })?,
        };
        let description = match obj.get("description") {
            None | Some(Value::Null) => String::new(),
            Some(Value::String(text)) => text.trim().to_string(),
            Some(_) => {
                return Err(format!(
                    "audio_tracks[{index}].description must be a string"
                ))
            }
        };
        if description.chars().count() > 200 {
            return Err(format!(
                "audio_tracks[{index}].description must be at most 200 characters"
            ));
        }
        let mut normalized = obj.clone();
        normalized.insert("name".into(), Value::String(name.to_string()));
        normalized.insert("language".into(), Value::String(language));
        normalized.insert("channels".into(), Value::from(channels));
        normalized.insert("description".into(), Value::String(description));
        out.push(Value::Object(normalized));
    }
    Ok(out)
}

fn set_rendition_audio_tracks(
    state: &mut AppState,
    id_text: &str,
    rendition_text: &str,
    body: &str,
) -> (u16, Value) {
    let id = match parse_program_id(id_text) {
        Ok(id) => id,
        Err(err) => return err,
    };
    let ri: usize = match rendition_text.parse() {
        Ok(value) => value,
        Err(_) => return (400, json!({ "error": "invalid rendition index" })),
    };
    let obj = match parse_body_object(body) {
        Ok(obj) => obj,
        Err(err) => return err,
    };
    let Some(raw_tracks) = obj.get("audio_tracks").or_else(|| obj.get("tracks")) else {
        return (400, json!({ "error": "field 'audio_tracks' is required" }));
    };
    let tracks = match normalize_audio_tracks(raw_tracks) {
        Ok(tracks) => tracks,
        Err(message) => return (400, json!({ "error": message })),
    };
    let Some(program) = state.programs.get(id).cloned() else {
        return (404, json!({ "error": format!("program {id} not found") }));
    };
    let mut renditions = program.renditions.clone();
    let Some(rendition) = renditions.get_mut(ri) else {
        return (
            400,
            json!({ "error": format!("rendition index {ri} is out of range") }),
        );
    };
    let Some(rendition_obj) = rendition.as_object_mut() else {
        return (
            400,
            json!({ "error": format!("rendition {ri} is not a structured rendition object") }),
        );
    };
    rendition_obj.insert("audio_tracks".into(), Value::Array(tracks));
    let rendition_value = rendition.clone();
    let patch = ProgramPatch {
        renditions: Some(renditions),
        ..Default::default()
    };
    match state.programs.update(id, patch) {
        Ok(program) => (
            200,
            json!({
                "ok": true,
                "program": program.to_json(),
                "rendition_index": ri,
                "rendition": rendition_value,
            }),
        ),
        Err(StoreError::NotFound(message)) => (404, json!({ "error": message })),
        Err(StoreError::Invalid(message)) => (400, json!({ "error": message })),
    }
}

/* ------------------------------------------------------------------------- */
/* Encoders                                                                  */
/* ------------------------------------------------------------------------- */

fn parse_encoder_id(id_text: &str) -> Result<u32, (u16, Value)> {
    id_text
        .parse::<u32>()
        .ok()
        .filter(|id| *id > 0)
        .ok_or_else(|| (400, json!({ "error": "invalid encoder id" })))
}

fn parse_stream_id(id_text: &str) -> Result<u32, (u16, Value)> {
    id_text
        .parse::<u32>()
        .ok()
        .filter(|id| *id > 0)
        .ok_or_else(|| (400, json!({ "error": "invalid stream id" })))
}

fn encoder_error(err: EncoderError) -> (u16, Value) {
    match err {
        EncoderError::NotFound(message) => (404, json!({ "error": message })),
        EncoderError::Invalid(message) => (400, json!({ "error": message })),
    }
}

fn presets_json() -> Value {
    Value::Array(
        encoders::presets()
            .iter()
            .map(encoders::EncoderStream::to_json)
            .collect(),
    )
}

fn encoders_json(state: &AppState) -> Value {
    let items: Vec<Value> = state
        .encoders
        .list()
        .iter()
        .map(encoders::Encoder::to_json)
        .collect();
    json!({ "encoders": items, "presets": presets_json() })
}

fn create_encoder(state: &mut AppState, body: &str) -> (u16, Value) {
    let obj = match parse_body_object(body) {
        Ok(obj) => obj,
        Err(err) => return err,
    };
    let name = match parse_required_string(&obj, "name") {
        Ok(name) => name,
        Err(err) => return err,
    };
    let kind = match optional_string_field(&obj, "encoder_type") {
        Ok(Some(value)) if !value.trim().is_empty() => value,
        Ok(_) => match obj.get("type").and_then(Value::as_str) {
            Some(text) if !text.trim().is_empty() => text.trim().to_string(),
            _ => "software".to_string(),
        },
        Err(message) => return (400, json!({ "error": message })),
    };
    match state.encoders.create(name, &kind) {
        Ok(id) => {
            let encoder = state.encoders.get(id).map(encoders::Encoder::to_json);
            (
                201,
                json!({ "ok": true, "id": id, "encoder": encoder.unwrap_or(Value::Null) }),
            )
        }
        Err(err) => encoder_error(err),
    }
}

fn get_encoder(state: &AppState, id_text: &str) -> (u16, Value) {
    let id = match parse_encoder_id(id_text) {
        Ok(id) => id,
        Err(err) => return err,
    };
    match state.encoders.get(id) {
        Some(encoder) => (200, json!({ "encoder": encoder.to_json() })),
        None => (404, json!({ "error": format!("encoder {id} not found") })),
    }
}

fn update_encoder(state: &mut AppState, id_text: &str, body: &str) -> (u16, Value) {
    let id = match parse_encoder_id(id_text) {
        Ok(id) => id,
        Err(err) => return err,
    };
    let obj = match parse_body_object(body) {
        Ok(obj) => obj,
        Err(err) => return err,
    };
    let name = match optional_string_field(&obj, "name") {
        Ok(value) => value,
        Err(message) => return (400, json!({ "error": message })),
    };
    let kind = match optional_string_field(&obj, "encoder_type") {
        Ok(value) => value,
        Err(message) => return (400, json!({ "error": message })),
    };
    match state
        .encoders
        .update(id, name.as_deref(), kind.as_deref())
    {
        Ok(encoder) => (200, json!({ "ok": true, "encoder": encoder.to_json() })),
        Err(err) => encoder_error(err),
    }
}

fn remove_encoder(state: &mut AppState, id_text: &str) -> (u16, Value) {
    let id = match parse_encoder_id(id_text) {
        Ok(id) => id,
        Err(err) => return err,
    };
    match state.encoders.remove(id) {
        Ok(removed) => (
            200,
            json!({ "ok": true, "id": id, "removed": removed.to_json() }),
        ),
        Err(err) => encoder_error(err),
    }
}

fn copy_encoder(state: &mut AppState, id_text: &str) -> (u16, Value) {
    let id = match parse_encoder_id(id_text) {
        Ok(id) => id,
        Err(err) => return err,
    };
    match state.encoders.copy(id) {
        Ok(new_id) => {
            let encoder = state.encoders.get(new_id).map(encoders::Encoder::to_json);
            (
                201,
                json!({ "ok": true, "id": new_id, "encoder": encoder.unwrap_or(Value::Null) }),
            )
        }
        Err(err) => encoder_error(err),
    }
}

fn encoder_stream_reply(state: &AppState, encoder_id: u32, stream: Value) -> Value {
    let encoder = state
        .encoders
        .get(encoder_id)
        .map(encoders::Encoder::to_json)
        .unwrap_or(Value::Null);
    let streams = state
        .encoders
        .get(encoder_id)
        .map(|encoder| {
            encoder
                .streams
                .iter()
                .map(encoders::EncoderStream::to_json)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    json!({ "ok": true, "stream": stream, "streams": streams, "encoder": encoder })
}

fn add_encoder_stream(state: &mut AppState, id_text: &str, body: &str) -> (u16, Value) {
    let id = match parse_encoder_id(id_text) {
        Ok(id) => id,
        Err(err) => return err,
    };
    if state.encoders.get(id).is_none() {
        return (404, json!({ "error": format!("encoder {id} not found") }));
    }
    let obj = match parse_body_object(body) {
        Ok(obj) => obj,
        Err(err) => return err,
    };
    if let Some(raw_preset) = obj.get("preset").filter(|value| !value.is_null()) {
        let preset_name = match raw_preset {
            Value::String(text) => text.trim().to_string(),
            _ => return (400, json!({ "error": "field 'preset' must be a string" })),
        };
        let lower = preset_name.to_ascii_lowercase();
        if preset_name == "*" || lower == "all" || lower == "all-presets" || lower == "all_presets" {
            let all = encoders::presets();
            let encoder = match state.encoders.get(id) {
                Some(encoder) => encoder,
                None => return (404, json!({ "error": format!("encoder {id} not found") })),
            };
            for preset in &all {
                if encoder.streams.iter().any(|stream| stream.name == preset.name) {
                    return (
                        400,
                        json!({
                            "error": format!(
                                "stream name '{}' is already used on this encoder",
                                preset.name
                            )
                        }),
                    );
                }
            }
            let mut added = Vec::new();
            let mut failure = None;
            for preset in all {
                match state.encoders.add_stream(id, preset) {
                    Ok(stream) => added.push(stream),
                    Err(err) => {
                        failure = Some(err);
                        break;
                    }
                }
            }
            if let Some(err) = failure {
                return encoder_error(err);
            }
            let added_json: Vec<Value> = added
                .iter()
                .map(encoders::EncoderStream::to_json)
                .collect();
            let encoder = state
                .encoders
                .get(id)
                .map(encoders::Encoder::to_json)
                .unwrap_or(Value::Null);
            return (
                201,
                json!({
                    "ok": true,
                    "added": added_json.len(),
                    "streams_added": added_json,
                    "encoder": encoder,
                }),
            );
        }
        let Some(mut preset) = encoders::preset_by_name(&preset_name) else {
            return (
                400,
                json!({ "error": format!("preset '{preset_name}' not found") }),
            );
        };
        preset.id = 0;
        match state.encoders.add_stream(id, preset) {
            Ok(stream) => {
                let stream_json = stream.to_json();
                (201, encoder_stream_reply(state, id, stream_json))
            }
            Err(err) => encoder_error(err),
        }
    } else {
        let stream = match encoders::EncoderStream::from_json(&Value::Object(obj)) {
            Ok(stream) => stream,
            Err(message) => return (400, json!({ "error": message })),
        };
        match state.encoders.add_stream(id, stream) {
            Ok(stream) => {
                let stream_json = stream.to_json();
                (201, encoder_stream_reply(state, id, stream_json))
            }
            Err(err) => encoder_error(err),
        }
    }
}

fn update_encoder_stream(
    state: &mut AppState,
    id_text: &str,
    stream_text: &str,
    body: &str,
) -> (u16, Value) {
    let id = match parse_encoder_id(id_text) {
        Ok(id) => id,
        Err(err) => return err,
    };
    let sid = match parse_stream_id(stream_text) {
        Ok(sid) => sid,
        Err(err) => return err,
    };
    let obj = match parse_body_object(body) {
        Ok(obj) => obj,
        Err(err) => return err,
    };
    let patch = match StreamPatch::from_obj(&obj) {
        Ok(patch) => patch,
        Err(message) => return (400, json!({ "error": message })),
    };
    match state.encoders.update_stream(id, sid, &patch) {
        Ok(stream) => {
            let stream_json = stream.to_json();
            (200, encoder_stream_reply(state, id, stream_json))
        }
        Err(err) => encoder_error(err),
    }
}

fn remove_encoder_stream(state: &mut AppState, id_text: &str, stream_text: &str) -> (u16, Value) {
    let id = match parse_encoder_id(id_text) {
        Ok(id) => id,
        Err(err) => return err,
    };
    let sid = match parse_stream_id(stream_text) {
        Ok(sid) => sid,
        Err(err) => return err,
    };
    match state.encoders.remove_stream(id, sid) {
        Ok(removed) => {
            let encoder = state
                .encoders
                .get(id)
                .map(encoders::Encoder::to_json)
                .unwrap_or(Value::Null);
            (
                200,
                json!({ "ok": true, "id": sid, "removed": removed.to_json(), "encoder": encoder }),
            )
        }
        Err(err) => encoder_error(err),
    }
}

fn copy_encoder_stream(state: &mut AppState, id_text: &str, stream_text: &str) -> (u16, Value) {
    let id = match parse_encoder_id(id_text) {
        Ok(id) => id,
        Err(err) => return err,
    };
    let sid = match parse_stream_id(stream_text) {
        Ok(sid) => sid,
        Err(err) => return err,
    };
    match state.encoders.copy_stream(id, sid) {
        Ok(stream) => {
            let stream_json = stream.to_json();
            (201, encoder_stream_reply(state, id, stream_json))
        }
        Err(err) => encoder_error(err),
    }
}

/* ------------------------------------------------------------------------- */
/* Assets                                                                    */
/* ------------------------------------------------------------------------- */

fn list_assets_route() -> (u16, Value) {
    match store::list_assets() {
        Ok(assets) => {
            let items: Vec<Value> = assets.iter().map(|asset| asset.to_json()).collect();
            (200, json!({ "assets": items }))
        }
        Err(message) => (500, json!({ "error": message })),
    }
}

fn upload_asset(body: &str) -> (u16, Value) {
    let obj = match parse_body_object(body) {
        Ok(obj) => obj,
        Err(err) => return err,
    };
    let name = match parse_required_string(&obj, "name") {
        Ok(name) => name,
        Err(err) => return err,
    };
    let content = match parse_required_string(&obj, "content_base64") {
        Ok(content) => content,
        Err(err) => return err,
    };
    let name = match store::validate_asset_name(name) {
        Ok(name) => name,
        Err(message) => return (400, json!({ "error": message })),
    };
    let bytes = match store::decode_base64(content) {
        Ok(bytes) => bytes,
        Err(message) => {
            return (
                400,
                json!({ "error": format!("invalid base64: {message}") }),
            )
        }
    };
    if bytes.len() > store::ASSET_MAX_BYTES {
        return (
            413,
            json!({
                "error": format!(
                    "asset exceeds the maximum decoded size of {} bytes",
                    store::ASSET_MAX_BYTES
                )
            }),
        );
    }
    match store::write_asset(&name, &bytes) {
        Ok(asset) => (201, json!({ "ok": true, "asset": asset.to_json() })),
        Err(message) => (500, json!({ "error": message })),
    }
}

fn delete_asset_route(name: &str) -> (u16, Value) {
    let name = match store::validate_asset_name(name) {
        Ok(name) => name,
        Err(message) => return (400, json!({ "error": message })),
    };
    match store::delete_asset(&name) {
        Ok(true) => (200, json!({ "ok": true, "name": name })),
        Ok(false) => (404, json!({ "error": format!("asset '{name}' not found") })),
        Err(message) => (500, json!({ "error": message })),
    }
}

/* ------------------------------------------------------------------------- */
/* Schedules                                                                 */
/* ------------------------------------------------------------------------- */

fn schedules_json(state: &AppState) -> Value {
    let schedules: Vec<Value> = state
        .schedules
        .iter()
        .map(|schedule| schedule.to_json())
        .collect();
    json!({ "schedules": schedules })
}

fn create_schedule(state: &mut AppState, body: &str) -> (u16, Value) {
    let obj = match parse_body_object(body) {
        Ok(obj) => obj,
        Err(err) => return err,
    };
    let channel_id = match obj.get("channel_id") {
        Some(value) => match store::parse_channel_id(value) {
            Ok(id) => id,
            Err(message) => return (400, json!({ "error": message })),
        },
        None => return (400, json!({ "error": "field 'channel_id' is required" })),
    };
    let start_ms = match obj.get("start_ms") {
        Some(value) => match store::parse_start_ms(value) {
            Ok(value) => value,
            Err(message) => return (400, json!({ "error": message })),
        },
        None => return (400, json!({ "error": "field 'start_ms' is required" })),
    };
    let note = match store::parse_note(&obj) {
        Ok(note) => note,
        Err(message) => return (400, json!({ "error": message })),
    };
    let mut schedule = ScheduledChannel::new(0, channel_id, start_ms, note);
    if let Err(message) = apply_schedule_fields(&mut schedule, &obj) {
        return (400, json!({ "error": message }));
    }
    if let Err(message) = schedule.validate_event() {
        return (400, json!({ "error": message }));
    }
    if state.channels.get(channel_id).is_none() {
        return (
            404,
            json!({ "error": format!("channel {channel_id} not found") }),
        );
    }
    let id = state.next_schedule_id;
    let next = match id.checked_add(1) {
        Some(next) => next,
        None => return (400, json!({ "error": "schedule id space is exhausted" })),
    };
    state.next_schedule_id = next;
    schedule.id = id;
    let value = schedule.to_json();
    state.schedules.push(schedule);
    (201, json!({ "ok": true, "id": id, "schedule": value }))
}

/// Apply the structured event fields present in `obj` to `schedule`.
/// Missing keys leave the existing value untouched (so the same helper serves
/// create defaults and partial `PUT` updates).
pub(crate) fn apply_schedule_fields(
    schedule: &mut ScheduledChannel,
    obj: &Map<String, Value>,
) -> Result<(), String> {
    if let Some(raw) = obj.get("recurrence") {
        schedule.recurrence = match raw {
            Value::Null => "once".to_string(),
            value => store::parse_recurrence_value(value)?,
        };
    }
    if let Some(raw) = obj.get("weekdays") {
        schedule.weekdays = match raw {
            Value::Null => Vec::new(),
            value => store::parse_weekdays_value(value)?,
        };
    }
    if let Some(raw) = obj.get("month_day") {
        schedule.month_day = match raw {
            Value::Null => None,
            value => Some(
                value
                    .as_u64()
                    .and_then(|n| u8::try_from(n).ok())
                    .filter(|day| (1..=31).contains(day))
                    .ok_or_else(|| "field 'month_day' must be an integer in 1..=31".to_string())?,
            ),
        };
    }
    if let Some(raw) = obj.get("tz_offset_minutes") {
        schedule.tz_offset_minutes = match raw {
            Value::Null => 0,
            other => {
                let parsed = other
                    .as_i64()
                    .and_then(|n| i32::try_from(n).ok())
                    .filter(|minutes| {
                        (-store::MAX_TZ_OFFSET_MINUTES..=store::MAX_TZ_OFFSET_MINUTES)
                            .contains(minutes)
                    });
                match parsed {
                    Some(minutes) => minutes,
                    None => {
                        return Err(format!(
                            "field 'tz_offset_minutes' must be an integer in -{}..={}",
                            store::MAX_TZ_OFFSET_MINUTES,
                            store::MAX_TZ_OFFSET_MINUTES
                        ))
                    }
                }
            }
        };
    }
    if let Some(raw) = obj.get("timezone") {
        schedule.timezone = match raw {
            Value::Null => None,
            Value::String(text) => {
                let trimmed = text.trim();
                if trimmed.is_empty() {
                    None
                } else {
                    Some(trimmed.to_string())
                }
            }
            _ => return Err("field 'timezone' must be a valid IANA timezone name or null".into()),
        };
    }
    if let Some(raw) = obj.get("monthly_mode") {
        schedule.monthly_mode = match raw {
            Value::Null => "anchor_day".to_string(),
            value => store::parse_monthly_mode_value(value)?,
        };
    }
    if let Some(raw) = obj.get("ordinal") {
        schedule.ordinal = match raw {
            Value::Null => None,
            value => Some(store::parse_ordinal_value(value)?),
        };
    }
    if schedule.monthly_mode == "nth_weekday" && schedule.ordinal.is_none() {
        schedule.ordinal = Some(1);
    }
    if schedule.recurrence == "monthly"
        && schedule.monthly_mode == "anchor_day"
        && schedule.month_day.is_none()
    {
        schedule.month_day = Some(store::local_day_of_month_zoned(
            schedule.start_ms,
            schedule.timezone.as_deref(),
            schedule.tz_offset_minutes,
        ));
    }
    if let Some(raw) = obj.get("end_ms") {
        schedule.end_ms = store::parse_optional_epoch(Some(raw), "end_ms")?;
    }
    if let Some(raw) = obj.get("range_start_ms") {
        schedule.range_start_ms = store::parse_optional_epoch(Some(raw), "range_start_ms")?;
    }
    if let Some(raw) = obj.get("range_end_ms") {
        schedule.range_end_ms = store::parse_optional_epoch(Some(raw), "range_end_ms")?;
    }
    if let Some(raw) = obj.get("time_start") {
        schedule.time_start = store::parse_optional_clock(Some(raw), "time_start")?;
    }
    if let Some(raw) = obj.get("time_end") {
        schedule.time_end = store::parse_optional_clock(Some(raw), "time_end")?;
    }
    if let Some(raw) = obj.get("title") {
        schedule.title = store::parse_optional_title(Some(raw))?;
    }
    Ok(())
}

/// `PUT /api/schedules/{id}`: partial update of a scheduled channel event.
fn update_schedule(state: &mut AppState, id_text: &str, body: &str) -> (u16, Value) {
    let id: u32 = match id_text.parse() {
        Ok(id) if id > 0 => id,
        _ => return (400, json!({ "error": "invalid schedule id" })),
    };
    let obj = match parse_body_object(body) {
        Ok(obj) => obj,
        Err(err) => return err,
    };
    let Some(pos) = state.schedules.iter().position(|item| item.id == id) else {
        return (404, json!({ "error": format!("schedule {id} not found") }));
    };
    let mut candidate = state.schedules[pos].clone();
    let previous_start = candidate.start_ms;
    if let Some(raw) = obj.get("channel_id") {
        match store::parse_channel_id(raw) {
            Ok(channel_id) => {
                if state.channels.get(channel_id).is_none() {
                    return (404, json!({ "error": format!("channel {channel_id} not found") }));
                }
                candidate.channel_id = channel_id;
            }
            Err(message) => return (400, json!({ "error": message })),
        }
    }
    if let Some(raw) = obj.get("start_ms") {
        match store::parse_start_ms(raw) {
            Ok(start_ms) => {
                if start_ms != candidate.start_ms {
                    candidate.start_ms = start_ms;
                    candidate.month_day = None;
                }
            }
            Err(message) => return (400, json!({ "error": message })),
        }
    }
    if obj.contains_key("note") {
        match store::parse_note(&obj) {
            Ok(note) => candidate.note = note,
            Err(message) => return (400, json!({ "error": message })),
        }
    }
    if obj.contains_key("timezone") && !obj.contains_key("month_day") {
        let next_timezone = match obj.get("timezone") {
            Some(Value::Null) => None,
            Some(Value::String(text)) if text.trim().is_empty() => None,
            Some(Value::String(text)) => Some(text.trim().to_string()),
            _ => None,
        };
        if next_timezone != candidate.timezone {
            // Keep the legacy anchor day derived from the new local zone.
            candidate.month_day = None;
        }
    }
    if let Err(message) = apply_schedule_fields(&mut candidate, &obj) {
        return (400, json!({ "error": message }));
    }
    if let Err(message) = candidate.validate_event() {
        return (400, json!({ "error": message }));
    }
    if obj.contains_key("fired") {
        match obj.get("fired") {
            Some(Value::Bool(flag)) => candidate.fired = *flag,
            _ => return (400, json!({ "error": "field 'fired' must be a boolean" })),
        }
    } else if candidate.start_ms != previous_start {
        candidate.fired = false;
    }
    state.schedules[pos] = candidate.clone();
    (200, json!({ "ok": true, "id": id, "schedule": candidate.to_json() }))
}

/// `POST /api/schedules/tick`: run the schedule executor at `now_ms` (defaults
/// to the current wall clock when the body is empty or omits `now_ms`). Returns
/// the ids of channels started by this tick.
fn tick_schedules_route(state: &mut AppState, body: &str) -> (u16, Value) {
    if body.trim().is_empty() {
        let now_ms = now_epoch_ms();
        let started = state.tick_schedules(now_ms);
        return (
            200,
            json!({ "ok": true, "now_ms": now_ms, "started": started }),
        );
    }
    let obj = match parse_body_object(body) {
        Ok(obj) => obj,
        Err(err) => return err,
    };
    let now_ms = match obj.get("now_ms") {
        None | Some(Value::Null) => now_epoch_ms(),
        Some(value) => {
            let parsed = store::parse_start_ms(value).ok().or_else(|| {
                value
                    .as_str()
                    .map(str::trim)
                    .and_then(|text| text.parse::<u64>().ok())
            });
            match parsed {
                Some(now_ms) => now_ms,
                None => {
                    return (
                        400,
                        json!({ "error": "field 'now_ms' must be a non-negative integer" }),
                    )
                }
            }
        }
    };
    let started = state.tick_schedules(now_ms);
    (200, json!({ "ok": true, "now_ms": now_ms, "started": started }))
}

fn remove_schedule(state: &mut AppState, id_text: &str) -> (u16, Value) {
    let id: u32 = match id_text.parse() {
        Ok(id) => id,
        Err(_) => return (400, json!({ "error": "invalid schedule id" })),
    };
    match state.schedules.iter().position(|item| item.id == id) {
        Some(pos) => {
            let removed = state.schedules.remove(pos);
            (
                200,
                json!({ "ok": true, "id": id, "removed": removed.to_json() }),
            )
        }
        None => (404, json!({ "error": format!("schedule {id} not found") })),
    }
}

/* ------------------------------------------------------------------------- */
/* Settings / outputs / config import                                        */
/* ------------------------------------------------------------------------- */

fn update_settings(state: &mut AppState, body: &str) -> (u16, Value) {
    let obj = match parse_body_object(body) {
        Ok(obj) => obj,
        Err(err) => return err,
    };
    let patch = if let Some(settings) = obj.get("settings") {
        if !settings.is_object() {
            return (
                400,
                json!({ "error": "field 'settings' must be a JSON object" }),
            );
        }
        settings.clone()
    } else {
        Value::Object(obj)
    };
    match store::merge_settings(&state.settings, &patch) {
        Ok(merged) => {
            state.settings = merged.clone();
            (200, json!({ "ok": true, "settings": merged }))
        }
        Err(message) => (400, json!({ "error": message })),
    }
}

fn update_outputs(state: &mut AppState, body: &str) -> (u16, Value) {
    let obj = match parse_body_object(body) {
        Ok(obj) => obj,
        Err(err) => return err,
    };
    let target = match obj.get("outputs") {
        Some(Value::Object(_)) => obj.get("outputs").cloned().unwrap_or(Value::Null),
        Some(_) => {
            return (
                400,
                json!({ "error": "field 'outputs' must be a JSON object" }),
            )
        }
        None => Value::Object(obj),
    };
    let mut config = match S3OutputConfig::from_json(&target) {
        Ok(config) => config,
        Err(err) => return (400, json!({ "error": err.to_string() })),
    };
    // Clients that predate the configurable `region` field (including the
    // embedded GUI) omit it; keep the currently configured region instead of
    // silently resetting it to the default.
    if target.as_object().is_some_and(|obj| !obj.contains_key("region")) {
        config.region = state.outputs.region.clone();
    }
    if let Err(err) = config.validate() {
        return (400, json!({ "error": err.to_string() }));
    }
    state.outputs = config;
    (
        200,
        json!({ "ok": true, "outputs": state.outputs.to_json() }),
    )
}

/* ------------------------------------------------------------------------- */
/* Packages                                                                  */
/* ------------------------------------------------------------------------- */

fn packages_json(state: &AppState) -> Value {
    let packages: Vec<Value> = state
        .packages
        .list()
        .iter()
        .map(|package| package.to_json())
        .collect();
    json!({ "packages": packages })
}

fn create_package(state: &mut AppState, body: &str) -> (u16, Value) {
    let obj = match parse_body_object(body) {
        Ok(obj) => obj,
        Err(err) => return err,
    };
    let (name, package_type, channel_id, config) =
        match packages::package_from_obj_fields(&obj) {
            Ok(parsed) => parsed,
            Err(message) => return (400, json!({ "error": message })),
        };
    match state
        .packages
        .create(&name, package_type, channel_id, config)
    {
        Ok(id) => {
            let package = state
                .packages
                .get(id)
                .map(|package| package.to_json())
                .unwrap_or(Value::Null);
            (201, json!({ "ok": true, "id": id, "package": package }))
        }
        Err(PackageError::InvalidInput(message)) => (400, json!({ "error": message })),
        Err(err) => (400, json!({ "error": err.to_string() })),
    }
}

fn parse_package_id(id_text: &str) -> Result<u32, (u16, Value)> {
    id_text
        .parse::<u32>()
        .ok()
        .filter(|id| *id > 0)
        .ok_or_else(|| (400, json!({ "error": "invalid package id" })))
}

fn get_package(state: &AppState, id_text: &str) -> (u16, Value) {
    let id = match parse_package_id(id_text) {
        Ok(id) => id,
        Err(err) => return err,
    };
    match state.packages.get(id) {
        Some(package) => (200, json!({ "package": package.to_json() })),
        None => (404, json!({ "error": format!("package {id} not found") })),
    }
}

fn update_package(state: &mut AppState, id_text: &str, body: &str) -> (u16, Value) {
    let id = match parse_package_id(id_text) {
        Ok(id) => id,
        Err(err) => return err,
    };
    let obj = match parse_body_object(body) {
        Ok(obj) => obj,
        Err(err) => return err,
    };
    let mut update = PackageUpdate::default();
    match optional_string_field(&obj, "name") {
        Ok(value) => update.name = value,
        Err(message) => return (400, json!({ "error": message })),
    }
    if let Some(type_value) = obj.get("package_type").or_else(|| obj.get("type")) {
        match type_value.as_str().and_then(PackageType::parse) {
            Some(parsed) => update.package_type = Some(parsed),
            None => {
                return (
                    400,
                    json!({ "error": "field 'package_type' must be one of hls, dash, rtmp, mp4, youtubelive, facebooklive, transportstream, cmaf, periscope, rtmpazure, mp3" }),
                )
            }
        }
    }
    if obj.contains_key("channel_id") {
        match packages::parse_channel_id_value(obj.get("channel_id")) {
            Ok(value) => update.channel_id = Some(value),
            Err(message) => return (400, json!({ "error": message })),
        }
    }
    if obj.contains_key("config") {
        match packages::parse_config_value(obj.get("config")) {
            Ok(value) => update.config = Some(value),
            Err(message) => return (400, json!({ "error": message })),
        }
    }

    match state.packages.update(id, update) {
        Ok(()) => match state.packages.get(id) {
            Some(package) => (200, json!({ "ok": true, "package": package.to_json() })),
            None => (
                500,
                json!({ "error": "package state unavailable after update" }),
            ),
        },
        Err(PackageError::NotFound(missing)) => (
            404,
            json!({ "error": format!("package {missing} not found") }),
        ),
        Err(PackageError::InvalidInput(message)) => (400, json!({ "error": message })),
    }
}

fn remove_package(state: &mut AppState, id_text: &str) -> (u16, Value) {
    let id = match parse_package_id(id_text) {
        Ok(id) => id,
        Err(err) => return err,
    };
    match state.packages.remove(id) {
        Ok(removed) => (
            200,
            json!({ "ok": true, "id": id, "removed": removed.to_json() }),
        ),
        Err(PackageError::NotFound(missing)) => (
            404,
            json!({ "error": format!("package {missing} not found") }),
        ),
        Err(PackageError::InvalidInput(message)) => (400, json!({ "error": message })),
    }
}

fn parse_variant_id(variant_text: &str) -> Result<u32, (u16, Value)> {
    variant_text
        .parse::<u32>()
        .ok()
        .filter(|id| *id > 0)
        .ok_or_else(|| (400, json!({ "error": "invalid variant id" })))
}

fn variant_error(err: PackageError) -> (u16, Value) {
    match err {
        PackageError::NotFound(missing) => (
            404,
            json!({ "error": format!("package {missing} not found") }),
        ),
        PackageError::InvalidInput(message) => (400, json!({ "error": message })),
    }
}

fn list_package_variants(state: &AppState, id_text: &str) -> (u16, Value) {
    let id = match parse_package_id(id_text) {
        Ok(id) => id,
        Err(err) => return err,
    };
    match state.packages.get(id) {
        Some(package) => (
            200,
            json!({
                "package_id": id,
                "variants": package.variants.iter().map(packages::PackageVariant::to_json).collect::<Vec<_>>(),
            }),
        ),
        None => (404, json!({ "error": format!("package {id} not found") })),
    }
}

fn add_package_variant(state: &mut AppState, id_text: &str, body: &str) -> (u16, Value) {
    let id = match parse_package_id(id_text) {
        Ok(id) => id,
        Err(err) => return err,
    };
    let obj = match parse_body_object(body) {
        Ok(obj) => obj,
        Err(err) => return err,
    };
    let name = match parse_required_string(&obj, "name") {
        Ok(name) => name,
        Err(err) => return err,
    };
    let field = |key: &str| -> Result<String, (u16, Value)> {
        optional_string_field(&obj, key)
            .map(|value| value.unwrap_or_default())
            .map_err(|message| (400, json!({ "error": message })))
    };
    let rendition = match field("rendition") { Ok(v) => v, Err(e) => return e };
    let video_stream = match field("video_stream") { Ok(v) => v, Err(e) => return e };
    let audio_stream = match field("audio_stream") { Ok(v) => v, Err(e) => return e };
    let config = match packages::parse_config_value(obj.get("config")) {
        Ok(value) => value,
        Err(message) => return (400, json!({ "error": message })),
    };
    match state
        .packages
        .add_variant(id, name, &rendition, &video_stream, &audio_stream, config)
    {
        Ok(variant) => {
            let package = state.packages.get(id).map(packages::Package::to_json);
            (
                201,
                json!({ "ok": true, "variant": variant.to_json(), "package": package.unwrap_or(Value::Null) }),
            )
        }
        Err(err) => variant_error(err),
    }
}

fn update_package_variant(
    state: &mut AppState,
    id_text: &str,
    variant_text: &str,
    body: &str,
) -> (u16, Value) {
    let id = match parse_package_id(id_text) {
        Ok(id) => id,
        Err(err) => return err,
    };
    let vid = match parse_variant_id(variant_text) {
        Ok(vid) => vid,
        Err(err) => return err,
    };
    let obj = match parse_body_object(body) {
        Ok(obj) => obj,
        Err(err) => return err,
    };
    let mut update = packages::VariantUpdate::default();
    match optional_string_field(&obj, "name") {
        Ok(value) => update.name = value,
        Err(message) => return (400, json!({ "error": message })),
    }
    match optional_string_field(&obj, "rendition") {
        Ok(value) => update.rendition = value,
        Err(message) => return (400, json!({ "error": message })),
    }
    match optional_string_field(&obj, "video_stream") {
        Ok(value) => update.video_stream = value,
        Err(message) => return (400, json!({ "error": message })),
    }
    match optional_string_field(&obj, "audio_stream") {
        Ok(value) => update.audio_stream = value,
        Err(message) => return (400, json!({ "error": message })),
    }
    if obj.contains_key("config") {
        match packages::parse_config_value(obj.get("config")) {
            Ok(value) => update.config = Some(value),
            Err(message) => return (400, json!({ "error": message })),
        }
    }
    match state.packages.update_variant(id, vid, update) {
        Ok(variant) => {
            let package = state.packages.get(id).map(packages::Package::to_json);
            (
                200,
                json!({ "ok": true, "variant": variant.to_json(), "package": package.unwrap_or(Value::Null) }),
            )
        }
        Err(err) => variant_error(err),
    }
}

fn remove_package_variant(state: &mut AppState, id_text: &str, variant_text: &str) -> (u16, Value) {
    let id = match parse_package_id(id_text) {
        Ok(id) => id,
        Err(err) => return err,
    };
    let vid = match parse_variant_id(variant_text) {
        Ok(vid) => vid,
        Err(err) => return err,
    };
    match state.packages.remove_variant(id, vid) {
        Ok(removed) => {
            let package = state.packages.get(id).map(packages::Package::to_json);
            (
                200,
                json!({
                    "ok": true,
                    "id": vid,
                    "removed": removed.to_json(),
                    "package": package.unwrap_or(Value::Null),
                }),
            )
        }
        Err(err) => variant_error(err),
    }
}

fn copy_package_variant(state: &mut AppState, id_text: &str, variant_text: &str) -> (u16, Value) {
    let id = match parse_package_id(id_text) {
        Ok(id) => id,
        Err(err) => return err,
    };
    let vid = match parse_variant_id(variant_text) {
        Ok(vid) => vid,
        Err(err) => return err,
    };
    match state.packages.copy_variant(id, vid) {
        Ok(variant) => {
            let package = state.packages.get(id).map(packages::Package::to_json);
            (
                201,
                json!({ "ok": true, "variant": variant.to_json(), "package": package.unwrap_or(Value::Null) }),
            )
        }
        Err(err) => variant_error(err),
    }
}

fn copy_package(state: &mut AppState, id_text: &str) -> (u16, Value) {
    let id = match parse_package_id(id_text) {
        Ok(id) => id,
        Err(err) => return err,
    };
    match state.packages.copy_package(id) {
        Ok(new_id) => {
            let package = state.packages.get(new_id).map(packages::Package::to_json);
            (
                201,
                json!({ "ok": true, "id": new_id, "package": package.unwrap_or(Value::Null) }),
            )
        }
        Err(err) => variant_error(err),
    }
}

/// A safe single-segment file name inside a materialized package directory.
pub fn is_safe_package_file(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && name != "."
        && name != ".."
        && !name.starts_with('.')
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' || ch == '.')
}

/// Recursively collect materialized files under `<packages dir>/<id>/`,
/// including per-variant outputs below `variants/<variant id>/`. Returns the
/// package directory and `[{name (relative, '/'-separated), size}]` sorted by
/// name.
fn package_files_on_disk(id: u32) -> (String, Vec<Value>) {
    fn walk(root: &Path, dir: &Path, depth: usize, out: &mut Vec<(String, u64)>) {
        if depth > 3 {
            return;
        }
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            if !is_safe_package_file(&name) {
                continue;
            }
            let Ok(relative) = path.strip_prefix(root) else {
                continue;
            };
            let rel_text = relative.to_string_lossy().replace('\\', "/");
            if path.is_dir() {
                walk(root, &path, depth + 1, out);
            } else if path.is_file() {
                let size = entry.metadata().map(|meta| meta.len()).unwrap_or(0);
                out.push((rel_text, size));
            }
        }
    }
    let dir = packages::packages_dir().join(id.to_string());
    let mut names: Vec<(String, u64)> = Vec::new();
    walk(&dir, &dir, 0, &mut names);
    names.sort();
    let files: Vec<Value> = names
        .iter()
        .map(|(name, size)| json!({ "name": name, "size": size }))
        .collect();
    (dir.to_string_lossy().replace('\\', "/"), files)
}

fn package_file_entry<'a>(files: &'a [Value], name: &str) -> Option<&'a Value> {
    files
        .iter()
        .find(|file| file.get("name").and_then(Value::as_str) == Some(name))
}

/// Ordered manifest/file names for one package target, used for status
/// selection and artifact URL candidates. File packages use the real output
/// produced by ffmpeg (`<stem>.ts`, `<stem>.mp3`, `<stem>.mp4`) with the
/// `descriptor.json` placeholder as fallback; CMAF prefers its HLS fMP4
/// playlist and also recognizes its DASH manifest.
fn package_manifest_candidates(
    package_type: packages::PackageType,
    stem: &str,
) -> Vec<String> {
    match package_type {
        packages::PackageType::Hls => vec!["index.m3u8".into()],
        packages::PackageType::Dash => vec!["manifest.mpd".into()],
        packages::PackageType::Cmaf => vec![
            "index.m3u8".into(),
            "manifest.mpd".into(),
            "descriptor.json".into(),
        ],
        packages::PackageType::Mp4 => vec![format!("{stem}.mp4"), "descriptor.json".into()],
        packages::PackageType::TransportStream => {
            vec![format!("{stem}.ts"), "descriptor.json".into()]
        }
        packages::PackageType::Mp3 => vec![format!("{stem}.mp3"), "descriptor.json".into()],
        _ => vec!["descriptor.json".into()],
    }
}

/// Choose the manifest among `candidates` that exists below `prefix` (empty
/// prefix for the package root), falling back to the first candidate so an
/// unmaterialized package still reports its expected manifest name.
fn select_package_manifest(
    files: &[Value],
    candidates: &[String],
    prefix: &str,
) -> (String, Option<Value>) {
    let found = candidates.iter().find_map(|name| {
        let rel = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}/{name}")
        };
        package_file_entry(files, &rel).map(|entry| (name.clone(), entry.clone()))
    });
    match found {
        Some((name, entry)) => (name, Some(entry)),
        None => (
            candidates
                .first()
                .cloned()
                .unwrap_or_else(|| "descriptor.json".to_string()),
            None,
        ),
    }
}

/// Status (files + URLs) of one package variant below `variants/<vid>/`.
fn package_variant_status(
    package: &packages::Package,
    variant: &packages::PackageVariant,
    directory: &str,
    files: &[Value],
) -> Value {
    let base = format!("variants/{}", variant.id);
    let stem = packages::safe_output_stem(&variant.name);
    let manifest_candidates = package_manifest_candidates(package.package_type, &stem);
    let (manifest_name, manifest) = select_package_manifest(files, &manifest_candidates, &base);
    let materialized = manifest
        .as_ref()
        .and_then(|entry| entry.get("size"))
        .and_then(Value::as_u64)
        .is_some_and(|size| size > 0);
    let prefix = format!("{base}/");
    let variant_files: Vec<Value> = files
        .iter()
        .filter_map(|file| {
            let name = file.get("name").and_then(Value::as_str)?;
            let stripped = name.strip_prefix(&prefix)?;
            Some(json!({ "name": stripped, "size": file.get("size").cloned().unwrap_or(json!(0)) }))
        })
        .collect();
    let mut candidates = manifest_candidates;
    if let Some(mp4) = variant_files.iter().find_map(|file| {
        let name = file.get("name").and_then(Value::as_str)?;
        if name.ends_with(".mp4") {
            Some(name.to_string())
        } else {
            None
        }
    }) {
        if !candidates.contains(&mp4) {
            candidates.push(mp4);
        }
    }
    if !candidates.iter().any(|name| name == "descriptor.json") {
        candidates.push("descriptor.json".into());
    }
    let stream_url = candidates.into_iter().find_map(|name| {
        let rel = format!("{base}/{name}");
        package_file_entry(files, &rel).map(|_| format!("/packages/{}/{base}/{name}", package.id))
    });
    let preview_page = match (&package.package_type, &stream_url) {
        (packages::PackageType::Hls, Some(url)) => {
            Some(format!("/preview/hls.html?stream={url}"))
        }
        (packages::PackageType::Cmaf, Some(url)) => Some(if url.ends_with(".mpd") {
            format!("/preview/dash.html?stream={url}")
        } else {
            format!("/preview/hls.html?stream={url}")
        }),
        (packages::PackageType::Dash, Some(url)) => {
            Some(format!("/preview/dash.html?stream={url}"))
        }
        _ => None,
    };
    json!({
        "id": variant.id,
        "name": variant.name,
        "rendition": variant.rendition,
        "video_stream": variant.video_stream,
        "audio_stream": variant.audio_stream,
        "config": variant.config,
        "directory": format!("{directory}/{base}"),
        "materialized": materialized,
        "manifest": manifest_name,
        "manifest_file": manifest,
        "files": variant_files,
        "stream_url": stream_url,
        "preview_page": preview_page,
    })
}

pub(crate) fn package_status_json(package: &packages::Package) -> Value {
    let (directory, files) = package_files_on_disk(package.id);
    let stem = packages::safe_output_stem(&package.name);
    let manifest_candidates = package_manifest_candidates(package.package_type, &stem);
    let (manifest_name, manifest) = select_package_manifest(&files, &manifest_candidates, "");
    let materialized = manifest
        .as_ref()
        .and_then(|entry| entry.get("size"))
        .and_then(Value::as_u64)
        .is_some_and(|size| size > 0);
    // Stream/file URL candidates in preference order.
    let mut candidates = manifest_candidates;
    if let Some(mp4) = files.iter().find_map(|file| {
        let name = file.get("name").and_then(Value::as_str)?;
        if name.ends_with(".mp4") {
            Some(name.to_string())
        } else {
            None
        }
    }) {
        if !candidates.contains(&mp4) {
            candidates.push(mp4);
        }
    }
    if !candidates.iter().any(|name| name == "descriptor.json") {
        candidates.push("descriptor.json".into());
    }
    let stream_url = candidates.into_iter().find_map(|name| {
        package_file_entry(&files, &name)
            .map(|_| format!("/packages/{}/{}", package.id, name))
    });
    let preview_page = match package.package_type {
        packages::PackageType::Hls => Some(format!(
            "/preview/hls.html?stream=/packages/{}/index.m3u8",
            package.id
        )),
        packages::PackageType::Cmaf => Some(if manifest_name == "manifest.mpd" {
            format!(
                "/preview/dash.html?stream=/packages/{}/manifest.mpd",
                package.id
            )
        } else {
            format!(
                "/preview/hls.html?stream=/packages/{}/index.m3u8",
                package.id
            )
        }),
        packages::PackageType::Dash => Some(format!(
            "/preview/dash.html?stream=/packages/{}/manifest.mpd",
            package.id
        )),
        _ => None,
    };
    let variants: Vec<Value> = package
        .variants
        .iter()
        .map(|variant| package_variant_status(package, variant, &directory, &files))
        .collect();
    let master_present = package_file_entry(&files, "master.m3u8").is_some();
    let master_url = if master_present {
        Some(format!("/packages/{}/master.m3u8", package.id))
    } else {
        None
    };
    let master_preview = master_url
        .as_ref()
        .map(|url| format!("/preview/hls.html?stream={url}"));
    json!({
        "id": package.id,
        "package_type": package.package_type.as_str(),
        "directory": directory,
        "materialized": materialized,
        "manifest": manifest_name,
        "manifest_file": manifest,
        "files": files,
        "stream_url": stream_url,
        "preview_page": preview_page,
        "hls_preview": format!("/preview/hls.html?stream=/packages/{}/index.m3u8", package.id),
        "dash_preview": format!("/preview/dash.html?stream=/packages/{}/manifest.mpd", package.id),
        "master_url": master_url,
        "master_preview": master_preview,
        "variants": variants,
    })
}

fn package_materialize_status(state: &AppState, id_text: &str) -> (u16, Value) {
    let id = match parse_package_id(id_text) {
        Ok(id) => id,
        Err(err) => return err,
    };
    match state.packages.get(id) {
        Some(package) => (200, package_status_json(package)),
        None => (404, json!({ "error": format!("package {id} not found") })),
    }
}

fn package_preview(state: &AppState, id_text: &str) -> (u16, Value) {
    let id = match parse_package_id(id_text) {
        Ok(id) => id,
        Err(err) => return err,
    };
    let Some(package) = state.packages.get(id) else {
        return (404, json!({ "error": format!("package {id} not found") }));
    };
    let mut status = package_status_json(package);
    if let Some(obj) = status.as_object_mut() {
        obj.insert("package".into(), package.to_json());
    }
    (200, status)
}

/// Resolve `GET /packages/{id}/<relative path>` (for example `index.m3u8`,
/// `master.m3u8` or `variants/1/index.m3u8`) to bytes + content type for a
/// materialized file. Every path segment must be an allow-listed file name
/// (no `.`, `..`, hidden names or separators inside a segment); returns `None`
/// for anything else.
fn read_package_file(id_text: &str, relative: &str) -> Option<(String, Vec<u8>)> {
    let id: u32 = id_text.parse().ok().filter(|id| *id > 0)?;
    let segments: Vec<&str> = relative.split('/').collect();
    if segments.is_empty() || segments.len() > 3 {
        return None;
    }
    if !segments.iter().all(|segment| is_safe_package_file(segment)) {
        return None;
    }
    let mut path = packages::packages_dir().join(id.to_string());
    for segment in &segments {
        path.push(segment);
    }
    if !path.is_file() {
        return None;
    }
    let bytes = fs::read(&path).ok()?;
    let name = *segments.last()?;
    let content_type = if name.ends_with(".m3u8") {
        "application/vnd.apple.mpegurl"
    } else if name.ends_with(".mpd") {
        "application/dash+xml"
    } else if name.ends_with(".ts") {
        "video/mp2t"
    } else if name.ends_with(".mp4") {
        "video/mp4"
    } else if name.ends_with(".m4s") {
        "video/iso.segment"
    } else if name.ends_with(".mp3") {
        "audio/mpeg"
    } else if name.ends_with(".json") {
        "application/json; charset=utf-8"
    } else {
        "application/octet-stream"
    };
    Some((content_type.to_string(), bytes))
}

fn segment_hls_route(body: &str) -> (u16, Value) {
    let obj = match parse_body_object(body) {
        Ok(o) => o,
        Err(e) => return e,
    };
    let Some(input) = obj.get("input").and_then(Value::as_str).filter(|s| !s.trim().is_empty()) else {
        return (400, json!({ "error": "input is required" }));
    };
    let Some(out_dir) = obj.get("out_dir").and_then(Value::as_str).filter(|s| !s.trim().is_empty()) else {
        return (400, json!({ "error": "out_dir is required" }));
    };
    let segment_secs = obj.get("segment_secs").and_then(Value::as_f64).unwrap_or(2.0);
    let duration_secs = obj.get("duration_secs").and_then(Value::as_f64);
    let copy = obj.get("copy").and_then(Value::as_bool).unwrap_or(true);
    match crate::live_segmenter::segment_hls(input, std::path::Path::new(out_dir), segment_secs, duration_secs, copy) {
        Ok(report) => (200, report),
        Err(e) => (400, json!({ "error": e })),
    }
}

/* ------------------------------------------------------------------------- */
/* Preview fMP4 wiring (init replay + polling subscribers)                   */
/* ------------------------------------------------------------------------- */

fn decode_hex_bytes(text: &str) -> Result<Vec<u8>, String> {
    let clean: String = text
        .trim()
        .strip_prefix("0x")
        .or_else(|| text.trim().strip_prefix("0X"))
        .unwrap_or(text.trim())
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    if clean.len() % 2 != 0 {
        return Err("hex input must have an even number of digits".into());
    }
    let mut out = Vec::with_capacity(clean.len() / 2);
    let bytes = clean.as_bytes();
    for pair in bytes.chunks(2) {
        let hi = (pair[0] as char).to_digit(16).ok_or("invalid hex character")?;
        let lo = (pair[1] as char).to_digit(16).ok_or("invalid hex character")?;
        out.push(((hi << 4) | lo) as u8);
    }
    Ok(out)
}

fn decode_hex_16(text: &str, field: &str) -> Result<[u8; 16], String> {
    let bytes = decode_hex_bytes(text).map_err(|err| format!("field '{field}': {err}"))?;
    if bytes.len() != 16 {
        return Err(format!("field '{field}' must be 32 hex characters (16 bytes)"));
    }
    let mut out = [0u8; 16];
    out.copy_from_slice(&bytes);
    Ok(out)
}

/// `POST /api/preview/replay`
///
/// Body: `{"path": "<fmp4 file>"}` or `{"data_base64": "..."}` or
/// `{"data_hex": "..."}`; optional `"duration": <u32>` (patched into the
/// `moov` box at offset 32), optional `"identifier"`/`"context"` (32 hex chars
/// each) to also frame the replayed init bytes as
/// `identifier(16) || context(16) || payload`.
fn preview_replay_route(body: &str) -> (u16, Value) {
    let obj = match parse_body_object(body) {
        Ok(o) => o,
        Err(e) => return e,
    };
    let stream: Vec<u8> = if let Some(path) = obj.get("path").and_then(Value::as_str) {
        if path.trim().is_empty() {
            return (400, json!({ "error": "path must not be empty" }));
        }
        match fs::read(path) {
            Ok(bytes) => bytes,
            Err(err) => return (400, json!({ "error": format!("cannot read {path}: {err}") })),
        }
    } else if let Some(b64) = obj.get("data_base64").and_then(Value::as_str) {
        match crate::cred_store::base64_decode(b64) {
            Ok(bytes) => bytes,
            Err(err) => return (400, json!({ "error": format!("invalid data_base64: {err}") })),
        }
    } else if let Some(hex) = obj.get("data_hex").and_then(Value::as_str) {
        match decode_hex_bytes(hex) {
            Ok(bytes) => bytes,
            Err(err) => return (400, json!({ "error": format!("invalid data_hex: {err}") })),
        }
    } else {
        return (
            400,
            json!({ "error": "one of path, data_base64 or data_hex is required" }),
        );
    };
    let duration = match obj.get("duration") {
        None | Some(Value::Null) => 0u32,
        Some(Value::Number(number)) => match number.as_u64().and_then(|v| u32::try_from(v).ok()) {
            Some(value) => value,
            None => return (400, json!({ "error": "field 'duration' must be an unsigned 32-bit integer" })),
        },
        Some(_) => return (400, json!({ "error": "field 'duration' must be an unsigned 32-bit integer" })),
    };
    let Some(init) = preview::replay_init(&stream, duration) else {
        return (
            400,
            json!({ "error": "input has no extractable ftyp+moov init segment (or is too short to patch duration at offset 32)" }),
        );
    };
    let mut response = json!({
        "ok": true,
        "duration": duration,
        "length": init.len(),
        "patched_offset": preview::MOOV_DURATION_OFFSET,
        "init_base64": crate::cred_store::base64_encode(&init),
        "init_hex": crate::sigv4::hex_encode(&init),
        "has_ftyp": init.windows(4).any(|w| w == b"ftyp"),
        "has_moov": init.windows(4).any(|w| w == b"moov"),
    });
    match (
        obj.get("identifier").and_then(Value::as_str),
        obj.get("context").and_then(Value::as_str),
    ) {
        (None, None) => {}
        (Some(id), Some(ctx)) => {
            let id = match decode_hex_16(id, "identifier") {
                Ok(v) => v,
                Err(err) => return (400, json!({ "error": err })),
            };
            let ctx = match decode_hex_16(ctx, "context") {
                Ok(v) => v,
                Err(err) => return (400, json!({ "error": err })),
            };
            let frame = preview::frame_binary(&id, &ctx, &init);
            response["frame_base64"] = json!(crate::cred_store::base64_encode(&frame));
            response["frame_length"] = json!(frame.len());
        }
        _ => {
            return (
                400,
                json!({ "error": "identifier and context must both be 32 hex characters when either is given" }),
            )
        }
    }
    (200, response)
}

fn preview_subscribers_json(state: &AppState) -> Value {
    let subscribers: Vec<Value> = state
        .preview_subscribers
        .iter()
        .map(|(id, sub)| {
            json!({
                "id": id,
                "empty_polls": sub.empty_polls,
                "closed": sub.closed,
            })
        })
        .collect();
    json!({
        "subscribers": subscribers,
        "empty_poll_limit": preview::PREVIEW_EMPTY_POLL_LIMIT,
    })
}

fn preview_subscriber_create(state: &mut AppState, body: &str) -> (u16, Value) {
    let requested = if body.trim().is_empty() {
        None
    } else {
        let obj = match parse_body_object(body) {
            Ok(o) => o,
            Err(e) => return e,
        };
        match obj.get("id") {
            None | Some(Value::Null) => None,
            Some(Value::String(id)) => Some(id.trim().to_string()),
            Some(_) => return (400, json!({ "error": "field 'id' must be a string" })),
        }
    };
    if let Some(id) = requested {
        if id.is_empty()
            || id.len() > 64
            || !id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
        {
            return (
                400,
                json!({ "error": "subscriber id must be 1..=64 characters of [A-Za-z0-9._-]" }),
            );
        }
        if state.preview_subscribers.contains_key(&id) {
            return (409, json!({ "error": format!("preview subscriber '{id}' already exists") }));
        }
        state
            .preview_subscribers
            .insert(id.clone(), PreviewSubscriber::new());
        return (
            201,
            json!({
                "ok": true,
                "subscriber": { "id": id, "empty_polls": 0, "closed": false },
            }),
        );
    }
    let id = format!("preview-{}", state.next_preview_id);
    state.next_preview_id = state.next_preview_id.saturating_add(1);
    state
        .preview_subscribers
        .insert(id.clone(), PreviewSubscriber::new());
    (
        201,
        json!({
            "ok": true,
            "subscriber": { "id": id, "empty_polls": 0, "closed": false },
        }),
    )
}

fn preview_subscriber_poll(state: &mut AppState, id: &str, body: &str) -> (u16, Value) {
    let saw_data = if body.trim().is_empty() {
        false
    } else {
        let obj = match parse_body_object(body) {
            Ok(o) => o,
            Err(e) => return e,
        };
        match obj.get("saw_data") {
            None | Some(Value::Null) => false,
            Some(Value::Bool(flag)) => *flag,
            Some(_) => return (400, json!({ "error": "field 'saw_data' must be a boolean" })),
        }
    };
    let Some(sub) = state.preview_subscribers.get_mut(id) else {
        return (404, json!({ "error": format!("preview subscriber '{id}' not found") }));
    };
    let was_closed = sub.closed;
    // Once auto-closed a subscriber stays closed; further polls only report it.
    if !sub.closed {
        sub.record_poll(saw_data);
    }
    let auto_closed = !was_closed && sub.closed;
    (
        200,
        json!({
            "ok": true,
            "id": id,
            "empty_polls": sub.empty_polls,
            "closed": sub.closed,
            "auto_closed": auto_closed,
            "empty_poll_limit": preview::PREVIEW_EMPTY_POLL_LIMIT,
        }),
    )
}

fn preview_subscriber_delete(state: &mut AppState, id: &str) -> (u16, Value) {
    match state.preview_subscribers.remove(id) {
        Some(_) => (200, json!({ "ok": true, "id": id, "removed": true })),
        None => (404, json!({ "error": format!("preview subscriber '{id}' not found") })),
    }
}

fn materialize_package(state: &AppState, id_text: &str) -> (u16, Value) {
    let id = match parse_package_id(id_text) {
        Ok(id) => id,
        Err(err) => return err,
    };
    let Some(package) = state.packages.get(id) else {
        return (404, json!({ "error": format!("package {id} not found") }));
    };
    let base = packages::packages_dir();
    match package.materialize() {
        Ok(paths) => {
            let files: Vec<String> = paths
                .iter()
                .map(|path| path.to_string_lossy().replace('\\', "/"))
                .collect();
            let directory = base.join(id.to_string()).to_string_lossy().replace('\\', "/");
            state.webhooks.emit(
                webhooks::EVENT_PACKAGE_MATERIALIZATION_COMPLETED,
                json!({
                    "package_id": id,
                    "package_type": package.package_type.as_str(),
                    "directory": directory,
                    "files": files,
                    "file_count": files.len(),
                }),
            );
            (
                200,
                json!({
                    "ok": true,
                    "id": id,
                    "package_type": package.package_type.as_str(),
                    "directory": directory,
                    "files": files,
                    "written": files,
                    "package": package.to_json(),
                }),
            )
        }
        Err(message) => {
            state.webhooks.emit(
                webhooks::EVENT_PACKAGE_MATERIALIZATION_FAILED,
                json!({
                    "package_id": id,
                    "package_type": package.package_type.as_str(),
                    "error": message,
                }),
            );
            (500, json!({ "error": message }))
        }
    }
}

/* ------------------------------------------------------------------------- */
/* S3-compatible HTTP push (SigV4)                                           */
/* ------------------------------------------------------------------------- */

/// `POST /api/outputs/push`
///
/// Body: `{"file_name": "...", "content_base64": "..." | "path": "...",
/// "object"?: "key", "s3_path"?: "prefix"}`. Uploads one object with a
/// SigV4-signed path-style HTTP `PUT` to `endpoint/bucket/key` and records the
/// attempt/result in [`AppState::last_push`] using [`S3PushState`].
fn push_output(state: &mut AppState, body: &str) -> (u16, Value) {
    let obj = match parse_body_object(body) {
        Ok(obj) => obj,
        Err(err) => return err,
    };
    let file_name = match parse_required_string(&obj, "file_name") {
        Ok(name) => name,
        Err(err) => return err,
    };
    let file_name = match s3push::validate_object_key(file_name) {
        Ok(name) => name,
        Err(message) => return (400, json!({ "error": format!("file_name: {message}") })),
    };
    if file_name.len() > 256 {
        return (
            400,
            json!({ "error": "file_name must be at most 256 characters" }),
        );
    }

    let s3_path = match obj.get("s3_path").or_else(|| obj.get("s3Path")) {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(text)) => text.trim().trim_matches('/').to_string(),
        Some(_) => {
            return (
                400,
                json!({ "error": "field 's3_path' must be a string" }),
            )
        }
    };
    if s3_path.chars().any(|ch| ch.is_control() || ch == '\\') || s3_path.contains("..") {
        return (400, json!({ "error": "field 's3_path' contains invalid characters" }));
    }

    let object_key = match obj.get("object") {
        None | Some(Value::Null) => {
            if s3_path.is_empty() {
                file_name.clone()
            } else {
                format!("{s3_path}/{file_name}")
            }
        }
        Some(Value::String(text)) => text.trim().to_string(),
        Some(_) => {
            return (400, json!({ "error": "field 'object' must be a string" }));
        }
    };
    let object_key = match s3push::validate_object_key(&object_key) {
        Ok(key) => key,
        Err(message) => return (400, json!({ "error": format!("object: {message}") })),
    };

    let content_base64 = match obj.get("content_base64") {
        None | Some(Value::Null) => None,
        Some(Value::String(text)) => Some(text.as_str()),
        Some(_) => {
            return (
                400,
                json!({ "error": "field 'content_base64' must be a string" }),
            )
        }
    };
    let path = match obj.get("path") {
        None | Some(Value::Null) => None,
        Some(Value::String(text)) => Some(text.as_str()),
        Some(_) => {
            return (400, json!({ "error": "field 'path' must be a string" }));
        }
    };
    let bytes: Vec<u8> = match (content_base64, path) {
        (Some(_), Some(_)) => {
            return (
                400,
                json!({ "error": "provide exactly one of 'content_base64' or 'path', not both" }),
            )
        }
        (None, None) => {
            return (
                400,
                json!({ "error": "one of 'content_base64' or 'path' is required" }),
            )
        }
        (Some(encoded), None) => match store::decode_base64(encoded) {
            Ok(bytes) => bytes,
            Err(message) => {
                return (
                    400,
                    json!({ "error": format!("invalid base64: {message}") }),
                )
            }
        },
        (None, Some(path_text)) => {
            let path_text = path_text.trim();
            if path_text.is_empty() || path_text.chars().any(|ch| ch == '\0') {
                return (400, json!({ "error": "field 'path' must not be empty" }));
            }
            let metadata = match fs::metadata(path_text) {
                Ok(metadata) => metadata,
                Err(err) => {
                    return (
                        400,
                        json!({ "error": format!("cannot read push source '{path_text}': {err}") }),
                    )
                }
            };
            if !metadata.is_file() {
                return (
                    400,
                    json!({ "error": format!("push source '{path_text}' is not a regular file") }),
                );
            }
            if metadata.len() > s3push::MAX_PUSH_FILE_BYTES {
                return (
                    413,
                    json!({
                        "error": format!(
                            "push source exceeds the maximum size of {} bytes",
                            s3push::MAX_PUSH_FILE_BYTES
                        )
                    }),
                );
            }
            match fs::read(path_text) {
                Ok(bytes) => bytes,
                Err(err) => {
                    return (
                        400,
                        json!({ "error": format!("cannot read push source '{path_text}': {err}") }),
                    )
                }
            }
        }
    };

    if let Err(err) = state.outputs.validate() {
        return (400, json!({ "error": format!("outputs: {err}") }));
    }

    let compress_manifest = obj
        .get("compress_manifest")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let mut push_state = S3PushState::new(&state.outputs.bucket, &s3_path);
    let outcome = if let Some(content_type) = s3push::manifest_content_type(&object_key) {
        let payload = if compress_manifest {
            crate::gzip::gzip_stored(&bytes)
        } else {
            bytes.clone()
        };
        let mut headers: Vec<(&str, &str)> = vec![("content-type", content_type)];
        if compress_manifest {
            headers.push(("content-encoding", "gzip"));
        }
        match s3push::put_object_with_headers(&state.outputs, &object_key, &payload, &headers) {
            Ok(result) => {
                push_state.upload_ok(&file_name);
                if let Ok(text) = std::str::from_utf8(&bytes) {
                    push_state.observe_manifest(&file_name, text);
                }
                Ok(result)
            }
            Err(err) => {
                push_state.upload_failed(&file_name);
                Err(err)
            }
        }
    } else {
        s3push::push_file(
            &state.outputs,
            &mut push_state,
            &file_name,
            &object_key,
            &bytes,
        )
    };
    state.last_push = Some(push_state.clone());
    match outcome {
        Ok(result) => (
            200,
            json!({
                "ok": true,
                "file_name": file_name,
                "push": push_state.to_json(),
                "result": result.to_json(),
            }),
        ),
        Err(err) => {
            let status = match &err {
                PushError::Validation(_) | PushError::UnsupportedScheme(_) => 400,
                PushError::Transport(_) | PushError::Protocol(_) | PushError::HttpStatus { .. } => {
                    502
                }
            };
            (
                status,
                json!({
                    "ok": false,
                    "error": err.to_string(),
                    "file_name": file_name,
                    "push": push_state.to_json(),
                }),
            )
        }
    }
}

fn import_config(state: &mut AppState, body: &str) -> (u16, Value) {
    let obj = match parse_body_object(body) {
        Ok(obj) => obj,
        Err(err) => return err,
    };
    let mut next = state.clone();
    let mut applied: Vec<&'static str> = Vec::new();

    if let Some(value) = obj.get("outputs") {
        let target = match value.get("outputs") {
            Some(inner @ Value::Object(_)) => inner.clone(),
            _ => value.clone(),
        };
        let config = match S3OutputConfig::from_json(&target) {
            Ok(config) => config,
            Err(err) => return (400, json!({ "error": format!("outputs: {err}") })),
        };
        if let Err(err) = config.validate() {
            return (400, json!({ "error": format!("outputs: {err}") }));
        }
        next.outputs = config;
        applied.push("outputs");
    }

    if let Some(value) = obj.get("settings") {
        match store::merge_settings(&next.settings, value) {
            Ok(merged) => next.settings = merged,
            Err(message) => return (400, json!({ "error": message })),
        }
        applied.push("settings");
    }

    if let Some(value) = obj.get("sources") {
        let items = match value.as_array() {
            Some(items) => items,
            None => return (400, json!({ "error": "field 'sources' must be an array" })),
        };
        if let Err(err) = next.sources.replace_from_values(items) {
            return (400, json!({ "error": err.to_string() }));
        }
        applied.push("sources");
    }

    if let Some(value) = obj.get("programs") {
        let items = match value.as_array() {
            Some(items) => items,
            None => return (400, json!({ "error": "field 'programs' must be an array" })),
        };
        if let Err(err) = next.programs.replace_from_values(items) {
            return (400, json!({ "error": err.to_string() }));
        }
        applied.push("programs");
    }

    if let Some(value) = obj.get("schedules") {
        let items = match value.as_array() {
            Some(items) => items,
            None => {
                return (
                    400,
                    json!({ "error": "field 'schedules' must be an array" }),
                )
            }
        };
        let mut schedules: Vec<ScheduledChannel> = Vec::with_capacity(items.len());
        for (index, item) in items.iter().enumerate() {
            let entry = match item.as_object() {
                Some(entry) => entry,
                None => {
                    return (
                        400,
                        json!({ "error": format!("schedules[{index}] must be a JSON object") }),
                    )
                }
            };
            let channel_id = match entry.get("channel_id").map(store::parse_channel_id) {
                Some(Ok(id)) => id,
                Some(Err(message)) => {
                    return (
                        400,
                        json!({ "error": format!("schedules[{index}]: {message}") }),
                    )
                }
                None => {
                    return (
                        400,
                        json!({ "error": format!("schedules[{index}].channel_id is required") }),
                    )
                }
            };
            if next.channels.get(channel_id).is_none() {
                return (
                    400,
                    json!({
                        "error": format!("schedules[{index}]: channel {channel_id} not found")
                    }),
                );
            }
            let start_ms = match entry.get("start_ms").map(store::parse_start_ms) {
                Some(Ok(value)) => value,
                Some(Err(message)) => {
                    return (
                        400,
                        json!({ "error": format!("schedules[{index}]: {message}") }),
                    )
                }
                None => {
                    return (
                        400,
                        json!({ "error": format!("schedules[{index}].start_ms is required") }),
                    )
                }
            };
            let note = match store::parse_note(entry) {
                Ok(note) => note,
                Err(message) => {
                    return (
                        400,
                        json!({ "error": format!("schedules[{index}]: {message}") }),
                    )
                }
            };
            let fired = match entry.get("fired") {
                None | Some(Value::Null) => false,
                Some(Value::Bool(flag)) => *flag,
                Some(_) => {
                    return (
                        400,
                        json!({ "error": format!("schedules[{index}]: field 'fired' must be a boolean") }),
                    )
                }
            };
            let mut schedule = ScheduledChannel::new(
                (index as u32).saturating_add(1),
                channel_id,
                start_ms,
                note,
            );
            schedule.fired = fired;
            if let Err(message) = apply_schedule_fields(&mut schedule, entry) {
                return (
                    400,
                    json!({ "error": format!("schedules[{index}]: {message}") }),
                );
            }
            if let Err(message) = schedule.validate_event() {
                return (
                    400,
                    json!({ "error": format!("schedules[{index}]: {message}") }),
                );
            }
            schedules.push(schedule);
        }
        next.next_schedule_id = (schedules.len() as u32).saturating_add(1);
        next.schedules = schedules;
        applied.push("schedules");
    }

    if applied.is_empty() {
        return (
            400,
            json!({
                "error": "expected at least one of outputs, settings, sources, programs, schedules"
            }),
        );
    }

    *state = next;
    (
        200,
        json!({
            "ok": true,
            "applied": applied,
            "counts": {
                "sources": state.sources.len(),
                "programs": state.programs.len(),
                "schedules": state.schedules.len(),
            }
        }),
    )
}

fn channel_action(state: &mut AppState, id_text: &str, action: &str) -> (u16, Value) {
    let id: u32 = match id_text.parse() {
        Ok(id) => id,
        Err(_) => return (400, json!({ "error": "invalid channel id" })),
    };
    if action == "preview" {
        return channel_preview(state, id);
    }

    let result = match action {
        "start" => state.channels.start(id),
        "stop" => state.channels.stop(id),
        "complete" => state.channels.complete(id),
        _ => return (404, json!({ "error": "not found" })),
    };

    match result {
        Ok(()) => match state.channels.get(id) {
            Some(channel) => {
                // Channel JSON stays unchanged; live worker rows (including
                // each worker PID) and the channel media pipeline snapshot
                // are returned alongside it.
                let workers = state.channels.workers_for_channel_json(id);
                let pipeline = state.channels.pipeline_json(id);
                let channel_json = channel.to_json();
                let event_type = match action {
                    "start" => Some(webhooks::EVENT_CHANNEL_STARTED),
                    "stop" => Some(webhooks::EVENT_CHANNEL_STOPPED),
                    _ => None,
                };
                if let Some(event_type) = event_type {
                    state
                        .webhooks
                        .emit(event_type, json!({ "channel": channel_json }));
                }
                (
                    200,
                    json!({
                        "ok": true,
                        "state": channel.state.as_str(),
                        "channel": channel_json,
                        "workers": workers,
                        "pipeline": pipeline,
                    }),
                )
            }
            None => (
                500,
                json!({ "error": "channel state unavailable after transition" }),
            ),
        },
        Err(ChannelError::NotFound(missing)) => (
            404,
            json!({ "error": format!("channel {missing} not found") }),
        ),
        Err(ChannelError::InvalidInput(message)) => (400, json!({ "error": message })),
        Err(err @ ChannelError::IllegalTransition { .. }) => {
            (409, json!({ "error": err.to_string() }))
        }
        Err(ChannelError::WorkerSpawn(message)) => {
            let status = if message.contains("capacity:") { 429 } else { 500 };
            (
                status,
                json!({ "error": format!("worker spawn failed: {message}") }),
            )
        }
    }
}

/// `POST /api/channels/{id}/preview` (captioning preview descriptor).
///
/// Read-only: reports the channel's captioning state, configured streams and
/// the in-app caption preview route. When captioning is enabled it also returns
/// a few representative caption cues derived from the channel metadata so the
/// preview dialog and `/live/captions/local/<id>` screen have real content
/// without any external caption service.
fn parse_channel_id_arg(id_text: &str) -> Result<u32, (u16, Value)> {
    id_text
        .parse::<u32>()
        .ok()
        .filter(|id| *id > 0)
        .ok_or_else(|| (400, json!({ "error": "invalid channel id" })))
}

/// `GET /api/channels/{id}/captions`: stored cues for a channel.
fn get_channel_captions(state: &AppState, id_text: &str) -> (u16, Value) {
    let id = match parse_channel_id_arg(id_text) {
        Ok(id) => id,
        Err(err) => return err,
    };
    let Some(channel) = state.channels.get(id) else {
        return (404, json!({ "error": format!("channel {id} not found") }));
    };
    (
        200,
        json!({
            "ok": true,
            "channel_id": id,
            "captioning": channel.captioning,
            "count": channel.caption_cues.len(),
            "cues": captions::cues_to_json(&channel.caption_cues),
        }),
    )
}

/// `PUT|POST /api/channels/{id}/captions`: import captions from WebVTT/SRT/
/// inline text (`{content, format?}`) or a JSON cue array (`{cues:[...]}`).
fn put_channel_captions(state: &mut AppState, id_text: &str, body: &str) -> (u16, Value) {
    let id = match parse_channel_id_arg(id_text) {
        Ok(id) => id,
        Err(err) => return err,
    };
    if state.channels.get(id).is_none() {
        return (404, json!({ "error": format!("channel {id} not found") }));
    }
    let obj = match parse_body_object(body) {
        Ok(obj) => obj,
        Err(err) => return err,
    };
    let cues: Vec<captions::CaptionCue> = if let Some(raw_cues) = obj.get("cues") {
        match captions::cues_from_json(raw_cues).and_then(captions::validate_cues) {
            Ok(cues) => cues,
            Err(message) => return (400, json!({ "error": message })),
        }
    } else {
        let content = match obj.get("content") {
            Some(Value::String(text)) => text.clone(),
            Some(_) => return (400, json!({ "error": "field 'content' must be a string" })),
            None => {
                return (
                    400,
                    json!({ "error": "field 'content' or 'cues' is required" }),
                )
            }
        };
        let format = match obj.get("format") {
            None | Some(Value::Null) => None,
            Some(Value::String(text)) => Some(text.clone()),
            Some(_) => return (400, json!({ "error": "field 'format' must be a string" })),
        };
        match captions::parse_captions(&content, format.as_deref()) {
            Ok(cues) => cues,
            Err(message) => return (400, json!({ "error": message })),
        }
    };
    let update = ChannelUpdate {
        caption_cues: Some(cues.clone()),
        ..Default::default()
    };
    match state.channels.update(id, update) {
        Ok(()) => {
            let channel = state
                .channels
                .get(id)
                .map(|channel| channel.to_json())
                .unwrap_or(Value::Null);
            (
                200,
                json!({
                    "ok": true,
                    "channel_id": id,
                    "count": cues.len(),
                    "cues": captions::cues_to_json(&cues),
                    "channel": channel,
                }),
            )
        }
        Err(ChannelError::NotFound(missing)) => (
            404,
            json!({ "error": format!("channel {missing} not found") }),
        ),
        Err(err) => (400, json!({ "error": err.to_string() })),
    }
}

/// `DELETE /api/channels/{id}/captions`: clear stored cues.
fn delete_channel_captions(state: &mut AppState, id_text: &str) -> (u16, Value) {
    let id = match parse_channel_id_arg(id_text) {
        Ok(id) => id,
        Err(err) => return err,
    };
    if state.channels.get(id).is_none() {
        return (404, json!({ "error": format!("channel {id} not found") }));
    }
    let update = ChannelUpdate {
        caption_cues: Some(Vec::new()),
        ..Default::default()
    };
    match state.channels.update(id, update) {
        Ok(()) => {
            let channel = state
                .channels
                .get(id)
                .map(|channel| channel.to_json())
                .unwrap_or(Value::Null);
            (
                200,
                json!({ "ok": true, "channel_id": id, "count": 0, "cues": [], "channel": channel }),
            )
        }
        Err(ChannelError::NotFound(missing)) => (
            404,
            json!({ "error": format!("channel {missing} not found") }),
        ),
        Err(err) => (400, json!({ "error": err.to_string() })),
    }
}

/// Caption export format (`scc` / `cea608` both produce Scenarist SCC).
fn parse_caption_export_format(text: &str) -> Option<(&'static str, &'static str)> {
    match text.trim().to_ascii_lowercase().as_str() {
        "scc" | "cea608" | "cea-608" => Some(("scc", "scc")),
        "vtt" | "webvtt" => Some(("vtt", "vtt")),
        "srt" | "subrip" => Some(("srt", "srt")),
        _ => None,
    }
}

fn query_param(path: &str, key: &str) -> Option<String> {
    let query = path.split_once('?')?.1;
    for pair in query.split('&') {
        let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
        if name == key {
            let decoded = value.replace('+', " ").replace("%3D", "=").replace("%2F", "/");
            return Some(decoded);
        }
    }
    None
}

/// `GET|POST /api/channels/{id}/captions/export`: export the channel's stored
/// cues (GET) or explicitly supplied cues (POST `{"format","cues"}`) as
/// Scenarist SCC / CEA-608, WebVTT or SRT. Never mutates state.
fn export_channel_captions(
    state: &mut AppState,
    id_text: &str,
    path: &str,
    body: Option<&str>,
) -> (u16, Value) {
    let id = match parse_channel_id_arg(id_text) {
        Ok(id) => id,
        Err(err) => return err,
    };
    let Some(channel) = state.channels.get(id) else {
        return (404, json!({ "error": format!("channel {id} not found") }));
    };
    let stored = channel.caption_cues.clone();
    let mut format_text = query_param(path, "format").unwrap_or_else(|| "scc".to_string());
    let mut cues = stored;
    if let Some(body) = body {
        if !body.trim().is_empty() {
            let obj = match parse_body_object(body) {
                Ok(obj) => obj,
                Err(err) => return err,
            };
            if let Some(Value::String(text)) = obj.get("format") {
                format_text = text.clone();
            }
            if let Some(raw) = obj.get("cues") {
                match captions::cues_from_json(raw).and_then(captions::validate_cues) {
                    Ok(parsed) => cues = parsed,
                    Err(err) => return (400, json!({ "error": err })),
                }
            }
        }
    }
    let Some((format, extension)) = parse_caption_export_format(&format_text) else {
        return (
            400,
            json!({ "error": "format must be one of scc, cea608, vtt or srt" }),
        );
    };
    if cues.is_empty() {
        return (400, json!({ "error": "no caption cues to export" }));
    }
    let content = match format {
        "vtt" => captions::export_webvtt(&cues),
        "srt" => captions::export_srt(&cues),
        _ => captions::export_scc(&cues),
    };
    (
        200,
        json!({
            "ok": true,
            "channel_id": id,
            "format": format,
            "count": cues.len(),
            "filename": format!("channel-{id}.{extension}"),
            "content": content,
            "cues": captions::cues_to_json(&cues),
        }),
    )
}

/// `POST /api/qr`: encode `{"text": "..."}` as a standards-compliant QR Code
/// (byte mode, ECC level L, versions 1..=10) and return its module matrix and SVG.
fn qr_route(body: &str) -> (u16, Value) {
    let obj = match parse_body_object(body) {
        Ok(obj) => obj,
        Err(err) => return err,
    };
    let text = match obj.get("text") {
        Some(Value::String(text)) => text.clone(),
        Some(_) => return (400, json!({ "error": "field 'text' must be a string" })),
        None => return (400, json!({ "error": "field 'text' is required" })),
    };
    let ecc = match obj.get("ecc") {
        None | Some(Value::Null) => crate::qr::Ecc::L,
        Some(Value::String(text)) => match crate::qr::Ecc::parse(text) {
            Some(ecc) => ecc,
            None => return (400, json!({ "error": format!("field 'ecc' must be one of L, M, Q, H (got '{text}')") })),
        },
        Some(_) => return (400, json!({ "error": "field 'ecc' must be a string (L, M, Q or H)" })),
    };
    match crate::qr::encode_text_with_ecc(&text, ecc) {
        Ok(code) => (
            200,
            json!({
                "ok": true,
                "payload": text,
                "ecc": code.ecc.as_str(),
                "version": code.version,
                "size": code.size,
                "mask": code.mask,
                "mode": code.mode.as_str(),
                "utf8_eci": code.utf8_eci,
                "encoding": if code.utf8_eci { "utf-8" } else { "iso-8859-1" },
                "modules": code.to_matrix_strings(),
                "svg": code.to_svg(),
            }),
        ),
        Err(err) => (400, json!({ "error": err.to_string() })),
    }
}

/// `POST /api/channels/{id}/preview` (captioning preview descriptor).
///
/// Read-only: reports the channel's captioning state, configured streams and
/// the in-app caption preview route. Stored `caption_cues` (imported WebVTT /
/// SRT / inline cues) are returned as-is; when a captioning-enabled channel has
/// no cues yet, a few informational sample cues derived from the channel
/// metadata are returned so the preview still has timeline content.
fn channel_preview(state: &AppState, id: u32) -> (u16, Value) {
    let Some(channel) = state.channels.get(id) else {
        return (404, json!({ "error": format!("channel {id} not found") }));
    };
    let (captions, cue_source) = if !channel.caption_cues.is_empty() {
        (
            captions::cues_to_json(&channel.caption_cues),
            "channel",
        )
    } else if channel.captioning {
        let mut samples = Vec::new();
        let title = if channel.name.trim().is_empty() {
            format!("Channel {id}")
        } else {
            channel.name.clone()
        };
        samples.push(json!({
            "start_ms": 0,
            "end_ms": 4000,
            "text": format!("[Captioning preview] {title}"),
        }));
        if !channel.description.trim().is_empty() {
            samples.push(json!({
                "start_ms": 4000,
                "end_ms": 8000,
                "text": channel.description.clone(),
            }));
        }
        if !channel.program.trim().is_empty() {
            samples.push(json!({
                "start_ms": 8000,
                "end_ms": 12000,
                "text": format!("Program: {}", channel.program),
            }));
        }
        (Value::Array(samples), "generated")
    } else {
        (json!([]), "none")
    };
    let cue_count = captions.as_array().map(|items| items.len()).unwrap_or(0);
    let output_dir = if channel.output_dir.trim().is_empty() {
        crate::media_pipeline::default_output_dir(id)
    } else {
        PathBuf::from(channel.output_dir.trim())
    };
    let preview_available = output_dir.join("index.m3u8").is_file();
    let preview_url = if preview_available {
        Some(format!("/channels/{id}/live/index.m3u8"))
    } else {
        None
    };
    let preview_message = if preview_available {
        "Live HLS preview playlist is available from this channel's media pipeline."
    } else {
        "No live video preview available yet. Start the channel to produce its HLS preview playlist."
    };
    let path = format!("/live/captions/local/{id}");
    (
        200,
        json!({
            "ok": true,
            "channel_id": id,
            "preview": {
                "channel_id": id,
                "machine_id": "local",
                "captioning": channel.captioning,
                "video_stream": channel.video_stream,
                "audio_stream": channel.audio_stream,
                "program": channel.program,
                "source": channel.source,
                "path": path,
                "hash": format!("#{path}"),
                "cue_source": cue_source,
                "cue_count": cue_count,
                "captions": captions,
                "preview_available": preview_available,
                "preview_url": preview_url,
                "preview_message": preview_message,
            },
        }),
    )
}

#[derive(Debug)]
struct Request {
    method: String,
    target: String,
    headers: Vec<(String, String)>,
    body: String,
}

#[derive(Debug)]
enum RequestError {
    BadRequest(String),
    TooLarge(String),
    /// Connection-level read failure (timeout, reset, or premature close).
    Io,
}

/// Serve requests sequentially on `listener`, preserving `state` across
/// connections. One request is handled per connection.
///
/// The listener runs non-blocking: each accept-loop iteration first runs
/// [`AppState::tick_schedules`] at the current epoch time (persisting the state
/// when a scheduled channel started), then accepts a pending connection or
/// sleeps for [`SERVE_POLL_INTERVAL`] before polling again. Accepted streams are
/// switched back to blocking mode before handling.
pub fn serve(state: &mut AppState, listener: TcpListener) -> io::Result<()> {
    listener.set_nonblocking(true)?;
    let etcd_enabled = etcd_client().is_some();
    let mut etcd_last_rev: Option<i64> = None;
    if let Some(client) = etcd_client() {
        if let Ok(kvs) = client.range(ETCD_STATE_KEY, "") {
            if let Some(kv) = kvs.first() {
                etcd_last_rev = Some(kv.mod_revision);
            }
        }
    }
    // Start the configured SNMPv2c UDP agent before entering the serve loop.
    if state.snmp.enabled && !state.snmp_agent.is_running() {
        let view = AgentView::from_state(state, &state.oids);
        match state.snmp_agent.start(&state.snmp, view) {
            Ok(addr) => eprintln!("ocstream: SNMP agent listening on udp://{addr}"),
            Err(err) => eprintln!("ocstream: cannot start SNMP agent: {err}"),
        }
    }
    // Optional env-driven push queue: OCSTREAM_PUSH_QUEUE_DIR (+ prefix/interval).
    let push_env = push_daemon::env_queue_config();
    let mut last_push_tick_ms: Option<u64> = None;
    let mut poll_tick: u32 = 0;
    loop {
        if let Some((push_dir, push_prefix, push_interval_ms)) = &push_env {
            let now_ms = now_epoch_ms();
            let due = match last_push_tick_ms {
                None => true,
                Some(last) => now_ms.saturating_sub(last) >= *push_interval_ms,
            };
            if due {
                last_push_tick_ms = Some(now_ms);
                if state.outputs.validate().is_ok() {
                    let report = push_daemon::env_tick(
                        &state.push_queue,
                        &state.outputs,
                        push_dir,
                        push_prefix,
                    );
                    let uploaded = report["uploaded"].as_u64().unwrap_or(0);
                    let dropped = report["dropped"].as_u64().unwrap_or(0);
                    if uploaded > 0 || dropped > 0 {
                        eprintln!(
                            "ocstream: push queue pass on {}: uploaded={uploaded} dropped={dropped}",
                            push_dir.display()
                        );
                    }
                }
            }
        }
        if etcd_enabled && poll_tick % 5 == 0 {
            if let Some(client) = etcd_client() {
                if let Ok(kvs) = client.range(ETCD_STATE_KEY, "") {
                    if let Some(kv) = kvs.first() {
                        let rev = kv.mod_revision;
                        if etcd_last_rev != Some(rev) {
                            if let Ok(value) = serde_json::from_slice::<Value>(&kv.value) {
                                if let Ok(mut loaded) = AppState::from_persist_json(&value) {
                                    loaded.state_path = state.state_path.clone();
                                    *state = loaded;
                                    eprintln!("ocstream: state reloaded from etcd revision {rev}");
                                }
                            }
                            etcd_last_rev = Some(rev);
                        }
                    }
                }
            }
        }
        poll_tick = poll_tick.wrapping_add(1);
        let started = state.tick_schedules(now_epoch_ms());
        if !started.is_empty() {
            if let Err(err) = state.save() {
                eprintln!("ocstream: failed to save state after scheduled channel start: {err}");
            }
        }
        match listener.accept() {
            Ok((stream, _)) => {
                let _ = stream.set_nonblocking(false);
                handle_connection(stream, state);
            }
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                std::thread::sleep(SERVE_POLL_INTERVAL);
            }
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        }
    }
}

/// Handle exactly one HTTP/1.1 request on `stream`, write one JSON response and
/// close the connection. Read/write failures are contained to this connection.
pub fn handle_connection(mut stream: TcpStream, state: &mut AppState) {
    let _ = stream.set_read_timeout(Some(READ_TIMEOUT));
    let _ = stream.set_write_timeout(Some(WRITE_TIMEOUT));

    match read_request(&mut stream) {
        Ok(request) => {
            let response = route_http_with_headers(
                state,
                &request.method,
                &request.target,
                &request.body,
                &request.headers,
            );
            let _ = write_http_response(&mut stream, &response);
        }
        Err(RequestError::TooLarge(message)) => {
            let _ = write_json_response(&mut stream, 413, &json!({ "error": message }));
        }
        Err(RequestError::BadRequest(message)) => {
            let _ = write_json_response(&mut stream, 400, &json!({ "error": message }));
        }
        Err(RequestError::Io) => {
            // Timed out, reset, or closed mid-request: no useful response to send.
        }
    }
    let _ = stream.shutdown(Shutdown::Both);
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|window| window == b"\r\n\r\n")
}

fn read_request(stream: &mut TcpStream) -> Result<Request, RequestError> {
    let mut buf = Vec::with_capacity(2048);
    let mut chunk = [0u8; 2048];

    // 1. Read until the CRLFCRLF header terminator, bounded by MAX_HEADER_BYTES.
    let header_end = loop {
        let read = stream.read(&mut chunk).map_err(|_| RequestError::Io)?;
        if read == 0 {
            return Err(RequestError::BadRequest(
                "connection closed before headers were complete".into(),
            ));
        }
        buf.extend_from_slice(&chunk[..read]);
        if let Some(position) = find_header_end(&buf) {
            break position;
        }
        if buf.len() > MAX_HEADER_BYTES {
            return Err(RequestError::TooLarge(format!(
                "request headers exceed {MAX_HEADER_BYTES} bytes"
            )));
        }
    };
    if header_end > MAX_HEADER_BYTES {
        return Err(RequestError::TooLarge(format!(
            "request headers exceed {MAX_HEADER_BYTES} bytes"
        )));
    }

    // 2. Parse the request line and headers.
    let header_text = std::str::from_utf8(&buf[..header_end])
        .map_err(|_| RequestError::BadRequest("request headers are not valid UTF-8".into()))?;
    let mut lines = header_text.split("\r\n");
    let request_line = lines.next().unwrap_or("");
    let mut parts = request_line.split_whitespace();
    let method = parts
        .next()
        .ok_or_else(|| RequestError::BadRequest("missing HTTP method".into()))?;
    let target = parts
        .next()
        .ok_or_else(|| RequestError::BadRequest("missing request target".into()))?;
    let version = parts
        .next()
        .ok_or_else(|| RequestError::BadRequest("missing HTTP version".into()))?;
    if parts.next().is_some() {
        return Err(RequestError::BadRequest(
            "malformed request line: too many fields".into(),
        ));
    }
    if method.is_empty() || !method.bytes().all(|byte| byte.is_ascii_uppercase()) {
        return Err(RequestError::BadRequest("invalid HTTP method".into()));
    }
    if !target.starts_with('/') {
        return Err(RequestError::BadRequest(
            "request target must be an absolute path".into(),
        ));
    }
    if version != "HTTP/1.1" && version != "HTTP/1.0" {
        return Err(RequestError::BadRequest(
            "unsupported HTTP version; expected HTTP/1.1".into(),
        ));
    }

    let mut content_length: Option<usize> = None;
    let mut headers: Vec<(String, String)> = Vec::new();
    for line in lines {
        if line.is_empty() {
            continue;
        }
        let Some((name, value)) = line.split_once(':') else {
            return Err(RequestError::BadRequest(
                "malformed header line: missing ':'".into(),
            ));
        };
        let name = name.trim();
        if name.is_empty() {
            return Err(RequestError::BadRequest("empty header name".into()));
        }
        headers.push((
            name.to_ascii_lowercase(),
            value.trim().to_string(),
        ));
        if name.eq_ignore_ascii_case("content-length") {
            let value = value.trim();
            if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
                return Err(RequestError::BadRequest(
                    "invalid Content-Length header".into(),
                ));
            }
            let length: usize = value
                .parse()
                .map_err(|_| RequestError::BadRequest("Content-Length is too large".into()))?;
            if let Some(previous) = content_length {
                if previous != length {
                    return Err(RequestError::BadRequest(
                        "conflicting Content-Length headers".into(),
                    ));
                }
            }
            content_length = Some(length);
        } else if name.eq_ignore_ascii_case("transfer-encoding") {
            return Err(RequestError::BadRequest(
                "Transfer-Encoding is not supported; send Content-Length".into(),
            ));
        }
    }

    // 3. Read exactly Content-Length bytes of body (zero bytes when absent).
    let content_length = content_length.unwrap_or(0);
    if content_length > MAX_BODY_BYTES {
        return Err(RequestError::TooLarge(format!(
            "request body exceeds {MAX_BODY_BYTES} bytes"
        )));
    }
    let body_start = header_end + 4;
    let mut body = buf.get(body_start..).unwrap_or(&[]).to_vec();
    if body.len() > content_length {
        // One request per connection: ignore anything beyond Content-Length.
        body.truncate(content_length);
    }
    if body.len() < content_length {
        let existing = body.len();
        body.resize(content_length, 0);
        stream.read_exact(&mut body[existing..]).map_err(|err| {
            if err.kind() == io::ErrorKind::UnexpectedEof {
                RequestError::BadRequest(
                    "connection closed before request body was complete".into(),
                )
            } else {
                RequestError::Io
            }
        })?;
    }
    let body = String::from_utf8(body)
        .map_err(|_| RequestError::BadRequest("request body is not valid UTF-8".into()))?;

    Ok(Request {
        method: method.to_string(),
        target: target.to_string(),
        headers,
        body,
    })
}

fn reason_phrase(status: u16) -> &'static str {
    match status {
        200 => "OK",
        201 => "Created",
        400 => "Bad Request",
        401 => "Unauthorized",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        409 => "Conflict",
        413 => "Payload Too Large",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        _ => "Unknown",
    }
}

fn write_http_response(stream: &mut TcpStream, response: &HttpResponse) -> io::Result<()> {
    match &response.body {
        ResponseBody::Json(value) => write_json_response(stream, response.status, value),
        ResponseBody::Asset(asset) => write_asset_response(stream, response.status, asset),
        ResponseBody::Text(text) => write_text_response(stream, response.status, text),
        ResponseBody::File { content_type, bytes } => {
            write_file_response(stream, response.status, content_type, bytes)
        }
    }
}

fn write_file_response(
    stream: &mut TcpStream,
    status: u16,
    content_type: &str,
    bytes: &[u8],
) -> io::Result<()> {
    let head = format!(
        "HTTP/1.1 {status} {}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n\r\n",
        reason_phrase(status),
        bytes.len()
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(bytes)?;
    stream.flush()
}

fn write_text_response(stream: &mut TcpStream, status: u16, text: &str) -> io::Result<()> {
    let head = format!(
        "HTTP/1.1 {status} {}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        reason_phrase(status),
        text.len()
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(text.as_bytes())?;
    stream.flush()
}

/// Content-Security-Policy for the embedded GUI: same-origin assets and API
/// calls only, no inline script/style and no framing.
const UI_CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' data:; media-src 'self' blob:; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";

fn write_asset_response(stream: &mut TcpStream, status: u16, asset: &UiAsset) -> io::Result<()> {
    let head = format!(
        "HTTP/1.1 {status} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nCache-Control: no-cache\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nContent-Security-Policy: {UI_CSP}\r\nConnection: close\r\n\r\n",
        reason_phrase(status),
        asset.content_type,
        asset.body.len()
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(asset.body.as_bytes())?;
    stream.flush()
}

fn write_json_response(stream: &mut TcpStream, status: u16, value: &Value) -> io::Result<()> {
    let body = serde_json::to_vec(value).map_err(io::Error::other)?;
    let head = format!(
        "HTTP/1.1 {status} {}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        reason_phrase(status),
        body.len()
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(&body)?;
    stream.flush()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::channel::ChannelState;
    use std::net::SocketAddr;

    #[test]
    fn route_covers_health_version_channels_workers_outputs_and_errors() {
        let mut state = AppState::new();

        // Health, including a query string that must be ignored for routing.
        let (status, value) = route(&mut state, "GET", "/health", "");
        assert_eq!(status, 200);
        assert_eq!(value["status"], "ok");
        assert_eq!(value["product"], "OpenCapture Stream");
        assert_eq!(value["service"], "OpenCapture Stream Service");
        let (status, value) = route(&mut state, "GET", "/health?probe=1", "");
        assert_eq!(status, 200);
        assert_eq!(value["status"], "ok");

        // Version reports own product and own crate version only.
        let (status, value) = route(&mut state, "GET", "/api/version", "");
        assert_eq!(status, 200);
        assert_eq!(value["id"], "stream");
        assert_eq!(value["name"], "OpenCapture Stream");
        assert_eq!(value["version"], env!("CARGO_PKG_VERSION"));

        // Empty collections initially.
        let (status, value) = route(&mut state, "GET", "/api/channels", "");
        assert_eq!(status, 200);
        assert_eq!(value["channels"].as_array().unwrap().len(), 0);
        let (status, value) = route(&mut state, "GET", "/api/workers", "");
        assert_eq!(status, 200);
        assert_eq!(value["workers"].as_array().unwrap().len(), 0);
        assert_eq!(value["active"], 0);
        assert_eq!(value["total"], 0);

        // Outputs config is served from state and still validates.
        let (status, value) = route(&mut state, "GET", "/api/outputs/config", "");
        assert_eq!(status, 200);
        let outputs = &value["outputs"];
        assert_eq!(outputs["endpoint"], "http://127.0.0.1:9000");
        assert_eq!(outputs["bucket"], "opencapture-stream");
        assert_eq!(outputs["access_key"], "opencapture");
        assert_eq!(outputs["mode"], "push");
        assert!(S3OutputConfig::from_json(outputs)
            .unwrap()
            .validate()
            .is_ok());

        // POST /api/channels input validation: every bad body returns 400 and creates nothing.
        for bad_body in [
            "",
            "   ",
            "not json",
            "[]",
            "{}",
            r#"{"name": 7, "source": "sdi://1"}"#,
            r#"{"name": "Studio A"}"#,
            r#"{"name": "Studio A", "source": 9}"#,
            r#"{"name": "  ", "source": "sdi://1"}"#,
            r#"{"name": "Studio A", "source": " "}"#,
        ] {
            let (status, value) = route(&mut state, "POST", "/api/channels", bad_body);
            assert_eq!(status, 400, "body {bad_body:?} should be rejected");
            assert!(value["error"].is_string());
        }
        assert!(state.channels.list().is_empty());

        // Create two channels; whitespace is trimmed and workers start idle.
        let (status, value) = route(
            &mut state,
            "POST",
            "/api/channels",
            r#"{"name": " Studio A ", "source": " sdi://1 "}"#,
        );
        assert_eq!(status, 201);
        assert_eq!(value["ok"], true);
        assert_eq!(value["id"], 1);
        assert_eq!(value["channel"]["name"], "Studio A");
        assert_eq!(value["channel"]["source"], "sdi://1");
        assert_eq!(value["channel"]["state"], "Waiting");
        assert_eq!(value["channel"]["workers"]["program"], false);
        assert_eq!(value["channel"]["workers"]["encode"], false);
        assert_eq!(value["channel"]["workers"]["preview"], false);

        let (status, value) = route(
            &mut state,
            "POST",
            "/api/channels",
            r#"{"name": "Studio B", "source": "rtmp://example.test/live"}"#,
        );
        assert_eq!(status, 201);
        assert_eq!(value["id"], 2);

        let (status, value) = route(&mut state, "GET", "/api/channels", "");
        assert_eq!(status, 200);
        let channels = value["channels"].as_array().unwrap();
        assert_eq!(channels.len(), 2);
        assert_eq!(channels[0]["id"], 1);
        assert_eq!(channels[0]["name"], "Studio A");
        assert_eq!(channels[0]["state"], "Waiting");
        assert_eq!(channels[1]["id"], 2);
        assert_eq!(channels[1]["state"], "Waiting");

        // start: Waiting -> Queued -> Recording, all three workers spawned.
        let (status, value) = route(&mut state, "POST", "/api/channels/1/start", "");
        assert_eq!(status, 200);
        assert_eq!(value["ok"], true);
        assert_eq!(value["state"], "Recording");
        assert_eq!(value["channel"]["state"], "Recording");
        assert_eq!(value["channel"]["workers"]["program"], true);
        assert_eq!(value["channel"]["workers"]["encode"], true);
        assert_eq!(value["channel"]["workers"]["preview"], true);

        // Worker snapshot: 3 rows per channel; only channel 1's workers run.
        let (status, value) = route(&mut state, "GET", "/api/workers", "");
        assert_eq!(status, 200);
        let workers = value["workers"].as_array().unwrap();
        assert_eq!(workers.len(), 6);
        assert_eq!(value["active"], 3);
        assert_eq!(value["total"], 6);
        assert_eq!(workers[0]["channel_id"], 1);
        assert_eq!(workers[0]["channel_name"], "Studio A");
        assert_eq!(workers[0]["kind"], "program");
        assert_eq!(workers[0]["running"], true);
        assert_eq!(workers[1]["kind"], "encode");
        assert_eq!(workers[1]["running"], true);
        assert_eq!(workers[2]["kind"], "preview");
        assert_eq!(workers[2]["running"], true);
        assert_eq!(workers[3]["channel_id"], 2);
        assert_eq!(workers[3]["channel_name"], "Studio B");
        assert_eq!(workers[3]["kind"], "program");
        assert_eq!(workers[3]["running"], false);
        assert_eq!(workers[5]["kind"], "preview");
        assert_eq!(workers[5]["running"], false);

        // Illegal action ordering is 409 and leaves state unchanged.
        let (status, value) = route(&mut state, "POST", "/api/channels/1/start", "");
        assert_eq!(status, 409);
        assert!(value["error"]
            .as_str()
            .unwrap()
            .contains("Recording -> Queued"));
        let (status, _) = route(&mut state, "POST", "/api/channels/1/complete", "");
        assert_eq!(status, 409);
        let (status, _) = route(&mut state, "POST", "/api/channels/2/stop", "");
        assert_eq!(status, 409);
        let (status, _) = route(&mut state, "POST", "/api/channels/2/complete", "");
        assert_eq!(status, 409);
        assert_eq!(
            state.channels.get(1).unwrap().state,
            ChannelState::Recording
        );
        assert_eq!(state.channels.get(2).unwrap().state, ChannelState::Waiting);

        // stop: Recording -> Pending; program and preview exit, encode stays.
        let (status, value) = route(&mut state, "POST", "/api/channels/1/stop", "");
        assert_eq!(status, 200);
        assert_eq!(value["state"], "Pending");
        assert_eq!(value["channel"]["state"], "Pending");
        assert_eq!(value["channel"]["workers"]["program"], false);
        assert_eq!(value["channel"]["workers"]["encode"], true);
        assert_eq!(value["channel"]["workers"]["preview"], false);
        let (_, value) = route(&mut state, "GET", "/api/workers", "");
        assert_eq!(value["active"], 1);
        assert_eq!(value["total"], 6);
        let (status, _) = route(&mut state, "POST", "/api/channels/1/stop", "");
        assert_eq!(status, 409);

        // complete: Pending -> Complete; encode exits, no workers remain.
        let (status, value) = route(&mut state, "POST", "/api/channels/1/complete", "");
        assert_eq!(status, 200);
        assert_eq!(value["state"], "Complete");
        assert_eq!(value["channel"]["state"], "Complete");
        assert_eq!(value["channel"]["workers"]["program"], false);
        assert_eq!(value["channel"]["workers"]["encode"], false);
        assert_eq!(value["channel"]["workers"]["preview"], false);
        let (_, value) = route(&mut state, "GET", "/api/workers", "");
        assert_eq!(value["active"], 0);
        assert_eq!(value["total"], 6);
        let (status, _) = route(&mut state, "POST", "/api/channels/1/start", "");
        assert_eq!(status, 409);

        // Listing reflects final channel states.
        let (status, value) = route(&mut state, "GET", "/api/channels", "");
        assert_eq!(status, 200);
        let channels = value["channels"].as_array().unwrap();
        assert_eq!(channels[0]["state"], "Complete");
        assert_eq!(channels[1]["state"], "Waiting");

        // Unknown channel ids: malformed is 400, valid-but-missing is 404.
        let (status, value) = route(&mut state, "POST", "/api/channels/abc/start", "");
        assert_eq!(status, 400);
        assert_eq!(value["error"], "invalid channel id");
        for action in ["start", "stop", "complete"] {
            let (status, value) = route(
                &mut state,
                "POST",
                &format!("/api/channels/999/{action}"),
                "",
            );
            assert_eq!(status, 404, "missing channel {action}");
            assert!(value["error"].as_str().unwrap().contains("not found"));
        }

        // Unknown routes are 404; known routes with the wrong method are 405.
        let (status, value) = route(&mut state, "GET", "/api/nope", "");
        assert_eq!(status, 404);
        assert_eq!(value["error"], "not found");
        let (status, _) = route(&mut state, "POST", "/api/channels/1/reset", "");
        assert_eq!(status, 404);
        let (status, _) = route(&mut state, "POST", "/health", "");
        assert_eq!(status, 405);
        let (status, _) = route(&mut state, "GET", "/api/channels/1/start", "");
        assert_eq!(status, 405);
        let (status, _) = route(&mut state, "DELETE", "/api/channels", "");
        assert_eq!(status, 405);
        let (status, _) = route(&mut state, "GET", "/", "");
        assert_eq!(status, 404);
    }

    fn send_raw(addr: SocketAddr, chunks: &[&[u8]]) -> Vec<u8> {
        let mut stream = TcpStream::connect(addr).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        stream
            .set_write_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        for (index, chunk) in chunks.iter().enumerate() {
            stream.write_all(chunk).unwrap();
            if index + 1 < chunks.len() {
                // Deliberately separate chunks so header/body reads span TCP reads.
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        let mut response = Vec::new();
        stream.read_to_end(&mut response).unwrap();
        response
    }

    fn parse_response(raw: &[u8]) -> (u16, Value) {
        let text = std::str::from_utf8(raw).expect("HTTP response is UTF-8");
        let (head, body) = text
            .split_once("\r\n\r\n")
            .expect("response has header terminator");
        let mut lines = head.split("\r\n");
        let status_line = lines.next().expect("response has a status line");
        assert!(
            status_line.starts_with("HTTP/1.1 "),
            "unexpected status line: {status_line}"
        );
        let status: u16 = status_line
            .split_whitespace()
            .nth(1)
            .expect("status line has a code")
            .parse()
            .expect("status code is numeric");

        let mut content_length = None;
        let mut content_type = None;
        let mut connection = None;
        for line in lines {
            let (name, value) = line.split_once(':').expect("header line has ':'");
            let value = value.trim();
            if name.eq_ignore_ascii_case("content-length") {
                content_length = Some(value.parse::<usize>().expect("numeric Content-Length"));
            } else if name.eq_ignore_ascii_case("content-type") {
                content_type = Some(value.to_string());
            } else if name.eq_ignore_ascii_case("connection") {
                connection = Some(value.to_ascii_lowercase());
            }
        }
        assert_eq!(
            content_length,
            Some(body.len()),
            "response Content-Length must equal JSON body byte length"
        );
        assert!(
            content_type
                .as_deref()
                .unwrap_or("")
                .to_ascii_lowercase()
                .contains("application/json"),
            "response must declare a JSON content type"
        );
        assert_eq!(connection.as_deref(), Some("close"));
        let value: Value = serde_json::from_str(body).expect("response body is JSON");
        (status, value)
    }

    #[test]
    fn tcp_listener_round_trip_parses_content_length_and_routes_json() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        // The server thread handles six sequential connections, then returns its state.
        let server = std::thread::spawn(move || {
            let mut state = AppState::new();
            for _ in 0..6 {
                let (stream, _) = listener.accept().expect("accept connection");
                handle_connection(stream, &mut state);
            }
            state
        });

        // 1. GET over a raw HTTP/1.1 connection.
        let raw = send_raw(
            addr,
            &[b"GET /api/channels HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n"],
        );
        let (status, value) = parse_response(&raw);
        assert_eq!(status, 200);
        assert_eq!(value["channels"].as_array().unwrap().len(), 0);

        // 2. POST with a Content-Length body split across three TCP writes
        //    (headers, first half of the JSON, second half of the JSON).
        let body = br#"{"name":"TCP Studio","source":"srt://127.0.0.1:9000"}"#;
        let head = format!(
            "POST /api/channels HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        let split = body.len() / 2;
        let raw = send_raw(addr, &[head.as_bytes(), &body[..split], &body[split..]]);
        let (status, value) = parse_response(&raw);
        assert_eq!(status, 201);
        assert_eq!(value["ok"], true);
        assert_eq!(value["id"], 1);
        assert_eq!(value["channel"]["name"], "TCP Studio");
        assert_eq!(value["channel"]["source"], "srt://127.0.0.1:9000");
        assert_eq!(value["channel"]["state"], "Waiting");

        // 3. Zero-length body (Content-Length: 0) on a POST action.
        let raw = send_raw(
            addr,
            &[b"POST /api/channels/1/start HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"],
        );
        let (status, value) = parse_response(&raw);
        assert_eq!(status, 200);
        assert_eq!(value["state"], "Recording");
        assert_eq!(value["channel"]["workers"]["program"], true);
        assert_eq!(value["channel"]["workers"]["encode"], true);
        assert_eq!(value["channel"]["workers"]["preview"], true);

        // 4. State persists across connections: GET sees the started channel.
        let raw = send_raw(
            addr,
            &[b"GET /api/channels HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n"],
        );
        let (status, value) = parse_response(&raw);
        assert_eq!(status, 200);
        assert_eq!(value["channels"][0]["id"], 1);
        assert_eq!(value["channels"][0]["state"], "Recording");
        assert_eq!(value["channels"][0]["workers"]["program"], true);

        // 5. Malformed Content-Length is rejected with 400 without waiting for a body.
        let raw = send_raw(
            addr,
            &[b"POST /api/channels HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: nope\r\n\r\n"],
        );
        let (status, value) = parse_response(&raw);
        assert_eq!(status, 400);
        assert!(value["error"].as_str().unwrap().contains("Content-Length"));

        // 6. Oversized declared body is rejected with 413 before any body is read.
        let huge = format!(
            "POST /api/channels HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: {}\r\n\r\n",
            MAX_BODY_BYTES + 1
        );
        let raw = send_raw(addr, &[huge.as_bytes()]);
        let (status, value) = parse_response(&raw);
        assert_eq!(status, 413);
        assert!(value["error"].as_str().unwrap().contains("exceeds"));

        let final_state = server.join().expect("server thread joins");
        let channel = final_state
            .channels
            .get(1)
            .expect("created channel persists");
        assert_eq!(channel.name, "TCP Studio");
        assert_eq!(channel.state, ChannelState::Recording);
        assert!(channel.workers.all());
    }

    #[test]
    fn web_gui_routes_and_snmp_route_are_served() {
        let mut state = AppState::new();

        // GET / -> embedded HTML dashboard.
        let response = route_http(&mut state, "GET", "/", "");
        assert_eq!(response.status, 200);
        match &response.body {
            ResponseBody::Asset(asset) => {
                assert_eq!(asset.path, "/");
                assert!(asset.content_type.starts_with("text/html"));
                assert!(asset.body.contains("OpenCapture Stream"));
                assert!(asset.body.contains("/ui/app.js"));
                assert!(asset.body.contains("/ui/style.css"));
            }
            other => panic!("expected HTML asset, got {other:?}"),
        }

        // Query strings are ignored for asset routing too.
        let response = route_http(&mut state, "GET", "/?tab=channels", "");
        assert_eq!(response.status, 200);
        assert!(matches!(response.body, ResponseBody::Asset(asset) if asset.path == "/"));

        // GET /ui/app.js -> embedded script.
        let response = route_http(&mut state, "GET", "/ui/app.js", "");
        assert_eq!(response.status, 200);
        match &response.body {
            ResponseBody::Asset(asset) => {
                assert_eq!(asset.path, "/ui/app.js");
                assert!(asset.content_type.starts_with("text/javascript"));
                assert!(asset.body.contains("fetch("));
                assert!(asset.body.contains("/api/channels"));
                assert!(asset.body.contains("/api/workers"));
                assert!(asset.body.contains("/api/outputs/config"));
                assert!(asset.body.contains("/api/snmp"));
            }
            other => panic!("expected JS asset, got {other:?}"),
        }

        // GET /ui/style.css -> embedded stylesheet.
        let response = route_http(&mut state, "GET", "/ui/style.css?v=1", "");
        assert_eq!(response.status, 200);
        match &response.body {
            ResponseBody::Asset(asset) => {
                assert_eq!(asset.path, "/ui/style.css");
                assert!(asset.content_type.starts_with("text/css"));
                assert!(asset.body.contains(".panel"));
            }
            other => panic!("expected CSS asset, got {other:?}"),
        }

        // Non-GET on an asset path is 405 JSON, like any other known route.
        for method in ["POST", "PUT", "DELETE"] {
            for path in ["/", "/ui/app.js", "/ui/style.css"] {
                let response = route_http(&mut state, method, path, "");
                assert_eq!(response.status, 405, "{method} {path}");
                assert!(matches!(
                    &response.body,
                    ResponseBody::Json(value) if value["error"] == "method not allowed"
                ));
            }
        }

        // Unknown asset paths stay 404 JSON.
        for path in ["/ui/missing.js", "/ui/", "/favicon.ico", "/index.htm"] {
            let response = route_http(&mut state, "GET", path, "");
            assert_eq!(response.status, 404, "GET {path}");
            assert!(matches!(
                &response.body,
                ResponseBody::Json(value) if value["error"] == "not found"
            ));
        }

        // JSON API routes flow through route_http unchanged.
        let response = route_http(&mut state, "GET", "/api/version", "");
        assert_eq!(response.status, 200);
        assert!(matches!(
            &response.body,
            ResponseBody::Json(value) if value["id"] == "stream"
        ));
        let response = route_http(
            &mut state,
            "POST",
            "/api/channels",
            r#"{"name":"GUI Studio","source":"sdi://7"}"#,
        );
        assert_eq!(response.status, 201);
        let response = route_http(&mut state, "GET", "/api/channels", "");
        assert!(matches!(
            &response.body,
            ResponseBody::Json(value) if value["channels"][0]["name"] == "GUI Studio"
        ));

        // GET /api/snmp reflects AppState defaults and validates.
        let (status, value) = route(&mut state, "GET", "/api/snmp", "");
        assert_eq!(status, 200);
        assert_eq!(value["snmp"]["enabled"], false);
        assert_eq!(value["snmp"]["community"], "opencapture");
        assert_eq!(value["snmp"]["trap_destination"], "");
        assert_eq!(
            value["snmp_oids"]["enterprise_base"],
            crate::snmp::PLACEHOLDER_ENTERPRISE_BASE
        );
        assert_eq!(value["snmp_oids"]["objects"].as_object().unwrap().len(), 6);
        assert_eq!(value["valid"], true);
        assert!(value["error"].is_null());

        // Invalid SNMP state is surfaced with valid=false and an error string.
        state.snmp.enabled = true;
        state.snmp.community = "bad community".into();
        let (status, value) = route(&mut state, "GET", "/api/snmp?probe=1", "");
        assert_eq!(status, 200);
        assert_eq!(value["valid"], false);
        assert!(value["error"].as_str().unwrap().contains("community"));

        // Known route, wrong method -> 405 JSON.
        let (status, value) = route(&mut state, "POST", "/api/snmp", "");
        assert_eq!(status, 405);
        assert_eq!(value["error"], "method not allowed");
    }

    fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
        headers
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    fn get_asset(addr: SocketAddr, target: &str) -> (u16, Vec<(String, String)>, Vec<u8>) {
        let request =
            format!("GET {target} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n");
        let raw = send_raw(addr, &[request.as_bytes()]);
        let split = raw
            .windows(4)
            .position(|window| window == b"\r\n\r\n")
            .expect("response has header terminator");
        let head = std::str::from_utf8(&raw[..split]).expect("response headers are UTF-8");
        let mut lines = head.split("\r\n");
        let status: u16 = lines
            .next()
            .expect("status line")
            .split_whitespace()
            .nth(1)
            .expect("status code")
            .parse()
            .expect("numeric status code");
        let headers: Vec<(String, String)> = lines
            .filter_map(|line| {
                line.split_once(':').map(|(name, value)| {
                    (name.trim().to_ascii_lowercase(), value.trim().to_string())
                })
            })
            .collect();
        (status, headers, raw[split + 4..].to_vec())
    }

    #[test]
    fn tcp_listener_serves_web_gui_assets_with_correct_headers() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let server = std::thread::spawn(move || {
            let mut state = AppState::new();
            for _ in 0..4 {
                let (stream, _) = listener.accept().expect("accept connection");
                handle_connection(stream, &mut state);
            }
        });

        // 1. Dashboard document.
        let (status, headers, body) = get_asset(addr, "/");
        assert_eq!(status, 200);
        assert!(header(&headers, "content-type")
            .unwrap()
            .starts_with("text/html"));
        assert_eq!(header(&headers, "connection"), Some("close"));
        assert_eq!(header(&headers, "x-content-type-options"), Some("nosniff"));
        assert!(header(&headers, "content-security-policy")
            .unwrap()
            .contains("default-src 'none'"));
        assert_eq!(
            header(&headers, "content-length")
                .unwrap()
                .parse::<usize>()
                .unwrap(),
            body.len()
        );
        assert_eq!(body, crate::ui::INDEX_HTML.as_bytes());
        let text = std::str::from_utf8(&body).unwrap();
        assert!(text.contains("OpenCapture Stream"));

        // 2. Script.
        let (status, headers, body) = get_asset(addr, "/ui/app.js");
        assert_eq!(status, 200);
        assert!(header(&headers, "content-type")
            .unwrap()
            .starts_with("text/javascript"));
        assert_eq!(
            header(&headers, "content-length")
                .unwrap()
                .parse::<usize>()
                .unwrap(),
            body.len()
        );
        assert_eq!(body, crate::ui::APP_JS.as_bytes());

        // 3. Stylesheet.
        let (status, headers, body) = get_asset(addr, "/ui/style.css");
        assert_eq!(status, 200);
        assert!(header(&headers, "content-type")
            .unwrap()
            .starts_with("text/css"));
        assert_eq!(body, crate::ui::STYLE_CSS.as_bytes());

        // 4. Wrong method on an asset path is a JSON 405 over real TCP too.
        let raw = send_raw(
            addr,
            &[b"POST / HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"],
        );
        let (status, value) = parse_response(&raw);
        assert_eq!(status, 405);
        assert_eq!(value["error"], "method not allowed");

        server.join().expect("server thread joins");
    }

    fn default_outputs_value() -> Value {
        S3OutputConfig::default().to_json()
    }

    #[test]
    fn sources_and_programs_routes_cover_crud_and_validation() {
        let mut state = AppState::new();

        let (status, value) = route(&mut state, "GET", "/api/sources", "");
        assert_eq!(status, 200);
        assert_eq!(value["sources"].as_array().unwrap().len(), 0);

        for bad in [
            "not json",
            "[]",
            "{}",
            r#"{"name":"Cam"}"#,
            r#"{"name":"","kind":"SDI"}"#,
            r#"{"name":"Cam","kind":"HDMI"}"#,
            r#"{"name":"Cam","kind":"SDI","url":7}"#,
            r#"{"name":7,"kind":"SDI"}"#,
        ] {
            let (status, value) = route(&mut state, "POST", "/api/sources", bad);
            assert_eq!(status, 400, "bad source body {bad:?}");
            assert!(value["error"].is_string());
        }
        assert!(state.sources.is_empty());

        let (status, value) = route(
            &mut state,
            "POST",
            "/api/sources",
            r#"{"name":" Studio Cam ","kind":"sdi","url":" sdi://1 ","config":{"channel":1}}"#,
        );
        assert_eq!(status, 201);
        assert_eq!(value["ok"], true);
        assert_eq!(value["id"], 1);
        assert_eq!(value["source"]["name"], "Studio Cam");
        assert_eq!(value["source"]["kind"], "SDI");
        assert_eq!(value["source"]["url"], "sdi://1");
        assert_eq!(value["source"]["config"]["channel"], 1);

        let (status, value) = route(
            &mut state,
            "POST",
            "/api/sources",
            r#"{"name":"Feed","kind":"SRT"}"#,
        );
        assert_eq!(status, 201);
        assert_eq!(value["id"], 2);
        assert_eq!(value["source"]["url"], "");
        assert_eq!(value["source"]["config"], json!({}));

        let (status, value) = route(&mut state, "GET", "/api/sources", "");
        assert_eq!(status, 200);
        assert_eq!(value["sources"].as_array().unwrap().len(), 2);
        assert_eq!(value["sources"][1]["kind"], "SRT");

        let (status, value) = route(
            &mut state,
            "PUT",
            "/api/sources/1",
            r#"{"kind":"ndi","url":"ndi://studio","config":{"audio":true}}"#,
        );
        assert_eq!(status, 200);
        assert_eq!(value["source"]["name"], "Studio Cam");
        assert_eq!(value["source"]["kind"], "NDI");
        assert_eq!(value["source"]["url"], "ndi://studio");
        assert_eq!(value["source"]["config"]["audio"], true);

        let (status, _) = route(&mut state, "PUT", "/api/sources/1", r#"{"kind":"VHS"}"#);
        assert_eq!(status, 400);
        assert_eq!(state.sources.get(1).unwrap().kind, "NDI");
        let (status, _) = route(&mut state, "PUT", "/api/sources/999", r#"{"name":"X"}"#);
        assert_eq!(status, 404);

        let (status, value) = route(&mut state, "DELETE", "/api/sources/2", "");
        assert_eq!(status, 200);
        assert_eq!(value["removed"]["name"], "Feed");
        let (status, _) = route(&mut state, "DELETE", "/api/sources/2", "");
        assert_eq!(status, 404);
        let (status, _) = route(&mut state, "DELETE", "/api/sources/abc", "");
        assert_eq!(status, 400);
        let (status, _) = route(&mut state, "GET", "/api/sources", "");
        assert_eq!(status, 200);
        assert_eq!(state.sources.len(), 1);

        // Programs
        let (status, value) = route(&mut state, "GET", "/api/programs", "");
        assert_eq!(status, 200);
        assert_eq!(value["programs"].as_array().unwrap().len(), 0);

        for bad in [
            "{}",
            r#"{"name":" "}"#,
            r#"{"name":"P","description":5}"#,
            r#"{"name":"P","renditions":"1080p"}"#,
        ] {
            let (status, value) = route(&mut state, "POST", "/api/programs", bad);
            assert_eq!(status, 400, "bad program body {bad:?}");
            assert!(value["error"].is_string());
        }
        assert!(state.programs.is_empty());

        let (status, value) = route(
            &mut state,
            "POST",
            "/api/programs",
            r#"{"name":" News ","description":"Evening","renditions":["1080p","720p"]}"#,
        );
        assert_eq!(status, 201);
        assert_eq!(value["id"], 1);
        assert_eq!(value["program"]["name"], "News");
        assert_eq!(value["program"]["description"], "Evening");
        assert_eq!(value["program"]["renditions"], json!(["1080p", "720p"]));

        let (status, value) = route(&mut state, "POST", "/api/programs", r#"{"name":"Sparse"}"#);
        assert_eq!(status, 201);
        assert_eq!(value["program"]["description"], "");
        assert_eq!(value["program"]["renditions"], json!([]));

        let (status, value) = route(
            &mut state,
            "PUT",
            "/api/programs/1",
            r#"{"description":"Late bulletin","renditions":["1080p"]}"#,
        );
        assert_eq!(status, 200);
        assert_eq!(value["program"]["name"], "News");
        assert_eq!(value["program"]["description"], "Late bulletin");
        assert_eq!(value["program"]["renditions"], json!(["1080p"]));
        let (status, _) = route(&mut state, "PUT", "/api/programs/1", r#"{"name":""}"#);
        assert_eq!(status, 400);
        assert_eq!(state.programs.get(1).unwrap().name, "News");
        let (status, _) = route(&mut state, "PUT", "/api/programs/99", r#"{"name":"X"}"#);
        assert_eq!(status, 404);

        let (status, value) = route(&mut state, "DELETE", "/api/programs/2", "");
        assert_eq!(status, 200);
        assert_eq!(value["removed"]["name"], "Sparse");
        let (status, _) = route(&mut state, "DELETE", "/api/programs/2", "");
        assert_eq!(status, 404);
        let (status, _) = route(&mut state, "POST", "/api/sources", "");
        assert_eq!(status, 400);
        assert_eq!(route(&mut state, "DELETE", "/api/sources", "").0, 405);
        assert_eq!(route(&mut state, "GET", "/api/sources/1", "").0, 405);
    }

    #[test]
    fn assets_route_uploads_lists_and_deletes_files() {
        let mut state = AppState::new();
        let name = format!("ocstream-test-{}.txt", std::process::id());
        let path = store::assets_dir().join(&name);
        let _ = std::fs::remove_file(&path);

        let (status, value) = route(&mut state, "GET", "/api/assets", "");
        assert_eq!(status, 200);
        assert!(value["assets"].is_array());

        for bad in [
            "",
            "{}",
            r#"{"name":"a.txt"}"#,
            r#"{"name":"../escape.txt","content_base64":"aGk="}"#,
            r#"{"name":"bad name.txt","content_base64":"aGk="}"#,
            r#"{"name":"x.txt","content_base64":"****"}"#,
            r#"{"name":"x.txt","content_base64":"A"}"#,
        ] {
            let (status, value) = route(&mut state, "POST", "/api/assets", bad);
            assert_eq!(status, 400, "bad asset body {bad:?}");
            assert!(value["error"].is_string());
        }
        assert!(!path.exists());

        let (status, value) = route(
            &mut state,
            "POST",
            "/api/assets",
            &format!(r#"{{"name":"{name}","content_base64":"aGVsbG8gd29ybGQ="}}"#),
        );
        assert_eq!(status, 201);
        assert_eq!(value["ok"], true);
        assert_eq!(value["asset"]["name"], name);
        assert_eq!(value["asset"]["size"], 11);
        assert_eq!(std::fs::read(&path).unwrap(), b"hello world");

        let (status, value) = route(&mut state, "GET", "/api/assets", "");
        assert_eq!(status, 200);
        let listed = value["assets"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["name"] == name.as_str())
            .expect("uploaded asset is listed");
        assert_eq!(listed["size"], 11);

        // Decoded payload over the 5 MiB limit is rejected with 413.
        let oversized_len = store::ASSET_MAX_BYTES + 1;
        let b64 = "A".repeat(oversized_len / 3 * 4);
        let oversized = format!(r#"{{"name":"too-big.bin","content_base64":"{b64}"}}"#);
        assert!(oversized.len() < MAX_BODY_BYTES);
        let (status, value) = route(&mut state, "POST", "/api/assets", &oversized);
        assert_eq!(status, 413);
        assert!(value["error"].as_str().unwrap().contains("maximum"));

        let (status, _) = route(&mut state, "DELETE", &format!("/api/assets/{name}"), "");
        assert_eq!(status, 200);
        assert!(!path.exists());
        let (status, _) = route(&mut state, "DELETE", &format!("/api/assets/{name}"), "");
        assert_eq!(status, 404);
        let (status, _) = route(&mut state, "DELETE", "/api/assets/bad%20name", "");
        assert_eq!(status, 400);
        assert_eq!(route(&mut state, "PUT", "/api/assets", "").0, 405);
    }

    #[test]
    fn channel_metadata_create_update_and_validation() {
        let mut state = AppState::new();

        let (status, value) = route(
            &mut state,
            "POST",
            "/api/channels",
            r#"{"name":"Studio A","source":"sdi://1","description":"Main studio","program":"News","video_stream":"v1","audio_stream":"a1","captioning":true,"package":"default","outputs":"primary"}"#,
        );
        assert_eq!(status, 201);
        assert_eq!(value["channel"]["description"], "Main studio");
        assert_eq!(value["channel"]["program"], "News");
        assert_eq!(value["channel"]["video_stream"], "v1");
        assert_eq!(value["channel"]["audio_stream"], "a1");
        assert_eq!(value["channel"]["captioning"], true);
        assert_eq!(value["channel"]["package"], "default");
        assert_eq!(value["channel"]["outputs"], "primary");

        let (status, value) = route(
            &mut state,
            "POST",
            "/api/channels",
            r#"{"name":"Studio B","source":"sdi://2"}"#,
        );
        assert_eq!(status, 201);
        assert_eq!(value["channel"]["description"], "");
        assert_eq!(value["channel"]["program"], "");
        assert_eq!(value["channel"]["video_stream"], "");
        assert_eq!(value["channel"]["audio_stream"], "");
        assert_eq!(value["channel"]["captioning"], false);

        // Program identifiers may be numeric (program id) or textual (name).
        let (status, value) = route(
            &mut state,
            "POST",
            "/api/channels",
            r#"{"name":"Studio C","source":"sdi://3","program":7}"#,
        );
        assert_eq!(status, 201);
        assert_eq!(value["channel"]["program"], "7");
        let (status, value) = route(&mut state, "PUT", "/api/channels/3", r#"{"program":42}"#);
        assert_eq!(status, 200);
        assert_eq!(value["channel"]["program"], "42");

        for bad in [
            r#"{"name":"X","source":"sdi://3","description":5}"#,
            r#"{"name":"X","source":"sdi://3","program":true}"#,
            r#"{"name":"X","source":"sdi://3","video_stream":[]}"#,
            r#"{"name":"X","source":"sdi://3","audio_stream":{}}"#,
            r#"{"name":"X","source":"sdi://3","captioning":"yes"}"#,
        ] {
            let (status, value) = route(&mut state, "POST", "/api/channels", bad);
            assert_eq!(status, 400, "bad channel body {bad:?}");
            assert!(value["error"].is_string());
        }
        assert_eq!(state.channels.list().len(), 3);

        let (status, value) = route(
            &mut state,
            "PUT",
            "/api/channels/1",
            r#"{"description":"Updated","program":"Evening","video_stream":"v2","audio_stream":"a2","captioning":false}"#,
        );
        assert_eq!(status, 200);
        assert_eq!(value["channel"]["name"], "Studio A");
        assert_eq!(value["channel"]["source"], "sdi://1");
        assert_eq!(value["channel"]["description"], "Updated");
        assert_eq!(value["channel"]["program"], "Evening");
        assert_eq!(value["channel"]["video_stream"], "v2");
        assert_eq!(value["channel"]["audio_stream"], "a2");
        assert_eq!(value["channel"]["captioning"], false);

        let (status, _) = route(&mut state, "PUT", "/api/channels/1", r#"{"name":"  "}"#);
        assert_eq!(status, 400);
        assert_eq!(state.channels.get(1).unwrap().name, "Studio A");
        let (status, _) = route(&mut state, "PUT", "/api/channels/1", r#"{"captioning":1}"#);
        assert_eq!(status, 400);
        let (status, _) = route(&mut state, "PUT", "/api/channels/99", r#"{"name":"X"}"#);
        assert_eq!(status, 404);
        let (status, _) = route(&mut state, "PUT", "/api/channels/abc", r#"{"name":"X"}"#);
        assert_eq!(status, 400);
        assert_eq!(
            route(&mut state, "DELETE", "/api/channels/1/start", "").0,
            405
        );
    }

    #[test]
    fn schedules_routes_validate_channel_and_crud() {
        let mut state = AppState::new();
        let (status, _) = route(
            &mut state,
            "POST",
            "/api/channels",
            r#"{"name":"Studio A","source":"sdi://1"}"#,
        );
        assert_eq!(status, 201);

        let (status, value) = route(&mut state, "GET", "/api/schedules", "");
        assert_eq!(status, 200);
        assert_eq!(value["schedules"].as_array().unwrap().len(), 0);

        for bad in [
            "{}",
            r#"{"channel_id":1}"#,
            r#"{"start_ms":1700000000000}"#,
            r#"{"channel_id":0,"start_ms":1}"#,
            r#"{"channel_id":"x","start_ms":1}"#,
            r#"{"channel_id":1,"start_ms":-5}"#,
            r#"{"channel_id":1,"start_ms":"soon"}"#,
            r#"{"channel_id":1,"start_ms":1,"note":5}"#,
        ] {
            let (status, value) = route(&mut state, "POST", "/api/schedules", bad);
            assert_eq!(status, 400, "bad schedule body {bad:?}");
            assert!(value["error"].is_string());
        }
        let (status, value) = route(
            &mut state,
            "POST",
            "/api/schedules",
            r#"{"channel_id":99,"start_ms":1700000000000}"#,
        );
        assert_eq!(status, 404);
        assert!(value["error"].as_str().unwrap().contains("channel 99"));

        let (status, value) = route(
            &mut state,
            "POST",
            "/api/schedules",
            r#"{"channel_id":1,"start_ms":1700000000000,"note":" Morning show "}"#,
        );
        assert_eq!(status, 201);
        assert_eq!(value["id"], 1);
        assert_eq!(value["schedule"]["id"], 1);
        assert_eq!(value["schedule"]["channel_id"], 1);
        assert_eq!(value["schedule"]["start_ms"], 1_700_000_000_000i64);
        assert_eq!(value["schedule"]["note"], "Morning show");

        let (status, value) = route(
            &mut state,
            "POST",
            "/api/schedules",
            r#"{"channel_id":1,"start_ms":1700003600000}"#,
        );
        assert_eq!(status, 201);
        assert_eq!(value["id"], 2);
        assert!(value["schedule"]["note"].is_null());

        let (status, value) = route(&mut state, "GET", "/api/schedules", "");
        assert_eq!(status, 200);
        assert_eq!(value["schedules"].as_array().unwrap().len(), 2);
        assert_eq!(value["schedules"][0]["note"], "Morning show");

        let (status, value) = route(&mut state, "DELETE", "/api/schedules/1", "");
        assert_eq!(status, 200);
        assert_eq!(value["removed"]["id"], 1);
        let (status, _) = route(&mut state, "DELETE", "/api/schedules/1", "");
        assert_eq!(status, 404);
        let (status, _) = route(&mut state, "DELETE", "/api/schedules/abc", "");
        assert_eq!(status, 400);
        assert_eq!(state.schedules.len(), 1);
        assert_eq!(route(&mut state, "PUT", "/api/schedules/1", "").0, 405);
    }

    #[test]
    fn settings_and_outputs_updates_validate_and_persist() {
        let mut state = AppState::new();

        let (status, value) = route(&mut state, "GET", "/api/settings", "");
        assert_eq!(status, 200);
        let settings = &value["settings"];
        for section in store::SETTINGS_SECTIONS {
            assert!(settings[section].is_object(), "missing section {section}");
        }
        assert_eq!(settings["network"]["ws_port"], 8083);
        assert_eq!(settings["network"]["rest_port"], 18000);
        assert_eq!(settings["network"]["interface"], "loopback");
        assert_eq!(settings["thumbnails"]["width"], 320);
        assert_eq!(settings["notifications"]["email_enabled"], false);
        assert_eq!(settings["advanced"]["log_level"], "info");

        // Partial merge at field depth; untouched fields and sections survive.
        let (status, value) = route(
            &mut state,
            "POST",
            "/api/settings",
            r#"{"network":{"ws_port":9001},"thumbnails":{"width":640}}"#,
        );
        assert_eq!(status, 200);
        assert_eq!(value["settings"]["network"]["ws_port"], 9001);
        assert_eq!(value["settings"]["network"]["rest_port"], 18000);
        assert_eq!(value["settings"]["thumbnails"]["width"], 640);
        assert_eq!(value["settings"]["thumbnails"]["height"], 180);
        assert_eq!(state.settings["network"]["ws_port"], 9001);

        // Wrapped patch shape works too.
        let (status, value) = route(
            &mut state,
            "POST",
            "/api/settings",
            r#"{"settings":{"notifications":{"email_enabled":true,"email":"ops@example.test"}}}"#,
        );
        assert_eq!(status, 200);
        assert_eq!(value["settings"]["notifications"]["email_enabled"], true);
        assert_eq!(
            value["settings"]["notifications"]["email"],
            "ops@example.test"
        );
        assert_eq!(value["settings"]["network"]["ws_port"], 9001);

        for bad in [
            "",
            "[]",
            r#"{"bogus":{}}"#,
            r#"{"network":{"ws_port":0}}"#,
            r#"{"network":{"ws_port":70000}}"#,
            r#"{"network":{"interface":"public"}}"#,
            r#"{"network":{"unknown":1}}"#,
            r#"{"notifications":{"email":"not-an-email"}}"#,
            r#"{"notifications":{"email_enabled":true,"email":""}}"#,
            r#"{"thumbnails":{"width":2}}"#,
            r#"{"thumbnails":{"interval":0}}"#,
            r#"{"social_accounts":{"accounts":[{"provider":"x"}]}}"#,
            r#"{"audio_descriptions":{"descriptions":[{"name":"","descriptor":"d"}]}}"#,
            r#"{"advanced":{"log_level":"trace"}}"#,
        ] {
            let (status, value) = route(&mut state, "POST", "/api/settings", bad);
            assert_eq!(status, 400, "bad settings body {bad:?}");
            assert!(value["error"].is_string());
        }
        assert_eq!(state.settings["network"]["ws_port"], 9001);
        assert_eq!(state.settings["notifications"]["email_enabled"], true);

        // Complete valid settings document with list entries.
        let (status, _) = route(
            &mut state,
            "POST",
            "/api/settings",
            r#"{"external_resources":{"resources":[{"name":"Lower thirds","location":"asset://lower-thirds"}]},"social_accounts":{"accounts":[{"provider":"studio","account":"ocstream"}]},"audio_descriptions":{"descriptions":[{"name":"English AD","descriptor":"main"}]},"advanced":{"log_level":"debug","debug":true}}"#,
        );
        assert_eq!(status, 200);
        assert_eq!(
            state.settings["external_resources"]["resources"][0]["name"],
            "Lower thirds"
        );
        assert_eq!(
            state.settings["social_accounts"]["accounts"][0]["provider"],
            "studio"
        );
        assert_eq!(
            state.settings["audio_descriptions"]["descriptions"][0]["descriptor"],
            "main"
        );
        assert_eq!(state.settings["advanced"]["log_level"], "debug");
        assert_eq!(route(&mut state, "DELETE", "/api/settings", "").0, 405);

        // Outputs config: PUT and POST both replace state after validation.
        let mut updated = default_outputs_value();
        updated["endpoint"] = json!("https://s3.example.test:9443");
        updated["bucket"] = json!("broadcast-output");
        updated["access_key"] = json!("access");
        updated["secret_key"] = json!("secret");
        updated["mode"] = json!("deploy");
        let (status, value) = route(
            &mut state,
            "PUT",
            "/api/outputs/config",
            &serde_json::to_string(&updated).unwrap(),
        );
        assert_eq!(status, 200);
        assert_eq!(value["ok"], true);
        assert_eq!(value["outputs"]["bucket"], "broadcast-output");
        assert_eq!(value["outputs"]["mode"], "deploy");
        assert_eq!(state.outputs.bucket, "broadcast-output");
        let (_, value) = route(&mut state, "GET", "/api/outputs/config", "");
        assert_eq!(value["outputs"]["endpoint"], "https://s3.example.test:9443");

        // Wrapped body and POST alias are accepted.
        let mut wrapped = default_outputs_value();
        wrapped["bucket"] = json!("wrapped-bucket");
        let (status, value) = route(
            &mut state,
            "POST",
            "/api/outputs/config",
            &format!(
                r#"{{"outputs":{}}}"#,
                serde_json::to_string(&wrapped).unwrap()
            ),
        );
        assert_eq!(status, 200);
        assert_eq!(value["outputs"]["bucket"], "wrapped-bucket");

        // Invalid updates are rejected and leave the stored configuration intact.
        let mut bad = default_outputs_value();
        bad["endpoint"] = json!("ftp://example.test");
        let (status, value) = route(
            &mut state,
            "PUT",
            "/api/outputs/config",
            &serde_json::to_string(&bad).unwrap(),
        );
        assert_eq!(status, 400);
        assert!(value["error"].as_str().unwrap().contains("endpoint"));
        assert_eq!(state.outputs.bucket, "wrapped-bucket");
        let (status, _) = route(&mut state, "PUT", "/api/outputs/config", "{}");
        assert_eq!(status, 400);
        assert_eq!(
            route(&mut state, "DELETE", "/api/outputs/config", "").0,
            405
        );
    }

    #[test]
    fn config_import_applies_atomically_and_validates() {
        let mut state = AppState::new();
        route(
            &mut state,
            "POST",
            "/api/channels",
            r#"{"name":"Studio A","source":"sdi://1"}"#,
        );
        assert_eq!(state.channels.list().len(), 1);

        let mut outputs = default_outputs_value();
        outputs["bucket"] = json!("imported-bucket");
        outputs["mode"] = json!("deploy");
        let import = json!({
            "format": "opencapture-stream/configuration@1",
            "channels": [],
            "outputs": outputs,
            "settings": {
                "network": {"rest_port": 18001},
                "thumbnails": {"height": 240}
            },
            "sources": [
                {"name": "Camera 1", "kind": "SDI", "url": "sdi://1", "config": {"input": 1}},
                {"id": 42, "name": "Stream 1", "kind": "rtmp"}
            ],
            "programs": [
                {"name": "News", "description": "Evening", "renditions": ["1080p", {"name": "low"}]}
            ],
            "schedules": [
                {"channel_id": 1, "start_ms": 1_700_000_000_000i64, "note": "Opening"},
                {"channel_id": "1", "start_ms": 1_700_000_600_000i64}
            ]
        });
        let (status, value) = route(
            &mut state,
            "POST",
            "/api/config/import",
            &serde_json::to_string(&import).unwrap(),
        );
        assert_eq!(status, 200, "import response: {value}");
        assert_eq!(value["ok"], true);
        let applied = value["applied"].as_array().unwrap();
        for section in ["outputs", "settings", "sources", "programs", "schedules"] {
            assert!(
                applied.iter().any(|item| item == section),
                "missing {section}"
            );
        }
        assert_eq!(value["counts"]["sources"], 2);
        assert_eq!(value["counts"]["programs"], 1);
        assert_eq!(value["counts"]["schedules"], 2);

        assert_eq!(state.outputs.bucket, "imported-bucket");
        assert_eq!(state.outputs.mode, as_deploy_mode());
        assert_eq!(state.settings["network"]["rest_port"], 18001);
        assert_eq!(state.settings["network"]["ws_port"], 8083);
        assert_eq!(state.settings["thumbnails"]["height"], 240);
        assert_eq!(state.settings["thumbnails"]["width"], 320);

        let (_, value) = route(&mut state, "GET", "/api/sources", "");
        let sources = value["sources"].as_array().unwrap();
        assert_eq!(sources.len(), 2);
        assert_eq!(sources[0]["id"], 1);
        assert_eq!(sources[0]["name"], "Camera 1");
        assert_eq!(sources[0]["config"]["input"], 1);
        assert_eq!(sources[1]["id"], 2);
        assert_eq!(sources[1]["kind"], "RTMP");
        assert_eq!(sources[1]["url"], "");

        let (_, value) = route(&mut state, "GET", "/api/programs", "");
        assert_eq!(value["programs"].as_array().unwrap().len(), 1);
        assert_eq!(value["programs"][0]["name"], "News");
        assert_eq!(value["programs"][0]["renditions"][1]["name"], "low");

        let (_, value) = route(&mut state, "GET", "/api/schedules", "");
        let schedules = value["schedules"].as_array().unwrap();
        assert_eq!(schedules.len(), 2);
        assert_eq!(schedules[0]["id"], 1);
        assert_eq!(schedules[0]["channel_id"], 1);
        assert_eq!(schedules[0]["note"], "Opening");
        assert_eq!(schedules[1]["id"], 2);
        assert!(schedules[1]["note"].is_null());

        // A new schedule after import gets the next monotonic id.
        let (status, value) = route(
            &mut state,
            "POST",
            "/api/schedules",
            r#"{"channel_id":1,"start_ms":1700001200000}"#,
        );
        assert_eq!(status, 201);
        assert_eq!(value["id"], 3);

        // Invalid outputs reject the whole import and leave all sections untouched.
        let mut bad_outputs = default_outputs_value();
        bad_outputs["endpoint"] = json!("ftp://bad");
        let bad_import = json!({
            "outputs": bad_outputs,
            "settings": {"network": {"ws_port": 9999}},
            "sources": [{"name": "Should Not Apply", "kind": "SDI"}],
            "programs": [],
            "schedules": []
        });
        let (status, value) = route(
            &mut state,
            "POST",
            "/api/config/import",
            &serde_json::to_string(&bad_import).unwrap(),
        );
        assert_eq!(status, 400);
        assert!(value["error"].as_str().unwrap().contains("outputs"));
        assert_eq!(state.sources.len(), 2);
        assert_eq!(state.programs.len(), 1);
        assert_eq!(state.schedules.len(), 3);
        assert_eq!(state.settings["network"]["ws_port"], 8083);
        assert_eq!(state.outputs.bucket, "imported-bucket");

        // Invalid sources or schedules also leave state unchanged.
        let bad_sources = json!({
            "sources": [{"name": "Good", "kind": "SDI"}, {"name": "Bad", "kind": "VHS"}],
            "settings": {"network": {"ws_port": 9999}}
        });
        let (status, value) = route(
            &mut state,
            "POST",
            "/api/config/import",
            &serde_json::to_string(&bad_sources).unwrap(),
        );
        assert_eq!(status, 400);
        assert!(value["error"].as_str().unwrap().contains("sources[1]"));
        assert_eq!(state.sources.len(), 2);
        assert_eq!(state.settings["network"]["ws_port"], 8083);

        let bad_schedule = json!({"schedules": [{"channel_id": 99, "start_ms": 5}]});
        let (status, _) = route(
            &mut state,
            "POST",
            "/api/config/import",
            &serde_json::to_string(&bad_schedule).unwrap(),
        );
        assert_eq!(status, 400);
        assert_eq!(state.schedules.len(), 3);

        for bad in ["", "[]", "{}", r#"{"sources": {}}"#, r#"{"settings": []}"#] {
            let (status, _) = route(&mut state, "POST", "/api/config/import", bad);
            assert_eq!(status, 400, "bad import body {bad:?}");
        }
        assert_eq!(route(&mut state, "GET", "/api/config/import", "").0, 405);
    }

    fn as_deploy_mode() -> crate::outputs::OutputMode {
        crate::outputs::OutputMode::Deploy
    }

    /* --------------------------------------------------------------------- */
    /* State persistence and schedule executor                               */
    /* --------------------------------------------------------------------- */

    fn temp_test_dir(tag: &str) -> PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "ocstream-{tag}-{}-{stamp}",
            std::process::id()
        ))
    }

    #[test]
    fn state_persistence_round_trip_through_routes_and_protocol() {
        let root = temp_test_dir("persist");
        let path = root.join("nested").join("ocstream-state.json");
        let _ = fs::remove_dir_all(&root);

        // Missing file: fresh defaults bound to the path, nothing written yet.
        let mut state = AppState::load_or_new(&path).unwrap();
        assert_eq!(state.state_path(), Some(path.as_path()));
        assert!(!path.exists());

        // Channels (create, update, lifecycle), sources, programs, schedules,
        // settings, outputs.
        let (status, _) = route(
            &mut state,
            "POST",
            "/api/channels",
            r#"{"name":"Studio A","source":"sdi://1","description":"Main","captioning":true,"package":"pkg"}"#,
        );
        assert_eq!(status, 201);
        let (status, _) = route(
            &mut state,
            "POST",
            "/api/channels",
            r#"{"name":"Studio B","source":"rtmp://example.test/live"}"#,
        );
        assert_eq!(status, 201);
        assert_eq!(route(&mut state, "PUT", "/api/channels/1", r#"{"description":"Updated","program":"News"}"#).0, 200);
        assert_eq!(route(&mut state, "POST", "/api/channels/2/start", "").0, 200);
        assert_eq!(
            route(
                &mut state,
                "POST",
                "/api/sources",
                r#"{"name":"Cam 1","kind":"sdi","url":"sdi://1","config":{"channel":1}}"#,
            )
            .0,
            201
        );
        assert_eq!(
            route(
                &mut state,
                "POST",
                "/api/programs",
                r#"{"name":"News","description":"Evening","renditions":["1080p","720p"]}"#,
            )
            .0,
            201
        );
        assert_eq!(
            route(
                &mut state,
                "POST",
                "/api/schedules",
                r#"{"channel_id":1,"start_ms":1700000000000,"note":"Opening"}"#,
            )
            .0,
            201
        );
        assert_eq!(
            route(
                &mut state,
                "POST",
                "/api/settings",
                r#"{"network":{"ws_port":9001},"thumbnails":{"width":640}}"#,
            )
            .0,
            200
        );
        assert_eq!(
            route(
                &mut state,
                "PUT",
                "/api/outputs/config",
                r#"{"endpoint":"http://127.0.0.1:9001","bucket":"persist-bucket","access_key":"ak","secret_key":"sk","mode":"deploy"}"#,
            )
            .0,
            200
        );
        // Protocol command mutations are persisted as well.
        let (status, reply) = route(
            &mut state,
            "POST",
            "/api/command",
            r#"{"command":"AddSource","identifier":"p1","data":{"name":"WS Cam","kind":"NDI","url":"ndi://x"}}"#,
        );
        assert_eq!(status, 200);
        assert_eq!(reply["data"]["value"], "2");

        // Failing requests (400/404/409) never rewrite the state file.
        let (status, _) = route(&mut state, "POST", "/api/channels", r#"{"name":"","source":"x"}"#);
        assert_eq!(status, 400);
        assert_eq!(route(&mut state, "POST", "/api/channels/2/start", "").0, 409);

        let snapshot = state.to_persist_json();
        let on_disk: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(on_disk, snapshot);

        // Parent directories were created and the only file is the target
        // (the atomic temp file was renamed away).
        let entries: Vec<String> = fs::read_dir(path.parent().unwrap())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entries, vec!["ocstream-state.json".to_string()]);

        // Load into a fresh state: identical document and identical API views.
        let mut loaded = AppState::load_or_new(&path).unwrap();
        assert_eq!(loaded.state_path(), Some(path.as_path()));
        assert_eq!(loaded.to_persist_json(), snapshot);
        assert_eq!(loaded.channels.list().len(), 2);
        assert_eq!(loaded.sources.len(), 2);
        assert_eq!(loaded.programs.len(), 1);
        assert_eq!(loaded.schedules.len(), 1);
        assert_eq!(loaded.next_schedule_id, 2);
        assert_eq!(loaded.settings["network"]["ws_port"], 9001);
        assert_eq!(loaded.outputs.bucket, "persist-bucket");
        assert_eq!(loaded.outputs.mode, crate::outputs::OutputMode::Deploy);
        let channel_b = loaded.channels.get(2).unwrap();
        assert_eq!(channel_b.state, ChannelState::Recording);
        assert!(channel_b.workers.all());
        assert_eq!(loaded.channels.get(1).unwrap().description, "Updated");
        assert_eq!(loaded.channels.get(1).unwrap().program, "News");

        for (route_path, method) in [
            ("/api/channels", "GET"),
            ("/api/sources", "GET"),
            ("/api/programs", "GET"),
            ("/api/schedules", "GET"),
            ("/api/settings", "GET"),
            ("/api/outputs/config", "GET"),
            ("/api/snmp", "GET"),
        ] {
            let (status_a, body_a) = route(&mut state, method, route_path, "");
            let (status_b, body_b) = route(&mut loaded, method, route_path, "");
            assert_eq!(status_a, 200, "{route_path}");
            assert_eq!(status_b, 200, "{route_path}");
            assert_eq!(body_a, body_b, "{route_path} after reload");
        }

        // A scheduled tick persists fired state and the channel transition.
        assert_eq!(
            route(
                &mut state,
                "POST",
                "/api/channels",
                r#"{"name":"Studio C","source":"sdi://3"}"#,
            )
            .0,
            201
        );
        assert_eq!(
            route(
                &mut state,
                "POST",
                "/api/schedules",
                r#"{"channel_id":3,"start_ms":5,"note":"Tick"}"#,
            )
            .0,
            201
        );
        let (status, value) = route(&mut state, "POST", "/api/schedules/tick", r#"{"now_ms":5}"#);
        assert_eq!(status, 200);
        assert_eq!(value["started"], json!([3]));
        let reloaded = AppState::load_or_new(&path).unwrap();
        assert_eq!(reloaded.next_schedule_id, 3);
        assert_eq!(reloaded.channels.get(3).unwrap().state, ChannelState::Recording);
        assert!(reloaded.channels.get(3).unwrap().workers.all());
        let schedule_two = reloaded.schedules.iter().find(|s| s.id == 2).unwrap();
        assert_eq!(schedule_two.channel_id, 3);
        assert!(schedule_two.fired);
        assert_eq!(reloaded.to_persist_json(), state.to_persist_json());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn corrupt_state_is_rejected_without_overwrite_and_unknown_fields_are_ignored() {
        let root = temp_test_dir("corrupt");
        fs::create_dir_all(&root).unwrap();
        let path = root.join("state.json");

        // Malformed JSON.
        fs::write(&path, "{ not json").unwrap();
        let err = AppState::load_or_new(&path).unwrap_err();
        assert!(err.contains("not valid JSON"), "{err}");
        assert_eq!(fs::read_to_string(&path).unwrap(), "{ not json");

        // Valid JSON, invalid state shape.
        let bad = r#"{"format_version":1,"channels":5}"#;
        fs::write(&path, bad).unwrap();
        let err = AppState::load_or_new(&path).unwrap_err();
        assert!(err.contains("channels"), "{err}");
        assert_eq!(fs::read_to_string(&path).unwrap(), bad);

        // Valid snapshot with unknown top-level and nested fields loads fine.
        let mut doc = AppState::new().to_persist_json();
        doc.as_object_mut().unwrap().insert("future_field".into(), json!(true));
        doc["channels"]
            .as_object_mut()
            .unwrap()
            .insert("future_nested".into(), json!({"x": 1}));
        fs::write(&path, serde_json::to_string_pretty(&doc).unwrap()).unwrap();
        let loaded = AppState::load_or_new(&path).unwrap();
        assert_eq!(loaded.to_persist_json(), AppState::new().to_persist_json());

        // A schedule referencing a missing channel is rejected.
        let mut dangling = AppState::new().to_persist_json();
        dangling["schedules"] = json!([{"id":1,"channel_id":42,"start_ms":1,"note":null,"fired":false}]);
        fs::write(&path, serde_json::to_string(&dangling).unwrap()).unwrap();
        let err = AppState::load_or_new(&path).unwrap_err();
        assert!(err.contains("channel 42 not found"), "{err}");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn failed_state_save_rolls_back_in_memory_mutation() {
        let root = temp_test_dir("rollback");
        fs::create_dir_all(&root).unwrap();
        // Point the state path at a directory so the atomic rename must fail.
        let blocked = root.join("blocked");
        fs::create_dir_all(&blocked).unwrap();
        let mut state = AppState::new().with_state_path(&blocked);

        let (status, value) = route(
            &mut state,
            "POST",
            "/api/channels",
            r#"{"name":"Should Roll Back","source":"sdi://1"}"#,
        );
        assert_eq!(status, 500);
        assert!(value["error"].as_str().unwrap().contains("state save failed"));
        assert!(state.channels.list().is_empty());

        let (status, value) = route(
            &mut state,
            "POST",
            "/api/command",
            r#"{"command":"AddSource","identifier":"r1","data":{"name":"Rollback Cam","kind":"SDI"}}"#,
        );
        assert_eq!(status, 200);
        assert_eq!(value["identifier"], "r1");
        assert!(value["data"]["Description"]
            .as_str()
            .unwrap()
            .contains("state save failed"));
        assert!(state.sources.is_empty());

        // No temporary file is left behind next to the target.
        let entries: Vec<String> = fs::read_dir(&root)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entries, vec!["blocked".to_string()]);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn state_path_env_override_changes_default_path() {
        let custom = temp_test_dir("env").join("custom-state.json");
        let previous = std::env::var_os(STATE_PATH_ENV);
        std::env::set_var(STATE_PATH_ENV, &custom);
        assert_eq!(AppState::default_state_path(), custom);
        std::env::remove_var(STATE_PATH_ENV);
        assert_eq!(
            AppState::default_state_path(),
            PathBuf::from(DEFAULT_STATE_PATH)
        );
        // Empty override is ignored and falls back to the default.
        std::env::set_var(STATE_PATH_ENV, "");
        assert_eq!(
            AppState::default_state_path(),
            PathBuf::from(DEFAULT_STATE_PATH)
        );
        match previous {
            Some(value) => std::env::set_var(STATE_PATH_ENV, value),
            None => std::env::remove_var(STATE_PATH_ENV),
        }
    }

    #[test]
    fn tick_schedules_fires_due_waiting_channels_once_and_skips_others() {
        let mut state = AppState::new();
        for (name, source) in [
            ("Studio A", "sdi://1"),
            ("Studio B", "sdi://2"),
            ("Studio C", "sdi://3"),
        ] {
            let (status, _) = route(
                &mut state,
                "POST",
                "/api/channels",
                &json!({"name": name, "source": source}).to_string(),
            );
            assert_eq!(status, 201);
        }
        // Channel 2 is already Recording before any schedule is due.
        assert_eq!(route(&mut state, "POST", "/api/channels/2/start", "").0, 200);
        for (channel_id, start_ms, note) in [
            (1, 1000u64, "due"),
            (1, 5000, "future for recording channel"),
            (2, 1000, "recording channel skipped"),
            (3, 2000, "due later"),
        ] {
            let (status, _) = route(
                &mut state,
                "POST",
                "/api/schedules",
                &json!({"channel_id": channel_id, "start_ms": start_ms, "note": note}).to_string(),
            );
            assert_eq!(status, 201);
        }

        assert!(state.tick_schedules(999).is_empty());
        assert_eq!(state.channels.get(1).unwrap().state, ChannelState::Waiting);

        assert_eq!(state.tick_schedules(1000), vec![1]);
        let channel_a = state.channels.get(1).unwrap();
        assert_eq!(channel_a.state, ChannelState::Recording);
        assert!(channel_a.workers.all());
        assert!(state.schedules[0].fired);
        assert!(!state.schedules[1].fired);
        assert!(!state.schedules[2].fired, "recording channel schedule stays unfired");
        assert!(!state.schedules[3].fired);
        assert_eq!(state.channels.get(2).unwrap().state, ChannelState::Recording);
        assert_eq!(state.channels.get(3).unwrap().state, ChannelState::Waiting);

        // No double-fire: the fired schedule and the recording channel are not restarted.
        assert!(state.tick_schedules(1000).is_empty());
        assert_eq!(state.channels.get(1).unwrap().state, ChannelState::Recording);

        assert_eq!(state.tick_schedules(2000), vec![3]);
        assert_eq!(state.channels.get(3).unwrap().state, ChannelState::Recording);
        assert!(state.schedules[3].fired);

        // Future schedule for channel 1 is due at 5000, but channel 1 is no longer Waiting.
        assert!(state.tick_schedules(5000).is_empty());
        assert!(state.tick_schedules(6000).is_empty());
        assert!(!state.schedules[1].fired);
        assert_eq!(state.channels.get(1).unwrap().state, ChannelState::Recording);

        // Two due schedules for the same Waiting channel start it only once.
        let (status, _) = route(
            &mut state,
            "POST",
            "/api/channels",
            r#"{"name":"Studio D","source":"sdi://4"}"#,
        );
        assert_eq!(status, 201);
        for start_ms in [7000u64, 7000] {
            let (status, _) = route(
                &mut state,
                "POST",
                "/api/schedules",
                &json!({"channel_id": 4, "start_ms": start_ms}).to_string(),
            );
            assert_eq!(status, 201);
        }
        assert_eq!(state.tick_schedules(7000), vec![4]);
        assert_eq!(state.channels.get(4).unwrap().state, ChannelState::Recording);
        assert!(state.schedules[4].fired);
        assert!(!state.schedules[5].fired);
        assert!(state.tick_schedules(7000).is_empty());
    }

    #[test]
    fn schedules_tick_route_accepts_optional_now_ms_and_is_listed_as_known_path() {
        let mut state = AppState::new();
        assert_eq!(
            route(
                &mut state,
                "POST",
                "/api/channels",
                r#"{"name":"Tick Studio","source":"sdi://1"}"#,
            )
            .0,
            201
        );
        assert_eq!(
            route(
                &mut state,
                "POST",
                "/api/schedules",
                r#"{"channel_id":1,"start_ms":7000}"#,
            )
            .0,
            201
        );

        let (status, value) = route(&mut state, "POST", "/api/schedules/tick", r#"{"now_ms":6999}"#);
        assert_eq!(status, 200);
        assert_eq!(value["started"], json!([]));
        assert_eq!(value["now_ms"], 6999);

        let (status, value) = route(&mut state, "POST", "/api/schedules/tick", r#"{"now_ms":"7000"}"#);
        assert_eq!(status, 200);
        assert_eq!(value["now_ms"], 7000);
        assert_eq!(value["started"], json!([1]));

        // Repeat tick: already fired, nothing starts.
        let (status, value) = route(&mut state, "POST", "/api/schedules/tick", r#"{"now_ms":7000}"#);
        assert_eq!(status, 200);
        assert_eq!(value["started"], json!([]));

        // Empty body / missing now_ms uses the current epoch milliseconds.
        let (status, value) = route(&mut state, "POST", "/api/schedules/tick", "");
        assert_eq!(status, 200);
        assert_eq!(value["ok"], true);
        assert!(value["now_ms"].as_u64().unwrap() > 1_600_000_000_000);
        assert_eq!(value["started"], json!([]));
        let (status, value) = route(&mut state, "POST", "/api/schedules/tick", "{}");
        assert_eq!(status, 200);
        assert_eq!(value["ok"], true);
        assert_eq!(value["started"], json!([]));

        for bad in [
            "not json",
            "[]",
            r#"{"now_ms":-1}"#,
            r#"{"now_ms":"soon"}"#,
            r#"{"now_ms":1.5}"#,
            r#"{"now_ms":null,"extra":1}"#,
        ] {
            let (status, _) = route(&mut state, "POST", "/api/schedules/tick", bad);
            if bad.contains("null") {
                assert_eq!(status, 200, "null now_ms falls back to current time: {bad:?}");
            } else {
                assert_eq!(status, 400, "bad tick body {bad:?}");
            }
        }

        assert_eq!(route(&mut state, "GET", "/api/schedules/tick", "").0, 405);
        let (_, value) = route(&mut state, "GET", "/api/schedules", "");
        assert_eq!(value["schedules"][0]["fired"], true);
    }

    #[test]
    fn serve_loop_fires_due_schedules_without_blocking_http() {
        let mut state = AppState::new();
        assert_eq!(
            route(
                &mut state,
                "POST",
                "/api/channels",
                r#"{"name":"Loop Studio","source":"sdi://1"}"#,
            )
            .0,
            201
        );
        assert_eq!(
            route(
                &mut state,
                "POST",
                "/api/schedules",
                r#"{"channel_id":1,"start_ms":1,"note":"fire in serve loop"}"#,
            )
            .0,
            201
        );

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            let _ = serve(&mut state, listener);
        });

        // Poll over real HTTP until the non-blocking serve loop has ticked the
        // due schedule (bounded wait so a regression fails instead of hanging).
        let mut fired = false;
        let mut last_body = Value::Null;
        for _ in 0..40 {
            std::thread::sleep(Duration::from_millis(50));
            let raw = send_raw(
                addr,
                &[b"GET /api/channels HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n"],
            );
            let (status, value) = parse_response(&raw);
            assert_eq!(status, 200);
            if value["channels"][0]["state"] == "Recording" {
                fired = true;
                last_body = value;
                break;
            }
        }
        assert!(fired, "serve loop did not fire the due schedule: {last_body}");
        assert_eq!(last_body["channels"][0]["workers"]["program"], true);
        assert_eq!(last_body["channels"][0]["workers"]["encode"], true);
        assert_eq!(last_body["channels"][0]["workers"]["preview"], true);
    }
}
