# OpenCapture Stream architecture

## 1. Purpose and boundaries

OpenCapture Stream is the `stream` product of the OpenCapture suite. This crate (`ocstream`) is a
self-contained product slice built on the Rust standard library, `serde_json`, `chrono`/`chrono-tz`
(plus the `rustls` TLS stack for outbound `https://` push). It provides an own-brand identity, a
channel/worker model with real worker child processes, an output package model with real
ffmpeg-backed materialization, a bounded outbound live publisher, pure configuration validation, a
pure-std SHA-256/HMAC-SHA256/AWS SigV4 signer, a std HTTP/1.1 control API with an embedded Web GUI
dashboard, a WebSocket command server, and a CLI.

Design boundaries for this slice:

- **Own contracts only.** Product/service/install names, JSON shapes, placeholder OIDs and default
  endpoints are defined by OpenCapture. No third-party marks, binaries, SDKs, endpoints or MIB
  object numbers are referenced.
- **No hidden side effects in validation.** Output and SNMP validation only inspect strings.
- **Explicit, bounded network I/O only.** The HTTP/WebSocket servers listen on a caller-supplied
  `TcpListener`; the CLI binds loopback. Outbound network I/O is limited to: (a) the explicit
  `POST /api/outputs/push` route (and push queue), which sends one SigV4-signed path-style HTTP/1.1
  `PUT` to the configured `http://` endpoint over `TcpStream`, or the identical signed request
  bytes over a verified `rustls` TLS 1.2/1.3 session for `https://` endpoints (platform native
  public roots plus an optional extra CA PEM in `OCSTREAM_TLS_CA_FILE`; no verification-disable
  switch or plaintext fallback); and (b) the bounded `/api/live/publish` routes, which spawn
  long-running ffmpeg publishers with explicit argv (no shell) to configured
  RTMP/RTMPS/SRT/RIST/MPEG-TS/UDP/RTP/TCP targets. Inbound TLS listeners for the REST/WebSocket
  server are not implemented.
- **Real local child processes.** `ChannelManager::start` spawns three `ocstream worker` child
  processes (`program`, `encode`, `preview`) through `Command::new(current_exe)`; the manager
  stores their `Child` handles, PIDs and stdin pipes, kills them on `stop`/`complete`/`fail`/
  `remove`/drop, and the children self-exit on stdin EOF if the parent disappears. The worker loop
  performs the ready-line / 500 ms heartbeat / exit lifecycle; it does not capture or encode media.
- **JSON state file + on-disk assets/packages.** Channels, sources, programs, packages (incl.
  variants), encoders (incl. streams), schedules (incl. recurrence event fields), settings,
  outputs (incl. `region`) and SNMP/OID configuration live in `AppState` and are
  persisted as one JSON document (`./data/ocstream-state.json` by default, overridable with
  `OCSTREAM_STATE_PATH`) with atomic temp-file + rename saves after successful mutations.
  Uploaded assets are stored separately as files under `data/assets/`; materialized package files
  are written to `data/packages/<id>/` (override `OCSTREAM_PACKAGE_DIR`); neither is part of the
  state document. There is no Windows service host yet, and `serve` does not import the
  `gen-config` document.

## 2. Module map

| File | Responsibility | Key public API |
|---|---|---|
| `src/lib.rs` | Crate root and re-exports | modules + common types |
| `src/identity.rs` | Product/service/install/spec identity and shared persistence role | `PRODUCT_INFO`, `info()`, `version_string()`, `version_json()`, `PERSISTENCE_SERVICE` |
| `src/channel.rs` | State machine, worker flags, channel operations/metadata, manager with real worker child-process table (`Command::new(current_exe)`), PID-aware worker snapshot, JSON restore/snapshot | `ChannelState`, `Workers`, `WorkerKind`, `Channel`, `ChannelDetails`, `ChannelUpdate`, `ChannelManager` (`with_worker_exe`, `worker_pid`, `reconcile_processes`, `workers_for_channel_json`), `ChannelError` (incl. `WorkerSpawn`), `Channel::from_json`, `ChannelManager::snapshot_json`, `ChannelManager::from_snapshot_json` |
| `src/worker.rs` | Hidden `ocstream worker` child loop: JSON ready line, 500 ms heartbeats, stdin-EOF/broken-pipe/kill exit | `parse_kind()`, `run_worker()`, `HEARTBEAT_INTERVAL` |
| `src/packages.rs` | `PackageType` vocabulary, `Package` + `PackageVariant`, in-memory `PackageStore` (package/variant CRUD, copy, monotonic ids), JSON snapshot, top-level + per-variant materialization: with a readable `source_file` real ffmpeg outputs for HLS, DASH (MPD + `init-stream*.m4s`/`chunk-stream*.m4s` inside the package dir), MP4, MPEG-TS (`<stem>.ts` always), MP3 (`<stem>.mp3`, `libmp3lame` → `libshine` → `mp3` encoder fallback, optional `mp3_encoder`/`audio_bitrate_kbps`) and CMAF (fragmented MP4 HLS + DASH); without a source placeholder files; live/platform types (`Rtmp`/`YouTubeLive`/`FacebookLive`/`Periscope`/`RtmpAzure`) emit only an explicit live-publish destination `descriptor.json` (`media_produced:false`) and refuse when a target is configured; HLS `master.m3u8` with computed/probed `BANDWIDTH`/`RESOLUTION`/`CODECS`; ffmpeg transcodes variants to configured width/height/`video_bitrate_kbps`/`video_codec` (`-vf scale`, `-b:v`, `-c:v`, AAC) with `copy:true`/`transcode:false` remux opt-out, per-variant `source_file` override | `PackageType`, `Package`, `PackageVariant`, `VariantUpdate`, `PackageError`, `PackageStore` (`add_variant`, `update_variant`, `remove_variant`, `copy_variant`, `copy_package`), `PackageUpdate`, `PACKAGE_DIR`, `PACKAGE_DIR_ENV`, `packages_dir()`, `is_live_platform_type()`, `safe_output_stem()`, `is_unknown_encoder_error()`, `hls_playlist()`, `dash_manifest()`, `dash_manifest_for_variant()`, `variant_resolution()`, `variant_video_codec()`, `variant_video_bitrate_kbps()`, `variant_bandwidth_bps()`, `variant_codecs()`, `Package::materialize()`, `Package::materialize_in()`, `Package::hls_master_playlist()` |
| `src/encoders.rs` | Encoder model (`Encoder`, `EncoderStream`), built-in stream presets, real codec/bitrate/audio validation (H.264/HEVC/AV1 + AAC/Opus/MP3/AC-3/audio-only), `EncoderStore` CRUD/copy/streams/snapshot | `Encoder`, `EncoderStream`, `EncoderStore`, `EncoderError`, `StreamPatch`, `presets()`, `preset_by_name()`, `VIDEO_CODECS`, `AUDIO_CODECS` |
| `src/captions.rs` | Caption cue model (`start_ms`, `end_ms`, `text`, optional WebVTT `settings`/`region`/`speaker` and sanitized `style`) and WebVTT (regions/settings/voice tags, `STYLE`/`::cue`/class allowlist) / SRT / SCC (CEA-608 pop-on RCL/EOC/EDM/ENM, direct/roll-up RDC/RU/CR, backspace, mid-row + background colors, special North American and extended Spanish/French/Portuguese/German/Danish characters) / inline / cues-JSON parsers plus SCC (`export_scc`/`export_cea608`), WebVTT and SRT exporters; stored per channel in `caption_cues` | `CaptionCue` (`new`, `with_webvtt_meta`, `with_style`), `parse_captions()`, `parse_timestamp()`, `sanitize_cue_style()`, `export_scc()`, `export_cea608()`, `export_webvtt()`, `export_srt()`, `cues_to_json()`, `cues_from_json()`, `validate_cues()`, `MAX_CUES`, `MAX_CAPTION_BYTES` |
| `src/qr.rs` | Pure-std standards-compliant QR Code (Model 2) byte-mode encoder: ECC levels L/M/Q/H, versions 1..=40 (21x21..177x177), GF(256) Reed-Solomon, block interleaving, function patterns (alignment positions computed for all versions, version info for >= 7), UTF-8 ECI assignment 26 for non-ASCII payloads, 8-mask penalty selection, BCH(15,5) format bits, matrix strings + SVG renderer | `Ecc`, `QrCode`, `QrError`, `encode_text()`, `encode_text_with_ecc()`, `ECC_LEVEL`, `MAX_VERSION`, `MAX_BYTES` |
| `src/outputs.rs` | S3-compatible push/deploy output config shape (incl. configurable `region`, default `us-east-1`) and pure validation | `S3OutputConfig`, `OutputMode`, `OutputConfigError`, `DEFAULT_REGION` |
| `src/sigv4.rs` | Pure-std SHA-256, HMAC-SHA256, AWS URI encoding, AMZ timestamps and AWS Signature Version 4 request signing | `sha256()`, `hmac_sha256()`, `hex_encode()`, `uri_encode()`, `format_amz_date()`, `SigningInput`, `SignedRequest`, `sign_request()`, `signing_key()` |
| `src/s3push.rs` | `S3PushState` push model + built-in path-style SigV4 `PUT` client: `http://` over `TcpStream`, `https://` over verified `rustls` TLS (native public roots + optional `OCSTREAM_TLS_CA_FILE` CA PEM), clear TLS/hostname error classification, retry/failure recording | `S3PushState`, `PushError`, `HttpPushResult`, `put_object()`, `put_object_with_headers()`, `put_manifest()`, `push_file()`, `validate_object_key()`, `build_canonical_uri()`, `TLS_CA_FILE_ENV`, `MAX_PUSH_FILE_BYTES` |
| `src/webhooks.rs` | Persisted outbound event webhook subscriptions (`name`, validated `http://`/`https://` URL, write-only signing secret, event filter, enabled flag, created/updated timestamps, delivery stats), bounded in-memory delivery log (200), per-store lazy background worker with bounded `sync_channel` (256), JSON envelope builder, `X-OCStream-Signature: sha256=<HMAC-SHA256(secret, body)>` signing, plain HTTP + verified `rustls` HTTPS delivery with 5 s timeouts, 3-attempt bounded-backoff retry policy, `PublishEvent` sink adapter | `WebhookStore`, `WebhookCreate`, `WebhookPatch`, `WebhookError`, `WebhookStats`, `KNOWN_EVENTS`, `TEST_EVENT`, `EVENT_*`, `SIGNATURE_HEADER`, `EVENT_HEADER`, `DELIVERY_HEADER`, `TIMESTAMP_HEADER`, `signature_header()`, `build_envelope()`, `format_rfc3339_ms()`, `live_publish_event_sink()`, `MAX_ATTEMPTS`, `RETRY_BACKOFF_MS`, `DELIVERY_TIMEOUT`, `MAX_LOG_ENTRIES`, `MAX_QUEUE`, `MAX_RESPONSE_BYTES`, `MAX_ENVELOPE_BYTES` |
| `src/live_publish.rs` | Bounded outbound ffmpeg live publisher: validated `PublishRequest` (rtmp/rtmps FLV H.264/AAC, optional `tls_ca_file` -> `-ca_file` for rtmps, srt/rist/mpegts/udp/tcp MPEG-TS, rtp `rtp_mpegts`), argv construction with no shell, hwaccel encoder/capacity policy + CPU fallback, concurrent/history bounds, timeout watchdog, bounded stderr tail, job status and stop/cancel/drop child cleanup, terminal event sink (`PublishEvent` completed/failed/stopped emitted from watchdog/refresh/stop/cancel) | `LivePublisher`, `PublishRequest`, `PublishProtocol`, `PublishInput`, `PublishEvent`, `PublishEventSink`, `JobStatus`, `LivePublishError`, `PROTOCOLS`, `TARGET_KEYS`, `configured_target()`, `MAX_JOBS_ENV`, `MAX_HISTORY_ENV`, `MAX_STDERR_BYTES` |
| `src/snmp.rs` | SNMP agent config validation and configurable placeholder OID map | `SnmpAgentConfig`, `OidMap`, `SnmpConfigError`, `PLACEHOLDER_ENTERPRISE_BASE` |
| `src/store.rs` | Source/program stores (incl. program copy and structured rendition editing through `ProgramStore::update`), schedule model with structured recurrence event fields, weekday/month-day anchors, optional IANA `timezone` (chrono-tz DST-aware; spring-forward gaps / fall-back overlaps) with legacy `tz_offset_minutes` fallback, monthly modes `anchor_day` / `nth_weekday` with signed `ordinal` / `all_matching_weekdays`, local occurrence search (overnight windows, month-end clamping, leap years), seven-section settings defaults/merge/validation, safe-name base64 asset storage under `data/assets/`, store snapshots | `SourceStore`, `ProgramStore`, `ScheduledChannel` (event fields incl. `tz_offset_minutes`, `validate_event`, `next_occurrence_after`, `first_occurrence_at_or_after`, `window_end_ms`, `matches_day`, `month_day`), `advance_occurrence()`, `utc_day_of_month()`, `local_day_of_month()`, `MAX_TZ_OFFSET_MINUTES`, `default_settings()`, `merge_settings()`, `decode_base64()`, `list_assets()`, `write_asset()`, `delete_asset()`, `SourceStore::snapshot_json`/`from_snapshot_json`, `ProgramStore::snapshot_json`/`from_snapshot_json`, `ScheduledChannel::from_json` |
| `src/http.rs` | `AppState` + state-file load/save/atomic write, routing (channels incl. preview with `preview_available`/`preview_url` + captions upload/parse/clear, sources, programs incl. copy/conditions/audio-tracks, encoders + streams/presets, packages + variants/preview/materialization + materialize, live publish job list/start/status/stop/cancel, webhook CRUD/test/deliveries/events + event emission, assets, schedules + edit/tick + `tz_offset_minutes`, settings, outputs config + push, import, command, `POST /api/qr` with `ecc`), per-variant materialized artifact serving (`/packages/<id>/variants/<vid>/<file>`), live channel preview serving (`/channels/<id>/live/<file>`), caption route SPA fallback, schedule executor honoring local wall-clock recurrence/weekdays/overnight windows/misses/range bounds, HTTP/1.1 parser/writer, non-blocking polling listener loop | `AppState` (incl. `packages`, `encoders`, `last_push`, runtime `push_queue`, `live_publisher` and `webhooks`), `route()`, `route_http()`, `HttpResponse`, `ResponseBody` (incl. `File`), `serve()`, `handle_connection()`, `AppState::load_or_new`, `save()`, `tick_schedules()`, `apply_schedule_fields()`, `package_status_json()`, `default_state_path()`, `now_epoch_ms()` |
| `src/protocol.rs` | Command protocol handlers for channels (incl. captions), sources, programs + program depth, encoders/streams, packages + variants, schedules (incl. structured `AddSchedule`/`UpdateSchedule`/`UpdateCalendarEvent`), package materialize/preview/status and `GenerateQr`/`CreateQr`, settings/version/auth; extended command dispatch + persistence for every mutating command | `handle_command()`, `extended_command()`, `MUTATING_COMMANDS` (all base + extended mutating commands) |
| `src/ws.rs` | Standalone std-only WebSocket command listener (`serve-ws`) | `serve()`, `serve_shared()` |
| `src/ui.rs` | Embedded Web GUI + standalone preview assets (`include_str!`), content types, asset lookup; locally vendored hls.js 1.7.5 / dash.js 5.3.0 under `ui/vendor/` with license notices in `THIRD_PARTY_NOTICES.md` and `licenses/` | `UiAsset`, `INDEX_HTML`, `APP_JS`, `STYLE_CSS`, `PREVIEW_HLS_HTML`, `PREVIEW_DASH_HTML`, `PREVIEW_JS`, `PREVIEW_PARSE_JS`, `PREVIEW_CSS`, `VENDOR_HLS_JS`, `VENDOR_DASH_JS`, `INDEX`, `APP`, `STYLE`, `PREVIEW_HLS`, `PREVIEW_DASH`, `PREVIEW_SCRIPT`, `PREVIEW_PARSE_SCRIPT`, `PREVIEW_STYLE`, `VENDOR_HLS`, `VENDOR_DASH`, `asset_for()` |
| `src/main.rs` | CLI entry point | `version`, `serve <port>`, `serve-ws <port>`, `gen-config <path>`, hidden `worker --kind program\|encode\|preview --channel <id> [--id <guid>]` |
| `ui/index.html`, `ui/app.js`, `ui/style.css`, `ui/preview-hls.html`, `ui/preview-dash.html`, `ui/preview-parse.js`, `ui/preview.js`, `ui/preview.css` | Handwritten control-room SPA markup (nested Programs editor, Encoder streams/presets, Package variants/preview with standards-compliant QR canvas + ECC selector, caption track SCC/WebVTT import/timeline dialog with styled overlay + live HLS preview binding, captioning screen, structured schedule event editor sending local timezone offset, English/zh-Hant dictionary + dynamic rewrite rules incl. common errors/statuses, persistent `localStorage` session fallback), vanilla JS and CSS, plus shared pure-JS HLS/DASH manifest parsers (`OCPreviewParse`: HLS `EXT-X-MEDIA` alternate renditions; DASH BaseURL/SegmentTemplate/Timeline/SegmentList/SegmentBase/multi-Period/DRM) and the two standalone preview pages with parsed details/segment/variant/period fallback (no external assets) | - |
| `tests/ui_features_test.rs`, `tests/followup_test.rs`, `tests/followup2_test.rs`, `tests/preview_parse_test.js` | Integration coverage for program depth routes, encoders/streams, package variants/preview/materialization/artifact serving, preview pages, caption route, structured recurring schedules; follow-up coverage for weekday/time-window recurrence, per-variant materialization + source_file fallback, QR endpoint, caption upload/preview and extended protocol commands + persistence; final follow-up coverage for timezone recurrence, monthly weekday filters, all-ECC/version-40 QR + UTF-8 ECI, SCC + WebVTT metadata captions + live channel preview route, variant ladder transcode checks, structured schedule/package protocol commands and Node-run preview parser fixtures | - |
| `tests/webhooks_test.rs` | Webhook subscription CRUD/redaction/validation/state round-trip, local HTTP and HTTPS (`rustls` + `rcgen` CA) delivery receivers, signature/envelope/retry-policy assertions, bounded log, and real action-triggered events (channels, package materialization, live publish lifecycle) | - |
| `tests/cli.rs` | Binary-level CLI integration tests | – |
| `tests/workers_test.rs` | Real worker child-process, `serve` and `serve-ws` CLI integration tests | - |
| `tests/packages_test.rs` | Package routes/CRUD/materialization/persistence/protocol integration tests | - |
| `tests/push_test.rs` | SigV4 HTTP push route integration tests against a local mock S3 TCP server | - |
| `tests/tls_push_test.rs` | Real loopback `rustls` TLS server + `rcgen` test CA: trusted `https://` push (path/headers/body/SigV4), untrusted chain and hostname mismatch rejection, missing/invalid `OCSTREAM_TLS_CA_FILE` validation, push route over HTTPS and 502 mapping | - |
| `tests/media_outputs_test.rs` | Real ffmpeg materialization for TS/MP3 (with encoder fallback)/CMAF plus HLS/DASH/MP4, magic-byte/box structure/ffprobe/decode verification, route status/serving, live platform descriptor honesty and target refusal | - |
| `tests/live_publish_test.rs` | `/api/live/publish` validation/error mapping; real loopback publishing over RTMP (local ffmpeg listener, FLV), RTMPS (in-process `rustls` TLS 1.3 terminator with ephemeral `rcgen` CA via `tls_ca_file` in front of an ffmpeg RTMP receiver, FLV), SRT (libsrt listener, MPEG-TS), RIST (ffmpeg librist listener `rist://@127.0.0.1:<port>`, probeable H.264/AAC MPEG-TS, API stop), UDP/TCP (ffmpeg receivers), RTP (UDP socket RTP v2/PT 33 + reconstructed MPEG-TS), and timeout watchdog cleanup | - |

Dependency graph (all arrows point from higher-level modules to lower-level ones):

```
main.rs ──> http.rs ──> channel.rs
   │           ├──────> identity.rs
   │           ├──────> outputs.rs
   │           ├──────> snmp.rs
   │           ├──────> store.rs (sources/programs/schedules/settings/assets)
   │           ├──────> protocol.rs
   │           └──────> ui.rs (embedded ui/* assets via include_str!)
   └──────────────────> identity.rs, outputs.rs, snmp.rs, ws.rs (──> http.rs)
```

There is no runtime I/O in `identity`, `outputs`, `sigv4`, `snmp` or `ui`; `ui.rs` only embeds
static text at compile time. File, socket and process I/O live in `main.rs`, `http.rs`,
`s3push.rs` (outbound HTTP/HTTPS `PUT` only), `live_publish.rs` (bounded outbound ffmpeg publish
children), `store.rs` (assets under `data/assets/`), `packages.rs` (ffmpeg materialization under
`data/packages/`) and `channel.rs` (spawning/killing real `ocstream worker` children via
`std::process::Command`). Runtime state (channels, sources, programs, packages, schedules incl.
`fired`, `next_schedule_id`, settings, outputs incl. `region`, SNMP and OID configuration) is
persisted by `http.rs` to a JSON state file; asset bytes and materialized package files are stored
separately under `data/assets/` and `data/packages/`, and the transient `last_push` result, push
queue tracker and live publisher jobs are runtime-only, so none of those are embedded in the state
document.

## 3. Identity (LV-ID-01, LV-SVC-01)

`identity::ProductInfo` mirrors the OpenCapture suite bundle manifest for id `stream`:

| Field | Value |
|---|---|
| `id` | `stream` |
| `display_name` | `OpenCapture Stream` |
| `service_name` | `OpenCapture Stream Service` |
| `exe_name` | `ocstream.exe` |
| `install_dir` | `Stream Server` |
| `spec_ref` | `cleanroom-spec/local design notes` |
| `requirement_prefix` | `LV-` |
| `persistence_service` | `OpenCapture Persistence Service` |
| `version` | `env!("CARGO_PKG_VERSION")` |

`ProductInfo::validate()` enforces non-empty fields, OpenCapture branding for product and service
names, distinction between the product service and the shared persistence role, a
`cleanroom-spec/` reference, and a hyphen-terminated requirement prefix.

Version surfaces use the same own version:

- CLI `ocstream version` → `OpenCapture Stream <version>`.
- `GET /api/version` → `{"id":"stream","name":"OpenCapture Stream","version":"<version>"}`.

## 4. Channel and worker model (LV-SVC-02)

### 4.1 States and legal transitions

`ChannelState::transition` is the single gate for state changes:

| From | Legal next states |
|---|---|
| `Waiting` | `Queued`, `Failed` |
| `Queued` | `Recording`, `Failed` |
| `Recording` | `Pending`, `Failed` |
| `Pending` | `Complete`, `Failed` |
| `Complete` | none (terminal) |
| `Failed` | none (terminal) |

Any other pair returns `ChannelError::IllegalTransition { from, to }` and leaves the state
unchanged. `ChannelState::as_str()` emits PascalCase names; `ChannelState::parse` accepts any
case and surrounding whitespace for configuration/UI boundaries.

### 4.2 Channel operations and worker flags

A `Channel` stores `id`, `name`, `source`, `state`, `Workers { program, encode, preview }`, and the
optional metadata `description`, `program`, `video_stream`, `audio_stream`, `captioning`,
`package`, `outputs` (all default to empty string / `false`, included in `to_json`). `Workers::spawn(kind)` and `Workers::exit(kind)` model worker process start/exit; `Channel`
orchestrates them so the flags always describe the lifecycle state produced by the public
operations:

| Operation | Precondition | Transition(s) | Worker actions | Resulting workers (`program`,`encode`,`preview`) |
|---|---|---|---|---|
| `Channel::new` / `ChannelManager::create` | non-empty trimmed name/source for manager | none | none | `false, false, false` in `Waiting` |
| `start` | `Waiting` | `Waiting -> Queued -> Recording` | spawn all three while `Queued` | `true, true, true` |
| `stop` | `Recording` | `Recording -> Pending` | exit `program` and `preview`; `encode` remains | `false, true, false` |
| `complete` | `Pending` | `Pending -> Complete` | exit `encode`, clear all | `false, false, false` |
| `fail` | any non-terminal | `* -> Failed` | exit all | `false, false, false` |

A failed precondition changes nothing: state and workers stay as they were. `start` is
synchronous, so `Queued` is a modeled intermediate state inside `start` rather than an externally
observable REST state. `Channel::fail` exists for the model and manager; there is no HTTP fail
route in this slice.

`Channel` itself remains a pure state/flag model (its methods update state and flags only).
`ChannelManager` wraps a `Vec<Channel>`, a monotonically increasing `next_id` starting at 1, a
shared `Arc<ProcessTable>` and an optional worker-executable override. It exposes `create`,
`create_with_details`, `update`, `list`, `get`, `start`, `stop`, `complete`, `fail`, `remove`,
`reconcile_processes`, `worker_pid`, `with_worker_exe`, `set_worker_exe`, and `workers_json`.
Missing ids produce `ChannelError::NotFound(id)`. `update` validates name/source before mutating
and leaves the channel untouched on invalid input.

### 4.3 Real worker child processes (LV-Q-04)

- **Spawn (`ChannelManager::start`):** after verifying the `Waiting -> Queued` transition is legal,
  the manager spawns three real children with `Command::new(&exe)` where `exe` is
  `std::env::current_exe()` by default (or the path set through `with_worker_exe`, used by tests to
  point at the built `ocstream` binary). Arguments are
  `worker --kind <program|encode|preview> --channel <id> --id <guid-shaped session id>`, with
  stdin piped and stdout/stderr null. Each `WorkerProc` stores the `Child` handle, `pid = child.id()`
  and the piped `ChildStdin`; entries are keyed by `(channel id, WorkerKind)` in the shared
  `ProcessTable`. Only then does `channel.start()` flip flags and enter `Recording`.
- **Spawn failure:** if any child fails to spawn, children already spawned for that attempt are
  killed and reaped, the channel transitions `Waiting -> Queued -> Failed` with no workers running,
  and `ChannelError::WorkerSpawn(message)` is returned (HTTP `500`).
- **Lifecycle kills:** `stop` calls `channel.stop()` then kills/reaps the `program` and `preview`
  children, leaving `encode` alive; `complete` kills/reaps `encode`; `fail` and `remove` kill every
  child of the channel. Kill is idempotent (`Child::kill` + `Child::wait`).
- **Drop / no orphans:** the process table is shared across clones and its `Drop` kills and reaps
  every remaining child when the last clone is dropped. Because children hold a piped stdin whose
  write end lives only in the parent, a crashed or hard-killed parent closes the pipe; the worker's
  stdin reader thread observes EOF and the worker exits within one 25 ms poll slice. `serve` CLI
  tests hard-kill the server process and verify all worker OS PIDs disappear.
- **Rollback reconciliation:** `route()` and `protocol::handle_command` clone `AppState` before a
  state-file save. The clone shares the process table, so after a failed save rolls back to the
  backup snapshot, `reconcile_processes()` kills any child whose channel worker flag is not
  `true` in the restored state.
- **Worker loop (`src/worker.rs`):** prints one JSON `ready` line (`event`, `pid`, `kind`,
  `channel`, `id`, `ts_ms`) and flushes stdout, then emits one JSON `heartbeat` line every 500 ms
  (`seq` increments from 1). It exits with code 0 and an `exit` line (`"reason":"stdin_eof"`) when
  the stdin reader sees EOF, exits immediately if writing stdout fails (broken pipe), and is
  terminated by the OS default action on SIGTERM / `Child::kill`. Malformed CLI arguments exit 64;
  the command is intentionally hidden from `--help`/usage.
- **Visibility:** `workers_json()` emits one row per channel and `WorkerKind` (`program`, `encode`,
  `preview`) regardless of running state: `{"channel_id","channel_name","kind","running","pid"}`.
  `pid` is the OS process id while the worker is running and alive; a running flag whose child has
  exited on its own is reaped and reported with `pid: null`. `active` and `total` counts are
  unchanged. Channel JSON objects stay unchanged; channel `start`/`stop`/`complete` replies include
  a top-level `"workers"` array of these rows (`workers_for_channel_json`) alongside `channel`.

## 5. HTTP server and routing

### 5.1 State

`http::AppState` owns:

- `channels: ChannelManager` (initially empty);
- `outputs: S3OutputConfig` (`Default`: localhost placeholder, mode `push`);
- `snmp: SnmpAgentConfig` (`Default`: disabled, community `opencapture`, no trap destination);
- `oids: OidMap` (`Default`: clean-room placeholder);
- `sources: SourceStore`, `programs: ProgramStore`, `packages: PackageStore` (empty, monotonic ids
  from 1);
- `last_push: Option<S3PushState>` (runtime-only record of the most recent
  `POST /api/outputs/push` attempt; `None` initially and after state reload);
- `schedules: Vec<ScheduledChannel>` plus `next_schedule_id`;
- `settings: Value` initialized with `store::default_settings()`;
- `state_path: Option<PathBuf>` — `None` for an in-memory-only `AppState::new()`/`default()`;
  `AppState::load_or_new(path)` and `with_state_path(path)` bind a state file. `state_path()` reads it.

Assets are not held in memory; `GET/POST/DELETE /api/assets` operate on `data/assets/` through
`store.rs` helpers.

`route()` is the JSON API entry point over `(&mut AppState, method, path, body)` returning
`(status, serde_json::Value)`. It wraps the pure `route_inner()` dispatch: for mutating methods
(`POST`/`PUT`/`DELETE`, except `/api/command`, which persists inside the protocol handler, and
`/api/assets*`, which only touch files), a successful (`2xx`) response triggers `state.save()`.
On save failure the pre-request snapshot cloned before dispatch is restored and the result becomes
`500 {"error":"state save failed: ..."}`. `POST /api/schedules/tick` only saves when at least one
channel started. When `state_path` is `None` (plain `AppState::new()`), `save()` is a no-op and no
files are touched, so unit tests and embedders stay in memory.

`route_http()` is the full router used by `handle_connection()`: it resolves the embedded
GUI asset paths first and otherwise delegates to `route()`, returning an `HttpResponse` whose body
is either `ResponseBody::Json(Value)` or `ResponseBody::Asset(UiAsset)`.

### 5.1.1 State persistence

- **Path:** `AppState::default_state_path()` returns `$OCSTREAM_STATE_PATH` when set and non-empty,
  otherwise `./data/ocstream-state.json` relative to the working directory (`DEFAULT_STATE_PATH`).
- **Document:** `to_persist_json()` emits `format_version` (`1`), `channels`
  (`{"next_id","items"}`), `sources` (`{"next_id","items"}`), `programs` (`{"next_id","items"}`),
  `packages` (`{"next_id","items"}`, each item `{"id","name","package_type","channel_id","config"}`),
  `schedules` (`id`, `channel_id`, `start_ms`, `note`, `fired`, `recurrence`, `weekdays`,
  `month_day`, `tz_offset_minutes`, `end_ms`, `range_start_ms`, `range_end_ms`, `time_start`,
  `time_end`, `title`), `next_schedule_id`, `settings`,
  `outputs` (incl. `region`), `snmp`, `oids`, `users`, `auth` and `webhooks`
  (`{"next_id","items"}`, each item carrying the signing secret and delivery `stats`; the state
  file is the only persisted place the secret appears). It contains no asset bytes, materialized
  package files, transient push state, live publish jobs or the webhook delivery log/queue.
  `from_persist_json()` validates every section: channels and
  stores parse their saved ids, states, workers, package types and next ids (next id is at least
  max existing id + 1 / max schedule id + 1); duplicate ids, schedules pointing at missing
  channels, invalid settings, invalid outputs, unknown package types and unsupported
  `format_version` are rejected. Unknown fields at any object level are ignored; a missing
  schedule `fired` defaults to `false`. For backward compatibility a missing `packages` section
  loads as an empty package store, a missing `webhooks` section loads as an empty
  `WebhookStore` (next id 1) and a missing `outputs.region` defaults to `us-east-1`. Because
  `WebhookStore` is a shared `Arc<Mutex<..>>` handle, `route_with_token` also snapshots the
  persisted subscriptions separately and restores them on a failed state save.
- **Load:** `AppState::load_or_new(path)` returns defaults bound to `path` when the file does not
  exist. An existing file is read and parsed; read errors, malformed JSON or invalid state return
  `Err(String)` and the file is never modified. `serve`/`serve-ws` call this before binding and
  exit `1` with an error line when loading fails.
- **Save:** `save()` serializes pretty JSON with a trailing newline, creates missing parent
  directories, writes a sibling temp file `.<name>.tmp-<pid>-<nanos>`, calls `sync_all`, and
  renames it over the target (retrying `PermissionDenied` briefly on Windows). On failure the temp
  file is removed and any previous target file remains intact. `None` state path is a no-op `Ok(())`.
- **Mutation coverage:** channel create/update/start/stop/complete, source/program/package/schedule
  CRUD, settings, outputs, config import, schedule tick that started a channel, and successful
  mutating protocol commands (`MUTATING_COMMANDS` in `protocol.rs`: Add/Update/Remove/Copy/Set
  variants for channels, sources, programs + depth entities, encoders + streams, packages +
  variants, schedules incl. `UpdateSchedule`/`UpdateCalendarEvent`, and `SetChannelCaptions`;
  see the constant for the exact list). Package materialization, asset uploads/deletes,
  GET routes and `POST /api/outputs/push` (runtime `last_push` only) do not rewrite the state file. Protocol commands persist through `protocol::handle_command`, which clones a
  backup when a path is bound, saves on success (reply without `data.Description`) and on failure
  rolls back and returns an error envelope with `data.Description: "state save failed: ..."`.
  This applies to `POST /api/command` and both WebSocket server modes.

### 5.1.2 Schedule executor

`AppState::tick_schedules(now_ms)` scans due schedules (`fired == false`, `start_ms <= now_ms`) in
order. Recurring occurrences are normalized to their local wall-clock time-of-day (`time_start`
when set) in the schedule's timezone (`now/start` shifted by persisted `tz_offset_minutes` east of
UTC; legacy schedules default to `0`), weekdays and month-day matching use the local calendar day,
and `time_end` is evaluated on the same local wall clock, wrapping past local midnight when the end
is at or before the start (overnight windows). For `monthly` recurrence `weekdays` acts as an
additional filter on the anchor day (`month_day`, clamped to month end): months whose anchor falls
on another weekday are skipped. Non-matching recurrence days/weekdays are skipped forward,
`range_start_ms` skips earlier occurrences, and occurrences whose local `time_start`..`time_end`
window already closed by `now_ms` are treated as missed: they advance to the next matching
occurrence (honoring `weekdays`, month-end-anchored `monthly`, `end_ms` and `range_end_ms`) or
become fired when exhausted, without starting the channel. For a remaining due occurrence whose channel exists and is in `Waiting`, it
calls `ChannelManager::start` (`Waiting -> Queued -> Recording`, spawning all three workers) and
records the channel id. A one-off schedule (`recurrence == "once"`) sets `fired = true` and never
fires again; a recurring schedule advances `start_ms` to the next matching occurrence via
`next_occurrence_after(now_ms)` (local calendar arithmetic using the stored timezone offset, anchor
day preserved) and stays unfired, or sets `fired = true` without moving `start_ms` once the `end_ms` /
`range_end_ms` bound would be exceeded. Channels in any other state (for example `Recording`) are
skipped and their schedules stay unfired; two due schedules for the same `Waiting` channel start
it once (the second then sees `Recording` and is skipped). Returns started channel ids in schedule
order.

`http::serve(state, listener)` sets the listener non-blocking. Each loop iteration calls
`tick_schedules(now_epoch_ms())` (saving the state and logging to stderr if a started channel could
not be persisted), then accepts one pending connection and switches that stream back to blocking
mode for `handle_connection`, or on `WouldBlock` sleeps `SERVE_POLL_INTERVAL` (200 ms) before
polling again. `POST /api/schedules/tick` exposes the same executor with an optional
`{"now_ms": <non-negative integer>}` body (empty body, `{}`, `null` or omitted `now_ms` use the
current epoch milliseconds) and returns `{"ok":true,"now_ms":N,"started":[channel ids]}`; invalid
`now_ms` is `400` and non-POST is `405`.

### 5.2 Routing table and status mapping

| Request | Handler behavior | Status |
|---|---|---|
| `GET /health` | Own liveness document | 200 |
| `GET /api/version` | `identity::version_json()` | 200 |
| `GET /api/channels` | Channel JSON array in creation order | 200 |
| `POST /api/channels` | Parse JSON object; require string `name` and `source`, accept optional metadata (`description`, `program`, `video_stream`, `audio_stream`, `captioning`, `package`, `outputs`); trim and create | 201; 400 on bad input |
| `PUT /api/channels/{id}` | Partial update of channel fields; validates before mutating | 200; 400 bad id/field; 404 missing |
| `POST /api/channels/{id}/start\|stop\|complete` | Parse u32 id; apply matching manager operation (real worker child spawn/kill); return `{"ok":true,"state":...,"channel":...,"workers":[{kind,running,pid}...]}` | 200; 400 bad id; 404 missing channel; 409 illegal transition; 500 worker spawn failure |
| `GET /api/workers` | `ChannelManager::workers_json()` (rows include live `pid` or `null`) | 200 |
| `GET/POST /api/sources`, `PUT/DELETE /api/sources/{id}` | Source CRUD; kinds `SDI/TS/RTMP/SRT/NDI/ST2110`; `url`/`config` optional | 200/201; 400 bad input; 404 missing |
| `GET/POST /api/programs`, `PUT/DELETE /api/programs/{id}` | Program CRUD; `description` string, `renditions` JSON array | 200/201; 400 bad input; 404 missing |
| `GET/POST /api/packages`, `GET/PUT/DELETE /api/packages/{id}` | Package CRUD; `name` non-empty, `package_type` one of the 11 lowercase strings, optional `channel_id` (positive int or null), `config` JSON object; JSON `{"id","name","package_type","channel_id","config"}` | 200/201; 400 bad input; 404 missing; 405 wrong method |
| `POST /api/packages/{id}/materialize` | With a readable `source_file` run ffmpeg for real HLS/DASH/MP4/TS/MP3/CMAF outputs under `packages_dir()/<id>/` (plus per-variant dirs and HLS `master.m3u8`); without a source write minimal placeholders (HLS `index.m3u8` + 188-byte `seg000000.ts`, DASH `manifest.mpd`, other types `descriptor.json`); live/platform types emit only an explicit destination `descriptor.json` (`media_produced:false`) when untargeted and refuse when a target is configured; returns `{"ok","id","package_type","directory","files","written","package"}` | 200; 400 bad id; 404 missing; 500 write/ffmpeg error or targeted live/platform type refusal |
| `GET/POST /api/live/publish`, `GET /api/live/publish/{id}`, `POST /api/live/publish/{id}/{stop\|cancel}` | List jobs/limits/protocols, start a validated bounded ffmpeg publish job (explicit argv, no shell, hwaccel capacity/encoder policy, timeout watchdog, bounded stderr tail; optional `tls_ca_file` for `rtmps` becomes `-ca_file <path>` before the target), read one job status, graceful stop (`q` on stdin then kill/reap) or immediate cancel; emits `live.publish.started` on accept and `live.publish.failed` on validation/start failures, while terminal completed/failed/stopped events come from the publisher's `PublishEventSink` | 200/201; 400 validation or unknown package reference; 404 unknown job; 429 capacity/concurrency bound; 500 spawn failure |
| `GET/POST /api/webhooks`, `GET/PUT/DELETE /api/webhooks/{id}` | List redacted subscriptions + known event names/bounds; create (`name`, `url`, `secret`, optional `events`/`enabled`); read/partial-update (omitted/blank `secret` preserved)/delete one redacted subscription. Signing secrets never appear in responses. Persisted in the `webhooks` state section; mutations save/rollback with the rest of `AppState` | 200/201; 400 invalid id/name/url/secret/events/enabled; 404 missing; 405 wrong method or update/delete of reserved `events`/`deliveries` |
| `POST /api/webhooks/{id}/test`, `GET /api/webhooks/deliveries` (+ `/{id}/deliveries`), `GET /api/webhooks/events` | Enqueue a signed `webhook.test` delivery for any existing hook (returns 202 with delivery/event ids and envelope) served asynchronously by the background worker; read newest-first bounded delivery history (`?limit=1..=200`, default 50) filtered per hook; list known event types and header names | 200/202; 400 bad id or limit; 404 unknown webhook |
| `POST /api/outputs/push` | Validate `file_name`, optional `object`/`s3_path`, `compress_manifest`, exactly one of `content_base64`/`path`; validate outputs; run `s3push::push_file` (SigV4 path-style `PUT` to `http://endpoint/bucket/key` via `TcpStream` or verified-TLS `https://` via `rustls` with `OCSTREAM_TLS_CA_FILE` optional extra CA); record `S3PushState` in `AppState.last_push`; return `{"ok":true,"file_name","push","result"}` | 200; 400 validation or invalid CA file; 413 path file > 64 MiB; 502 transport/protocol/TLS/non-2xx error |
| `GET/POST /api/assets`, `DELETE /api/assets/{name}` | List `data/assets/`, decode standard base64 and write validated name (decoded cap 5 MiB), delete by name | 200/201; 400 bad name/base64; 404 missing; 413 too large |
| `GET/POST /api/schedules`, `DELETE /api/schedules/{id}` | List/create/delete scheduled activations; `channel_id` must exist, `start_ms` non-negative integer, `note` optional string; objects include `fired` (new schedules `false`) | 200/201; 400 bad input; 404 missing channel/schedule |
| `POST /api/schedules/tick` | Run `AppState::tick_schedules(now_ms)`; optional `{"now_ms": N}` (empty body/`null`/omitted = current epoch ms); returns `{"ok":true,"now_ms":N,"started":[channel ids]}` | 200; 400 invalid body/`now_ms`; 405 non-POST |
| `GET/POST /api/settings` | Return seven-section settings; merge partial patch (direct or wrapped in `settings`) and validate; invalid patches leave state unchanged | 200; 400 invalid patch |
| `GET /api/outputs/config` | `{"outputs": state.outputs.to_json()}` | 200 |
| `PUT/POST /api/outputs/config` | Parse outputs object (or `{"outputs":...}`), validate via `S3OutputConfig::from_json` + `validate`, store on `AppState.outputs`; a missing `region` key keeps the current region, missing `region` in imports/legacy docs defaults to `us-east-1` | 200; 400 invalid config |
| `POST /api/config/import` | Clone state, validate/apply `outputs`, `settings`, `sources`, `programs`, `schedules` (sources/programs/schedules replace with sequential ids; settings merge), commit only if all succeed | 200; 400 invalid/empty |
| `POST /api/command` | Run `protocol::handle_command` on the body (see protocol module) | 200; 400 empty body |
| `GET /api/snmp` | `{"snmp","snmp_oids","valid","error"}` from `AppState` with combined validation | 200 |
| `GET /` (and `/index.html`) | Embedded `ui/index.html` (`text/html; charset=utf-8`) via `route_http()` | 200 |
| `GET /ui/app.js` | Embedded `ui/app.js` (`text/javascript; charset=utf-8`) via `route_http()` | 200 |
| `GET /ui/style.css` | Embedded `ui/style.css` (`text/css; charset=utf-8`) via `route_http()` | 200 |
| Unknown path/action | `{"error":"not found"}` | 404 |
| Known path, wrong method (JSON or asset route) | `{"error":"method not allowed"}` | 405 |

Path matching strips the query string and trims leading/trailing `/`. For JSON routes it then
splits segments and compares them; channel names and sources are trimmed and required to be
non-empty, with the manager as the single validation point. Action routes ignore any body. Asset
lookup in `route_http()` normalizes the root path to an empty segment list so `[]`, `["index.html"]`,
`["ui","app.js"]` and `["ui","style.css"]` map to the three embedded assets; everything else falls
through to `route()`. `route()` itself stays JSON-only and reports asset paths as 404.

### 5.3 Request parsing and response writing

`handle_connection(stream, state)` processes one request and closes the connection:

1. Set read/write timeouts (`READ_TIMEOUT`, `WRITE_TIMEOUT`, 10 s each).
2. `read_request`:
   - read chunks until `\r\n\r\n`, failing with 413 if the header block exceeds 64 KiB
     (`MAX_HEADER_BYTES`);
   - parse `METHOD SP TARGET SP VERSION`; require uppercase method token, target starting with
     `/`, and version `HTTP/1.1` or `HTTP/1.0`;
   - scan headers case-insensitively for `Content-Length` (digits only, identical duplicates
     allowed, conflicting duplicates rejected) and reject any `Transfer-Encoding`;
   - reject declared body lengths above 8 MiB (`MAX_BODY_BYTES`, sized for a maximal base64 asset
     envelope) with 413 before reading the body; `store::ASSET_MAX_BYTES` caps decoded assets at
     5 MiB with 413;
   - take any body bytes already buffered after the header terminator, truncate to
     `Content-Length` (one request per connection), and `read_exact` the remainder if needed;
   - require UTF-8 body and headers, then return `Request { method, target, body }`.
3. Call `route_http(state, &request.method, &request.target, &request.body)`.
4. Write the response:
   - JSON bodies are serialized and sent as:

     ```http
     HTTP/1.1 <status> <reason>\r\n
     Content-Type: application/json; charset=utf-8\r\n
     Content-Length: <body byte length>\r\n
     Cache-Control: no-store\r\n
     Connection: close\r\n
     \r\n
     <JSON body>
     ```

   - Embedded GUI assets are sent as:

     ```http
     HTTP/1.1 200 OK\r\n
     Content-Type: <asset content type>\r\n
     Content-Length: <body byte length>\r\n
     Cache-Control: no-cache\r\n
     X-Content-Type-Options: nosniff\r\n
     Referrer-Policy: no-referrer\r\n
     Content-Security-Policy: default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' data:; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'\r\n
     Connection: close\r\n
     \r\n
     <asset body>
     ```

5. Map parse failures to JSON error responses (400 for malformed/incomplete requests, 413 for
   size limits). IO timeouts/resets mid-request simply close the connection.

`serve(state, listener)` accepts connections sequentially and preserves `state` across them.
Connections are handled one at a time on the calling thread; there are no inbound TLS listeners,
keep-alive, chunked bodies, or HTTP/2 in this slice. Optional token authentication
(`require_api_token`) and server-side login sessions are implemented in `users.rs`/`http.rs`;
inbound TLS listeners remain a documented remaining gap, while outbound `https://` S3 push uses
verified `rustls` TLS.

### 5.4 Embedded Web GUI (`ui.rs` + `ui/`)

`ui.rs` embeds `ui/index.html`, `ui/app.js` and `ui/style.css` with `include_str!` as `UiAsset`
values (`path`, `content_type`, `body`). The browser loads `GET /`, then `/ui/style.css` and
`/ui/app.js`; the script performs same-origin `fetch` calls only (`/health`, `/api/version`,
`/api/channels`, `/api/workers`, `/api/outputs/config`, `/api/snmp`, `/api/sources`,
`/api/programs`, `/api/assets`, `/api/schedules`, `/api/settings`) and writes through the
corresponding same-origin CRUD/update routes. It never contacts an external origin. The layout and
navigation align with the reference streaming service SPA structure in
`cleanroom-spec/evidence/livestream-ui-screens.md` using own branding, visuals and generic
screen/panel/field labels only.

**Auth gate and routing.** The document starts on the brand-only Sign In view (`#/signin`).
Sign In uses `POST /api/login` when the user store is non-empty (PBKDF2 verification, expiring
server-side session token sent in the `token` header; 8 h or 7 days with Remember Me) and falls
back to the local demo gate (`admin` + any non-empty password) while the store is empty. The
signed-in session is kept in `sessionStorage` and mirrored to `localStorage` so a new tab opened
directly on `/live/captions/...` restores the session and lands on the captioning screen;
`Remember Me` extends the session expiry and remembers the account name. Signing in navigates to
the intended pending `#/live/*` route (or `#/live/sources`); signed-out access to any `#/live/*`
hash redirects to `#/signin` while retaining the pending route. `Log Out` calls `POST /api/logout`
and clears both session stores; expired/rejected tokens trigger the same sign-out path.
`applyRoute()` maps `ROUTES` to the seven screen sections and
toggles `hidden`; `showScreen()` updates the active `.nav-link` and the document title. The
`/live/captions/{machine}/{id}` pathname is mapped onto `#/live/captions/{machine}/{id}` on load.

**Shell.** Top bar: own logo, product/service/version, ON AIR tally, live worker badge, connection
pill, account menu (`Change Password`, `Log Out`) and overflow menu (`Export Configuration`,
`Import Configuration`, `Upload Assets`, `Settings`, `Download System Logs`, `About`). Left nav:
`Sources`, `Programs`, `Encoders`, `Packages`, `Channels` in workflow order, then a Diagnostics
group with `Workers`, `SNMP` and `Protocol Console` (opens the command console drawer).

| Screen / dialog | Data source | Notes |
|---|---|---|
| Sources | `/api/sources` (GET/POST/PUT/DELETE) | Real CRUD list + `Configure Source` form (Name, Kind SDI/TS/RTMP/SRT/NDI/ST2110, URL, JSON config), selected-source detail, `Source Statistics`, descriptor preview, remove; `Audio Tracks` / `Text Tracks` lists are stored in `config.audio_tracks` / `config.text_tracks` and updated with PUT |
| Programs | `/api/programs` (GET/POST/PUT/DELETE) + `/api/assets` | Real CRUD list + `Configure Program` form (Name, Description, comma-separated Renditions), structure tree, remove, and `Materials` panel backed by the asset list with `Browse` opening the assets dialog |
| Encoders | `/api/workers`, `/api/channels` | Live Active/Idle/Slots counts and grouped worker rows plus encoder stream list/detail and live `Streams` table (stream, source, program, state) with `Add a new stream.`, `Custom Stream`, `Open` and `Configure` actions |
| Packages / Outputs | `/api/outputs/config` (GET/PUT) | Live Mode/Bucket/Endpoint/Access key/Secret key (hidden), validation status, edit/validate/reset form with `Save` sending PUT (stored via `outputs.rs` validation; server errors shown), `Preview Package` resolved-target summary including variant files, master playlist and a standards-compliant QR code with an L/M/Q/H error-correction selector, and `S3 Push state hints` |
| Channels | `/api/channels`, `POST /api/channels`, `PUT /api/channels/{id}`, `POST /api/channels/{id}/{start\|stop\|complete}` | Channel list/detail with legal-only lifecycle actions, `Configure Channel` create + edit dialog (all metadata fields enabled), `Schedule Channel Activation`, live `Program` tab and `Packages` tab with configured output/preview |
| Workers, SNMP | `/api/workers`, `/api/snmp` | Diagnostics copies of the workers panel and SNMP panel (SNMP also embedded in Settings → Advanced); a 404 on `/api/snmp` shows "route absent" |
| Settings | `/api/settings` (GET/POST), `/api/webhooks*` (GET/POST/PUT/DELETE, test, deliveries) | Eight editable tabs: Network Configuration (interface/ports + reference port map), External Resources (draft list + asset Browse), Notifications, Webhooks (subscription form with name/URL/write-only secret/enabled/event checkboxes, subscription list with Edit/Test delivery/Remove and persisted stats, Recent deliveries table with status/attempts/HTTP/detail and Refresh, backed by `/api/webhooks*`; English + `zh-Hant` strings), Thumbnails, Social Media Accounts (draft list), Audio Descriptions (draft list), Advanced (log level/debug, live SNMP, console/screen shortcuts). Save validates and posts the complete seven-section settings document; the Webhooks tab uses its own CRUD routes; no demo-only behavior |
| Schedule Channel Activation / Configure Channel Event | `/api/schedules` (GET/POST/DELETE) | Clickable month calendar with schedule markers and selected-day note, quick add form (channel/date/time/note), live `Scheduled Streams` list with Delete, and a functional Configure Channel Event dialog (channel, Start/End, Title, Schedule repeat, Weekdays, Event Time, Range) that validates ranges, sends structured recurrence fields and `tz_offset_minutes` derived from the browser timezone offset, and displays the offset label for non-UTC schedules |
| Assets dialog | `/api/assets` (GET/POST/DELETE) | File input read with `FileReader.readAsDataURL`, base64 sent to POST, live asset list with sizes and per-item Remove; opened from the overflow menu, Programs → Browse and Settings → External Resources |
| Change Password / About | `/api/password`, `/api/session`, `/api/auth`, live counts | Server password change for stored accounts (verifies current password, stores fresh PBKDF2 hash, revokes all sessions and adopts the new token; explains the demo fallback when the user store is empty); About shows own product/version/service, runtime counts, live auth mode and session status, license note and local documents |
| Command Protocol Console | `POST /api/command` | Sends the request envelope same-origin and displays the real reply frame/error envelope returned by `protocol.rs`; does not open a WebSocket from the browser |

**Polling and safety.** `refreshAll()` polls the nine data routes every 1.5 s (`REFRESH_MS = 1500`,
paused while hidden) via `Promise.allSettled`. Each renderer keeps a content signature
(`app.sig.*`) so unchanged responses do not touch the DOM; dialog inputs, the outputs form (while
dirty) and console output survive refreshes. Dynamic text is inserted only via `textContent` / text
nodes. Export builds a JSON download from channels, outputs, settings, sources, programs and
schedules; Import parses a picked file and posts supported sections to `/api/config/import`, then
refreshes from server state; Download System Logs builds a diagnostic snapshot from live routes;
asset upload is bounded client-side and server-side to 5 MiB decoded. `index.html` contains no
statically disabled placeholder controls.

`ui::tests` prove the asset table, self-contained/own-branded assets, navigation order,
documented labels/tabs/port map, absence of placeholder (`Planned`, `not available in this build`,
`Save (demo)`) copy and static `disabled` controls, functional form/control IDs, and that `app.js`
implements the session gate, hash routing, CRUD/import/export/settings/asset handlers, real console
calls and same-origin-only fetches; `http.rs` tests cover `route_http()` and the real TCP
response headers/bodies.


## 6. Configuration models

### 6.1 S3-compatible outputs (`outputs.rs`)

`S3OutputConfig` holds `endpoint`, `bucket`, `access_key`, `secret_key`, `mode`
(`push`/`deploy`) and `region` (SigV4 signing region, default `us-east-1`). `validate()` enforces:

- endpoint starts with lowercase `http://` or `https://`, has a non-empty authority not beginning
  with `:`, and contains no whitespace or control characters;
- bucket, access key and secret key are non-empty after trimming;
- `region` is non-empty and contains only ASCII alphanumerics, `-` or `_`
  (`EmptyRegion`/`InvalidRegion`);
- mode was parsed from exactly `push` or `deploy` (`OutputMode::parse`).

`from_json` performs structural parsing (required strings, object shape, exact mode value, optional
`region` defaulting to `us-east-1` when absent/null); callers call `validate()` to enforce semantic
constraints. `Default` is a valid localhost placeholder (`http://127.0.0.1:9000`, bucket
`opencapture-stream`, secret `change-me-before-use`, mode `push`, region `us-east-1`) and performs
no I/O.

### 6.2 SNMP agent and OID map (`snmp.rs`)

`SnmpAgentConfig` holds `enabled`, `community`, and `trap_destination`:

- `community` containing whitespace or control characters is rejected; enabled agents require a
  non-empty community, while a disabled agent may leave it empty.
- `trap_destination` is empty or `host:port` / `[IPv6]:port`. Hostnames and IPv4 literals accept
  ASCII alphanumerics, `.` and `-`; bracketed IPv6 accepts hex digits, `:` and `.`; the port must
  be numeric in `1..=65535`. Unbracketed IPv6, missing hosts/ports, whitespace and `0`/out-of-range
  ports are rejected.

`OidMap` is `{ enterprise_base, objects: BTreeMap<String, String> }`:

- The default placeholder base is `1.3.6.1.4.1.32473.1` (`PLACEHOLDER_ENTERPRISE_BASE`), where `32473`
  is the IANA documentation enterprise number. The six placeholder objects are
  `product_name`, `product_version`, `service_state`, `channel_count`, `channel_state`, and
  `channel_state_trap`.
- `validate()` requires `enterprise_base` to be a valid numeric dotted OID beginning
  `1.3.6.1.4.1.`; each object name to be non-empty with no whitespace/control characters; and
  each object OID to be a valid numeric dotted OID strictly beneath the configured base.
- Operators override `enterprise_base` and replace/add object mappings via `insert` (or JSON) for
  their deployment. No third-party MIB object numbers are embedded.

### 6.3 Sources, programs, schedules, settings (`store.rs`)

- **Sources:** `Source { id, name, kind, url, config }`; kinds normalized to uppercase and limited
  to `SDI`, `TS`, `RTMP`, `SRT`, `NDI`, `ST2110`; trimmed non-empty name; optional `url`
  (default `""`) and `config` (default `{}`). IDs start at 1 and are monotonic. `POST` creates;
  `PUT /api/sources/{id}` applies a partial patch; `DELETE` removes. Import replaces all sources
  from validated JSON objects with sequential ids.
- **Programs:** `Program { id, name, description, renditions }`; trimmed non-empty name,
  description string, `renditions` JSON array (default `[]`). Same CRUD/import lifecycle as sources.
- **Schedules:** `Vec<ScheduledChannel { id, channel_id, start_ms, note, fired }>` plus monotonic
  `next_schedule_id` in `AppState`. `channel_id` must reference an existing channel and `start_ms`
  is a non-negative integer; `note` is optional (trimmed non-empty string or null); `fired` is
  serialized in schedule JSON and set by the executor (`ScheduledChannel::from_json` accepts a
  missing `fired` as `false`). Import resets imported schedules to their supplied `fired` flag
  (default `false`). Commands and the GUI event dialog encode event type/repeat/title in `note`.
- **Settings:** `default_settings()` provides seven objects:
  `network { interface: "loopback", ws_port: 8083, rest_port: 18000 }`,
  `external_resources { resources: [] }`,
  `notifications { email_enabled: false, email: "", snmp_traps: false }`,
  `thumbnails { width: 320, height: 180, interval: 10 }`,
  `social_accounts { accounts: [] }`,
  `audio_descriptions { descriptions: [] }`,
  `advanced { log_level: "info", debug: false }`.
  `merge_settings()` merges a patch section-by-section and field-by-field, then `validate_settings()`
  enforces field types, unknown-field/section rejection, ports `1..=65535`, thumbnail ranges,
  interface/log-level enumerations, email shape/required-when-enabled and non-empty list entry
  fields. Invalid patches return errors and leave `AppState.settings` unchanged.
- **Atomic import:** `POST /api/config/import` clones `AppState`, validates/applies each supplied
  section (`outputs` via `S3OutputConfig::from_json` + `validate`, `settings` via
  `merge_settings`, `sources`/`programs` via replace helpers, `schedules` with existing-channel
  validation and sequential ids), and only commits the clone when all supplied sections succeed.
  Extra metadata keys (such as export `channels` or `format`) are ignored; at least one of the
  five importable sections is required.

### 6.4 Assets (`store.rs`)

`ASSET_DIR = data/assets`, `ASSET_MAX_BYTES = 5 MiB`. Names are trimmed, limited to 128 ASCII
characters from `[A-Za-z0-9._-]`, and reject `.`/`..` and path separators. `decode_base64()` is a
std-only RFC 4648 decoder (whitespace ignored, optional padding, malformed length/padding/chars
rejected). `write_asset()` creates the directory, writes the file and returns `{name,size}`;
`list_assets()` sorts safe files from the directory (missing directory -> empty list); `delete_asset()`
reports whether a file was removed. No asset content is returned by the API and no external
storage is contacted.

### 6.5 Output packages (`packages.rs`)

- **Vocabulary:** `PackageType` mirrors the evidence `the original vendor.Soa.Live.Vocabulary.PackageType`
  enum (LV-Q-05): `Hls` (1, `hls`), `Dash` (2, `dash`), `Rtmp` (3, `rtmp`), `Mp4` (4, `mp4`),
  `YouTubeLive` (5, `youtubelive`), `FacebookLive` (6, `facebooklive`), `TransportStream` (7,
  `transportstream`), `Cmaf` (8, `cmaf`), `Periscope` (9, `periscope`), `RtmpAzure` (10,
  `rtmpazure`), `Mp3` (11, `mp3`). `as_str()` returns the lowercase string; `parse()` trims and
  matches case-insensitively; `numeric()`/`from_numeric()` expose the evidence values.
- **Model/store:** `Package { id, name, package_type, channel_id: Option<u32>, config: Value }`.
  `PackageStore` keeps insertion order and monotonic numeric ids starting at 1, validates names
  (non-empty after trim), `channel_id` (positive or absent/null), and `config` (JSON object,
  default `{}`), supports partial updates via `PackageUpdate` (`channel_id: Some(None)` clears),
  and snapshots to `{"next_id","items"}`. `AppState.packages` embeds the store; the snapshot is
  written as the `packages` section of the state file.
- **Materialization:** `Package::materialize()` uses `packages_dir()` (`OCSTREAM_PACKAGE_DIR`
  override or `data/packages`) and writes files to `<base>/<id>/` (variants under
  `variants/<vid>/`, HLS master `master.m3u8`). Without a readable `source_file` it writes
  minimal placeholders:
  - `hls` -> `index.m3u8` containing `#EXTM3U`, `#EXT-X-VERSION:3`, `#EXT-X-TARGETDURATION:2`,
    `#EXTINF:2.0,`, `seg000000.ts`, `#EXT-X-ENDLIST`, plus a 188-byte placeholder
    `seg000000.ts` whose first byte is the MPEG-TS sync byte `0x47` (rest zero);
  - `dash` -> `manifest.mpd`, a minimal well-formed static MPD XML (XML declaration, `<MPD
    xmlns="urn:mpeg:dash:schema:mpd:2011" type="static" ...>` with one `<Period id="1"
    start="PT0S"/>` and closing `</MPD>`);
  - live/platform types (`rtmp`, `youtubelive`, `facebooklive`, `periscope`, `rtmpazure`) ->
    `descriptor.json` with `"kind":"live_publish_destination"`, `"media_produced":false`,
    `"requires_live_publish":true`, `"publish_endpoint":"/api/live/publish"`,
    `"supported_protocols":[...]` and a descriptor string stating no media file was materialized;
    when a publish target (`target`/`publish_url`/`destination_url`/`rtmp_url`) is configured,
    materialization refuses with an error pointing to `POST /api/live/publish` and writes nothing.
  With a readable `source_file` (variant config first, then package config) ffmpeg produces real
  outputs: HLS VOD playlist + `seg*.ts`; DASH static `manifest.mpd` with template
  `init-stream*.m4s`/`chunk-stream*.m4s` written in the package directory (ffmpeg runs with
  `current_dir(dir)`); MP4 `<stem>.mp4`; MPEG-TS `<stem>.ts` always (remux copy or variant
  transcode); MP3 audio-only `<stem>.mp3` (`-vn -c:a <encoder> -b:a <kbps>k -f mp3`, default
  `libmp3lame` with automatic fallback to `libshine`/`mp3` when ffmpeg reports an unknown encoder,
  optional config `mp3_encoder` and `audio_bitrate_kbps` 16..=320); CMAF fragmented MP4 HLS
  (`index.m3u8` with `#EXT-X-MAP:URI="init.mp4"`, `init.mp4` `ftyp`+`moov`, `seg*.m4s`
  `styp`/`moof`+`mdat`) plus DASH (`manifest.mpd`, `init-stream*.m4s`, `chunk-stream*.m4s`).
  Variants transcode to configured width/height/bitrate/codec with AAC audio unless
  `copy:true`/`transcode:false`. Written paths are returned in order (`files` and `written` in the
  HTTP reply); package status selects the real output file (`<stem>.ts`/`<stem>.mp3`/`index.m3u8`/
  `manifest.mpd`) when present and falls back to `descriptor.json`.

### 6.6 SigV4 and S3-compatible HTTP push (`sigv4.rs`, `s3push.rs`)

- **Primitives (`sigv4.rs`):** pure-std SHA-256 (FIPS 180-4), HMAC-SHA256 (RFC 2104), lowercase
  hex, AWS URI percent-encoding (unreserved `A-Za-z0-9-_.~` kept, `/` optionally kept, `%XX`
  uppercase), UTC AMZ date formatting (`YYYYMMDDTHHMMSSZ`, `YYYYMMDD`) and the SigV4 signing key
  chain `HMAC("AWS4"+secret, date) -> region -> service -> "aws4_request"`.
- **Signing (`sigv4::sign_request`):** builds the canonical request
  `METHOD\nURI\nQUERY\ncanonical-headers\nsigned-headers\npayload-hash`, hashes it, builds the
  `AWS4-HMAC-SHA256` string to sign with scope `<date>/<region>/<service>/aws4_request`, and emits
  `Authorization: AWS4-HMAC-SHA256 Credential=<ak>/<scope>, SignedHeaders=<...>, Signature=<hex>`.
  `SigningInput::s3_put` signs `host`, `x-amz-content-sha256` and `x-amz-date` for `service = s3`.
  Unit tests pin SHA-256 and RFC 4231 HMAC vectors, the AWS S3 `GET Object` documented signature
  vector and a path-style `PUT Object` canonical request/string-to-sign/signature vector.
- **Transport (`s3push::put_object` / `push_file`):** validates the outputs config and key, builds
  path-style canonical URI `<prefix>/<bucket>/<key>` with encoded segments (rejecting leading `/`,
  `\`, control bytes and empty/`.`/`..` segments, and `/` inside the bucket), signs with the
  configured credentials and region, then connects with `TcpStream::connect_timeout` (10 s
  timeouts) and writes one `PUT <uri> HTTP/1.1` request carrying `Host`, `Authorization`,
  `x-amz-content-sha256`, `x-amz-date`, `Content-Length` and `Connection: close`. For `http://`
  the stream is the plain `TcpStream`; for `https://` the exact same request bytes are written
  over a `rustls::StreamOwned<ClientConnection, TcpStream>` whose `ClientConfig` uses the `ring`
  provider, TLS 1.2/1.3, the platform native root store (`rustls-native-certs`) and any PEM CA
  bundle named by `OCSTREAM_TLS_CA_FILE` (`rustls-pemfile`). The server name comes from the URL
  host (brackets stripped for IPv6 literals), so certificate-chain and DNS/IP hostname checks are
  enforced by rustls/webpki. A missing/unreadable/invalid/empty CA file is a
  `PushError::Validation` error before connecting. Certificate/hostname/handshake failures are
  classified as `PushError::Transport` with messages beginning `TLS certificate verification
  failed ...`, `TLS hostname verification failed ...` or `TLS handshake with ... failed: ...`.
  Non-2xx responses become `PushError::HttpStatus`; DNS/connect/timeout/I/O failures become
  `Transport`; malformed responses become `Protocol`. `push_file` records `upload_ok` or
  `upload_failed` on `S3PushState` and observes manifest completion text for `.m3u8`/`.mpd`.
- **Live publishing (`live_publish.rs`):** `PublishRequest::from_json` validates protocol
  (`rtmp`, `rtmps`, `srt`, `rist`, `mpegts`, `udp`, `rtp`, `tcp`), target URL scheme/host/port
  (explicit host:port required for all but RTMP/RTMPS, `app/stream` path required for RTMP/RTMPS,
  no whitespace/control/non-ASCII characters, no userinfo), exactly one of `source_file` or
  `source_url` (`lavfi:<graph>` or a supported input URL), timeout 1..=86400 s, bitrates,
  keyframe interval, package id, name and `encode`/top-level hwaccel options (codec restricted to
  H.264 for RTMP/RTMPS). `build_args` emits explicit argv: `-re`, input, `-threads`, `-c:v
  <encoder>`, CPU `libx264`/`libx265` ultrafast/yuv420p/`-tune zerolatency` only for software,
  GOP/keyint, bitrate/maxrate/bufsize, AAC audio, protocol muxer (`flv`, `mpegts`, `rtp_mpegts`)
  and target as the final argument — `std::process::Command::args` is used directly, never a
  shell. `LivePublisher::start` resolves the encoder through `hwaccel`, refreshes statuses, checks
  the concurrency bound (`OCSTREAM_LIVE_PUBLISH_MAX_JOBS`, default 4, clamp 1..=32) and the
  history cap (`OCSTREAM_LIVE_PUBLISH_MAX_HISTORY`, default 64, clamp 1..=512), acquires a
  `hwaccel::acquire_job` capacity permit, spawns ffmpeg with piped stdin/stderr and null stdout
  (falling back to CPU if a hardware encoder exits during the 1.2 s startup probe unless
  `force_gpu`), drains stderr into an 8 KiB tail ring, and starts a watchdog thread that kills and
  reaps the child at `timeout_secs` (`timed_out`). `stop` sends `q` to stdin and waits up to 2 s
  before killing; `cancel` kills immediately; dropping the last publisher handle terminates all
  running jobs. Status JSON exposes id, name/package, protocol/muxer/target/input, status, pid,
  exit_code, timing, encoder/hardware/vendor, full argv and bounded stderr metadata.
- **HTTP route (`POST /api/outputs/push`):** requires `file_name` (validated relative key),
  optional `object` (exact key) or `s3_path` (prefix; key becomes `s3_path + "/" + file_name`), and
  exactly one content source: `content_base64` (std base64 decoder) or `path` (existing regular
  file, at most 64 MiB). Outputs validation runs before connecting. On success the reply contains
  `push` (the `S3PushState` JSON: `bucket`, `s3Path`, `maxAttempts`, `uploaded`, `attempts`,
  `failed`, `manifestComplete`) and `result` (status, region, key, url, host, canonical_uri,
  bytes_sent, payload_sha256, amz_date, authorization, etag, response_body). Errors return
  `{"ok":false,"error":...,"file_name":...,"push":{...}}` with status 400 for validation
  (including invalid CA file) and 502 for transport/TLS, protocol or non-2xx target responses. The
  latest `S3PushState` is kept in `AppState.last_push` (runtime only).

## 7. CLI

`src/main.rs` matches `args.as_slice()`:

| Arguments | Behavior | Exit code |
|---|---|---|
| `version`, `--version` | Print `identity::version_string()` | 0 |
| `-h`, `--help` | Print usage line | 0 |
| `serve <port>` | Parse nonzero u16; load state from `default_state_path()` via `AppState::load_or_new` (exit 1 on corrupt/invalid file, left untouched); bind `127.0.0.1:<port>`; print listening line including the state file path to stderr; run `http::serve(state, listener)` | 0 on clean end; 1 load error or server error; 64 bad port; 6 bind failure |
| `serve-ws <port>` | Parse nonzero u16; load the same state file (exit 1 on error); bind `127.0.0.1:<port>`; print listening line with state path; run `ws::serve_shared`; successful mutating protocol commands are saved | 0 on clean end; 1 load/server error; 64 bad port; 6 bind failure |
| `gen-config <path>` | Unchanged: serialize `{"product","outputs","snmp","snmp_oids"}` pretty JSON with trailing newline; write file | 0; 74 write failure |
| `worker --kind program\|encode\|preview --channel <id> [--id <guid>]` (hidden; absent from usage/help) | Parse flags in any order; require valid kind and positive channel; run `worker::run_worker` loop: JSON `ready` line with PID/kind/channel/id, JSON `heartbeat` every 500 ms with `seq`, exit 0 with JSON `exit` line on stdin EOF or broken stdout pipe, OS-default termination on SIGTERM/`Child::kill` | 0 on EOF/broken pipe; 64 malformed arguments |
| anything else | Print usage to stderr | 64 |

`gen-config` writes the same defaults as `AppState::new()`; `serve` and `serve-ws` load the JSON
state file (`./data/ocstream-state.json` or `OCSTREAM_STATE_PATH`), not the `gen-config` document.
Generated outputs and SNMP sections round-trip through `from_json` + `validate`.

## 8. Clean-room invariants

- All user-visible names start with OpenCapture; the executable is `ocstream` / `ocstream.exe`.
- Rust dependencies in `Cargo.lock` are `serde_json`, `chrono`/`chrono-tz` (with their
  transitive dependencies) for IANA timezone/DST math, and `rustls`/`rustls-native-certs`/
  `rustls-pemfile` (with their permissive transitive dependencies; `rcgen` dev-only for TLS
  tests) for outbound HTTPS verification; every crate and license text is listed in
  `THIRD_PARTY_NOTICES.md` and `licenses/rust/`.
- No vendor endpoint, SDK, service name, MIB object number or binary is embedded.
- The shared persistence role `OpenCapture Persistence Service` is a string identity constant
  only; this crate does not implement the persistence service.
- The Web GUI (`ui/`) is handwritten HTML/CSS/JS with an own inline SVG logo and system font
  stacks; the only third-party browser code is the locally vendored hls.js/dash.js under
  `ui/vendor/` (versions/licenses in `THIRD_PARTY_NOTICES.md`), served same-origin, with own
  fallbacks; no external CDNs, fonts or network requests are made.
- The output default endpoint is loopback (`127.0.0.1:9000`); SNMP uses documentation enterprise
  number `32473` as an explicitly replaceable placeholder.

## 9. Verification map

| Test location | Test | What it proves |
|---|---|---|
| `src/identity.rs` | `product_identity_uses_own_branding_and_manifest_values` | Manifest fields, own branding, distinct persistence role, crate version |
| `src/identity.rs` | `version_output_reports_own_version_only` | CLI/API version line and JSON carry own version only |
| `src/identity.rs` | `identity_json_and_validation_failures` | JSON shape and descriptor invariants |
| `src/channel.rs` | `state_strings_parsing_and_terminal_flags` | `as_str`, parsing, terminal states |
| `src/channel.rs` | `transition_matrix_matches_documented_legal_transitions` | Exhaustive 36-pair legal/illegal matrix; failed transitions preserve state |
| `src/channel.rs` | `worker_spawn_and_exit_flags` | Spawn/exit/idempotence/count semantics for worker flags |
| `src/channel.rs` | `channel_lifecycle_spawns_and_exits_workers` | start/stop/complete worker states and illegal ordering |
| `src/channel.rs` | `fail_exits_all_workers_and_is_terminal` | Failure cleanup from Recording/Pending/Waiting and terminality |
| `src/channel.rs` | `channel_json_shape` | Channel JSON state/worker fields |
| `src/channel.rs` | `manager_create_list_and_lifecycle` | Trimming/validation, monotonic IDs, isolation, missing IDs |
| `src/channel.rs` | `workers_json_reports_three_rows_per_channel` | Worker snapshot rows and active/total counts |
| `src/outputs.rs` | `default_and_valid_variants_pass_validation` | Default validity, http/https endpoints, both modes |
| `src/outputs.rs` | `endpoint_must_be_http_url_with_host` | Endpoint rejection cases |
| `src/outputs.rs` | `bucket_and_credentials_must_not_be_blank` | Empty bucket/access/secret rejection |
| `src/outputs.rs` | `mode_parser_accepts_only_push_or_deploy` | Exact mode values |
| `src/outputs.rs` | `json_round_trip_and_structural_errors` | JSON shape, missing/wrong fields, structural-vs-semantic validation |
| `src/snmp.rs` | `agent_config_validation_rules` | Enabled/disabled community and trap-destination rules |
| `src/snmp.rs` | `trap_destination_accepts_host_port_and_rejects_malformed_values` | Valid host:port/IPv6 and malformed destination cases |
| `src/snmp.rs` | `agent_config_json_round_trip_and_errors` | Agent JSON shape and structural errors |
| `src/snmp.rs` | `placeholder_oid_map_is_own_valid_and_configurable` | Clean-room placeholder OIDs, JSON round-trip, custom base/object map |
| `src/snmp.rs` | `oid_map_validation_rejects_bad_bases_keys_and_objects` | Enterprise base, key, outside-base, malformed and root-equality rejection |
| `src/snmp.rs` | `oid_map_json_errors` | OID map JSON structural errors and deferred validation |
| `src/snmp.rs` | `numeric_oid_syntax` | Dotted numeric OID grammar |
| `src/http.rs` | `route_covers_health_version_channels_workers_outputs_and_errors` | Every route, JSON shapes, creation validation, full lifecycle, 400/404/405/409 outcomes |
| `src/http.rs` | `tcp_listener_round_trip_parses_content_length_and_routes_json` | Real `TcpListener` round-trips: GET, split Content-Length POST body, Content-Length 0 action, state persistence, 400 malformed/413 oversized Content-Length, response headers/Content-Length |
| `src/http.rs` | `web_gui_routes_and_snmp_route_are_served` | `route_http()` serves `/`, `/ui/app.js`, `/ui/style.css` as 200 assets with expected content types and markers, ignores query strings, returns 405 on non-GET and 404 on unknown asset paths, keeps JSON routes working, and `GET /api/snmp` reports valid/invalid config |
| `src/http.rs` | `tcp_listener_serves_web_gui_assets_with_correct_headers` | Real `TcpListener` round-trip for the three GUI assets: status 200, HTML/JS/CSS content types, `Content-Length`, `Connection: close`, `nosniff`, CSP header and exact embedded bodies; `POST /` returns JSON 405 |
| `src/ui.rs` | `asset_table_maps_documented_paths_only` | `asset_for()` maps only `/`, `/index.html`, `/ui/app.js`, `/ui/style.css`; assets are non-empty with expected content types |
| `src/ui.rs` | `assets_are_self_contained_and_own_branded` | Index contains own product name, SVG logo and asset links; no external URLs/fonts/CDNs/`@import`; vanilla same-origin `fetch`, 1500 ms polling, no `WebSocket`/`XMLHttpRequest` |
| `src/ui.rs` | `navigation_follows_spa_route_order_and_keeps_diagnostics` | Left nav has `Sources`, `Programs`, `Encoders`, `Packages`, `Channels` in order with matching hash routes, then `Workers`/`SNMP` diagnostics and the `Protocol Console` entry; seven screen sections present |
| `src/ui.rs` | `shell_menu_screens_and_dialogs_carry_documented_labels` | Sign In, account/system menu, screen, Configure Channel, Schedule dialogs, S3 hints, eight Settings tabs in order (Webhooks added in M2 P1), reference port map and new functional form/control IDs are present; Upload Assets and all controls are enabled; no `Planned`/`not available in this build`/`Save (demo)` copy or static `disabled` controls |
| `src/ui.rs` | `app_js_implements_auth_gate_navigation_and_aligned_dialogs` | `app.js` uses `sessionStorage`, the `admin` gate, `#/signin` + `/live/*` routes, showModal dialogs, source/program/asset/schedule/settings/outputs/import handlers, real `POST /api/command` console, export/log handlers and only same-origin `fetchJson('/...')` targets; no `innerHTML`, no `new WebSocket` |
| `src/store.rs` | `base64_decodes_standard_vectors_and_rejects_malformed_input` | Standard base64 vectors, optional padding/whitespace and malformed input rejection |
| `src/store.rs` | `source_store_crud_and_validation` / `program_store_crud_and_validation` | Store CRUD, normalization, validation and not-found errors |
| `src/store.rs` | `settings_defaults_merge_and_validation` | Seven default sections, partial merge preserving other fields, and rejection of invalid/unknown patches |
| `src/store.rs` | `asset_name_validation_rejects_path_traversal` | Safe asset names accepted; traversal/empty/long/invalid names rejected |
| `src/http.rs` | `sources_and_programs_routes_cover_crud_and_validation` | Sources/programs list, create, update, delete, validation errors and 405s |
| `src/http.rs` | `assets_route_uploads_lists_and_deletes_files` | Base64 upload written to `data/assets/`, listing, 5 MiB decoded 413 limit, traversal rejection and delete/404 cleanup |
| `src/http.rs` | `channel_metadata_create_update_and_validation` | Extended channel metadata on POST/PUT, defaults, validation errors and missing-id 404 |
| `src/http.rs` | `schedules_routes_validate_channel_and_crud` | Schedule input validation, channel existence, create/list/delete and 404/400/405 |
| `src/http.rs` | `settings_and_outputs_updates_validate_and_persist` | Settings defaults/partial merge/validation rollback and outputs PUT/POST validation/persistence |
| `src/http.rs` | `config_import_applies_atomically_and_validates` | Compound import applies all sections; invalid outputs/sources/schedules roll back everything; schedules ids continue monotonically |
| `src/protocol.rs` | `source_program_schedule_and_channel_update_commands` | Protocol CRUD for sources/programs/schedules plus UpdateChannel/DescribeChannel and extended AddChannel |
| `tests/cli.rs` | `cli_version_reports_own_version_and_usage_errors` | Binary version output, `--version`, usage exit code 64 |
| `tests/cli.rs` | `cli_gen_config_writes_valid_config_document` | Binary writes valid JSON config whose product/outputs/SNMP/OID sections validate |
| `src/http.rs` | `state_persistence_round_trip_through_routes_and_protocol` | Route-created channels (incl. state/workers), sources (HTTP + protocol), programs, schedules, settings and outputs save atomically (parent dirs created, no temp file left) and reload into an identical `AppState` JSON and identical API views; tick persistence keeps `fired` and `next_schedule_id`; failed requests do not overwrite |
| `src/http.rs` | `corrupt_state_is_rejected_without_overwrite_and_unknown_fields_are_ignored` | Malformed JSON, wrong section types, and dangling schedule channel references are rejected with the file untouched; unknown top-level/nested fields load and are dropped |
| `src/http.rs` | `failed_state_save_rolls_back_in_memory_mutation` | Unwritable state target returns `500 state save failed` on an HTTP mutation and a `state save failed` error envelope on a protocol command, rolling back channels/sources and leaving no temp file |
| `src/http.rs` | `state_path_env_override_changes_default_path` | `OCSTREAM_STATE_PATH` overrides `default_state_path()`; unset/empty falls back to `./data/ocstream-state.json` |
| `src/http.rs` | `tick_schedules_fires_due_waiting_channels_once_and_skips_others` | Tick boundaries (not due vs due vs future), Waiting channel start with all workers, `fired` marking, no double-fire, recording channel skipped and left unfired, two due schedules start one channel once |
| `src/http.rs` | `schedules_tick_route_accepts_optional_now_ms_and_is_listed_as_known_path` | `POST /api/schedules/tick` numeric/string/omitted `now_ms`, started ids, repeat tick, 400 invalid bodies, 405 GET, and `fired` in schedule JSON |
| `src/http.rs` | `serve_loop_fires_due_schedules_without_blocking_http` | Real `serve()` non-blocking loop fires a due schedule while continuing to answer HTTP requests (channel observed `Recording` with workers running) |
| `tests/cli.rs` | `cli_serve_rejects_corrupt_state_file_without_overwriting_it` | `serve` with `OCSTREAM_STATE_PATH` exits 1, prints the load error/path, and leaves malformed/invalid state files unchanged |
| `src/worker.rs` | `parse_kind_accepts_the_three_worker_kinds`, `heartbeat_interval_is_500ms` | Worker kind parsing and 500 ms heartbeat constant |
| `src/sigv4.rs` | `sha256_known_vectors`, `hmac_sha256_rfc4231_vectors`, `date_formatting_matches_known_utc_timestamps`, `uri_encode_follows_aws_rules` | FIPS SHA-256, RFC 4231 HMAC-SHA256, AMZ date formatting and AWS URI encoding |
| `src/sigv4.rs` | `sigv4_matches_aws_s3_get_object_documented_vector`, `sigv4_path_style_put_vector`, `signing_key_is_deterministic_and_sensitive_to_region` | AWS S3 documented `GET Object` signature, pinned path-style `PUT Object` canonical request/string-to-sign/signature, signing-key derivation |
| `src/s3push.rs` | `put_object_sends_sigv4_signed_request_and_records_state`, `put_object_honors_configured_region_and_endpoint_path_prefix`, `non_2xx_is_recorded_as_failed_attempt` | Local TCP mock S3 server: path-style PUT, `Authorization: AWS4-HMAC-SHA256`, region scope, payload hash, body received, prefix/encoded key, `S3PushState` recording, non-2xx failure |
| `src/s3push.rs` | `endpoint_parser_accepts_https_with_default_port_and_tls_host`, `tls_error_classification_and_ca_validation_are_clear`, `connection_refused_is_a_transport_error_and_records_failure`, `object_key_validation_rejects_unsafe_values`, `canonical_uri_is_path_style_and_percent_encoded` | https endpoint parsing (ports/TLS host), TLS error classification and missing CA validation, transport error recording, unsafe key rejection, canonical URI encoding |
| `src/packages.rs` | `package_type_strings_parse_and_numeric_values_match_evidence`, `hls_materialization_writes_playlist_and_placeholder_segment`, `dash_materialization_writes_minimal_valid_mpd_xml`, `non_manifest_package_types_write_json_descriptor`, `store_crud_snapshot_and_validation` | All 11 `PackageType` strings/numbers, HLS/DASH/descriptor manifest content, store CRUD/snapshot validation |
| `src/outputs.rs` | `region_defaults_to_us_east_1_and_is_validated` | Region default, legacy JSON default, invalid region rejection |
| `src/http.rs` / `tests/packages_test.rs` | `packages_routes_crud_and_materialize_every_package_type`, `packages_persist_in_state_snapshot_and_load_back`, `protocol_package_commands_cover_crud_and_validation` | Package REST CRUD/validation/405s, materialization for every type into real files, state snapshot persistence/legacy/corrupt loads, protocol package commands |
| `tests/push_test.rs` | `push_route_uploads_base64_and_file_path_with_valid_sigv4`, `push_route_returns_clear_errors_for_https_validation_and_transport_failures`, `outputs_region_is_configurable_defaults_and_survives_regionless_updates` | `POST /api/outputs/push` with mock server, independent SigV4 recomputation, S3PushState recorded, https transport/validation/502 errors, region config behavior |
| `tests/tls_push_test.rs` | `https_push_with_trusted_local_ca_sends_verified_sigv4_request`, `https_push_rejects_untrusted_certificate_chain`, `https_push_rejects_hostname_mismatched_certificate`, `https_push_reports_missing_or_invalid_ca_file_as_validation_error`, `push_route_over_https_uses_verified_tls_and_maps_failures_to_502` | Real loopback rustls TLS server with rcgen CA: trusted request + independent SigV4 verification, untrusted chain and hostname mismatch rejection, CA validation errors, route HTTPS success/502 mapping |
| `tests/media_outputs_test.rs` | `ffmpeg_materializes_transportstream_mp3_cmaf_and_existing_formats`, `routes_serve_real_outputs_and_report_live_platform_destinations_honestly` | Real ffmpeg TS/MP3(+fallback)/CMAF/HLS/DASH/MP4 outputs verified by magic bytes, ISO-BMFF box structure, ffprobe and decode; REST status/artifact serving; live/platform destination descriptor honesty and targeted refusal |
| `tests/live_publish_test.rs` | `live_publish_routes_validate_and_report_job_state`, `live_publish_real_loopback_peers_and_timeout_cleanup` | `/api/live/publish` validation and error mapping; real loopback RTMP/SRT/UDP/TCP/RTP publishing verified with local peers/ffprobe/decode; timeout watchdog and terminal stop/cancel semantics |
| `src/live_publish.rs` | `request_validation_covers_protocols_paths_and_ports`, `build_args_use_protocol_muxers_h264_aac_and_never_shell_interpolate`, `configured_target_finds_publish_destination_keys`, `capacity_bound_reports_limited_error_and_stop_all_cleans_up` | Protocol/target/source/option validation, explicit argv with protocol muxers and no shell splitting, destination-key lookup, concurrency bound and stop/cancel cleanup |
| `tests/workers_test.rs` | `worker_cli_prints_ready_heartbeats_and_exits_on_stdin_eof`, `worker_cli_is_hidden_and_rejects_malformed_arguments` | Hidden worker CLI ready/PID/kind line, 500 ms heartbeat cadence/seq, clean stdin-EOF exit line, exit 64 bad args, hidden help |
| `tests/workers_test.rs` | `manager_spawns_real_worker_processes_and_lifecycle_kills_them`, `http_routes_report_worker_pids_and_drop_kills_all_children`, `spawn_failure_fails_channel_without_leaking_workers`, `removing_a_recording_channel_kills_its_workers` | Real child processes spawn with live OS PIDs, stop kills program/preview while encode drains, complete kills encode, drop/remove cleanup, spawn failure without leaks |
| `tests/workers_test.rs` | `serve_cli_spawns_real_workers_and_killing_server_leaves_no_orphans`, `serve_ws_cli_accepts_websocket_commands` | CLI `serve` health/GUI/channel start real workers then hard-kill leaves no orphans; CLI `serve-ws` handshake, version, package commands persisted |
| `tests/followup_test.rs` | `recurrence_math_honors_weekdays_time_windows_month_end_and_legacy_schedules`, `tick_schedules_only_fires_on_matching_days_and_handles_windows_misses_and_ranges`, `per_variant_materialization_writes_serves_and_reports_status`, `qr_route_returns_standard_qr_matrix_and_svg_for_preview_urls`, `caption_upload_parses_webvtt_srt_inline_and_drives_preview`, `protocol_extended_commands_cover_encoders_variants_and_program_depth` | Weekday/time-window/month-end recurrence + tick edge cases; per-variant HLS/DASH/descriptor outputs, master playlist, nested serving, source_file ffmpeg error and placeholder fallback; QR matrix/SVG structure & validation; caption upload formats + preview cue source + protocol captions; all extended protocol commands with state-file persistence |
| `tests/followup2_test.rs`, `tests/preview_parse_test.js`, `ui/preview-parse.js` | `recurrence_evaluates_windows_and_weekdays_in_local_timezone`, `tick_schedules_uses_timezone_offsets_for_windows_and_misses`, `monthly_recurrence_honors_weekday_filters_with_anchor_day`, `qr_http_and_protocol_cover_all_ecc_levels_large_payloads_and_utf8`, `captions_scc_vtt_metadata_and_live_channel_preview_route`, `variant_ladder_transcoding_and_protocol_package_schedule_commands`, `preview_parser_fixture_suite_runs_under_node` | Non-zero UTC offsets (+480, -300), overnight/missed windows, legacy UTC default and offset bounds; monthly anchor-day weekday filter with month-end clamping; QR ECC L/M/Q/H, UTF-8 ECI, version 40 and protocol QR; SCC CEA-608 import, WebVTT region/settings/voice metadata, live `/channels/{id}/live/index.m3u8` preview serving + `preview_available`/`preview_url`; per-variant ffmpeg ladder transcoding verified by ffprobe/decode/size with graceful skip without ffmpeg; structured schedule and package materialize/preview/QR protocol commands + state persistence; Node fixture assertions for HLS `EXT-X-MEDIA`/segments and DASH BaseURL/SegmentTemplate+SegmentTimeline/SegmentList/SegmentBase/multi-Period/ContentProtection, plus `node --check` on UI/preview scripts |
| `src/qr.rs`, `src/captions.rs` | `encoder_round_trips_known_and_multi_version_payloads`, `all_ecc_levels_round_trip_and_choose_expected_versions`, `utf8_eci_header_is_emitted_for_non_ascii_payloads`, `alignment_patterns_and_high_versions_are_valid`, `format_bits_match_qr_spec_vectors`, `gf_and_rs_helpers_are_consistent`, `rejects_empty_and_emits_svg`; `parses_webvtt_with_header_note_tags_and_entities`, `parses_srt_indexes_and_comma_timestamps`, `parses_inline_lines_and_explicit_millisecond_cues`, `parses_json_cues_and_validates_errors`, `cue_json_round_trip_and_validation`, `webvtt_regions_settings_and_voice_are_preserved`, `parses_scc_with_basic_cea608_text_special_chars_and_backspace` | Independent QR decoder round-trip across ECC levels/versions, format BCH vectors, UTF-8 ECI capacity/header, capacity checks for version 40; WebVTT region/settings/voice, SCC CEA-608 decoding and JSON round-trip validation |

## Final gap-fill round (2026-12-19)

- **`src/users.rs` + `src/http.rs` auth**: `UserStore::verify_credentials` / `set_password`,
  CSPRNG-backed salts and 32-byte opaque session tokens (`SessionStore`, SHA-256 hashed at rest,
  8 h / 7 d expiry, runtime-only), `POST /api/login`, `POST /api/logout`, `POST /api/password`,
  `GET /api/session`, `route_with_token`, header token injection in `route_http_with_headers`, and
  `ApiAccess` enforcement for both static GUID tokens and session tokens when `require_api_token`
  is enabled. `GET /api/auth` remains public and reports `users_configured` / `demo_fallback`.
- **`src/store.rs` + HTTP/protocol schedules**: IANA `timezone` (chrono-tz) with DST gap/overlap
  resolution, legacy fixed-offset fallback, `monthly_mode`/`ordinal`, anchor/derived month-day
  semantics, and protocol aliases `Timezone` / `MonthlyMode` / `Ordinal`.
- **`src/qr.rs`**: numeric / alphanumeric / byte mode selection with optimized bit packing,
  capacity limits, mask selection tested against independent `qrcode` reference matrices and the
  independent matrix decoder; `POST /api/qr` returns `mode`.
- **`src/captions.rs`**: dump-style SCC parsing (pop-on/direct/roll-up, colors, extended chars),
  SCC/WebVTT/SRT exporters, sanitized WebVTT STYLE subset and export routes; UI overlay applies the
  sanitized style properties individually with XSS safety tests.
- **`src/packages.rs`**: `probe_variant_media` (ffprobe resolution/profile/level/video+audio codec,
  duration, segment bytes) feeds real `BANDWIDTH`/`RESOLUTION`/`CODECS` into `master.m3u8`.
- **`ui/preview-parse.js` + `ui/preview.js` + vendored players**: XLink and EventStream/Event
  parsing, HLS variant/audio/subtitle switching and DASH Representation selection through
  `/ui/vendor/hls.min.js` and `/ui/vendor/dash.all.min.js`, with native/parser fallbacks and
  fixtures in `tests/preview_parse_test.js`.
- **`tests/final_pass_test.rs`**: final coverage for DST/monthly modes, auth/session/password/
  role enforcement, caption export and QR modes, plus embedded vendor/UI contract checks.
- **Licensing**: `THIRD_PARTY_NOTICES.md`, `licenses/hls.js/`, `licenses/dash.js/`,
  `licenses/rust/`; `Cargo.toml` adds `chrono = "0.4"` and `chrono-tz = "0.10"`.
- **Remaining gaps**: inbound TLS listeners for the REST/guest WebSocket endpoints are not
  implemented (plain loopback HTTP/WS only; outbound `https://` S3 push uses verified TLS since
  the M2 round); vendored player playback/rendition switching is implemented and parser/UI-contract
  tested but not exercised against a live browser/network stream in this test run.

## M2 round: verified HTTPS push, real output packages and live publishing (2026-12-19)

- **TLS transport (`src/s3push.rs`, `Cargo.toml`)**: `https://` endpoints run the identical SigV4
  request over `rustls` 0.23 (ring provider, TLS 1.2/1.3) with the platform native root store
  (`rustls-native-certs` 0.8) plus an optional extra CA PEM bundle in `OCSTREAM_TLS_CA_FILE`
  (`rustls-pemfile` 2.2). `http://` behavior is unchanged. TLS certificate/hostname/handshake
  failures are clear `PushError::Transport` errors; invalid/missing CA files are
  `PushError::Validation` errors. `tests/tls_push_test.rs` uses dev-dependency `rcgen` 0.13 to
  generate a test CA and server certificate for a real loopback `rustls` TLS server.
- **Output materialization (`src/packages.rs`, `src/http.rs`)**: `materialize_with_ffmpeg` now
  supports `TransportStream` (always `<stem>.ts`), `Mp3` (`<stem>.mp3`, `libmp3lame` with
  `libshine`/`mp3` fallback and optional `mp3_encoder` override) and `Cmaf` (fragmented MP4 HLS + DASH in
  the package dir) in addition to HLS/DASH/MP4 and the variant ladder. Live/platform package types
  are routed to `materialize_live_platform`: descriptor-only when untargeted (`media_produced:
  false`) and refusal when a target is configured. Package status/preview candidates understand
  the new TS/MP3/CMAF/MP4 files and artifact serving adds `audio/mpeg` for `.mp3`.
- **Live publisher (`src/live_publish.rs`, `src/http.rs`, `ui/`)**: `LivePublisher` is stored in
  `AppState` runtime-only and exposed as `GET/POST /api/live/publish`,
  `GET /api/live/publish/{id}`, `POST /api/live/publish/{id}/stop|cancel`; the Packages screen
  adds a Live Publish panel. RTMP/RTMPS use FLV with H.264/AAC; SRT/RIST/MPEG-TS/UDP/TCP use
  `mpegts`; RTP uses `rtp_mpegts`; all arguments are explicit argv with no shell. Jobs honor
  hwaccel encoder resolution/capacity permits with CPU fallback for hardware init failures, are
  bounded by concurrency/history limits, enforce a timeout watchdog, capture a bounded stderr
  tail, and kill/reap children on stop/cancel/timeout/drop.
- **Verification**: `tests/tls_push_test.rs`, `tests/media_outputs_test.rs` and
  `tests/live_publish_test.rs` exercise real loopback TLS, real ffmpeg output verification
  (magic bytes, box structure, ffprobe, decode) and real local protocol publishing peers
  (RTMP/SRT/UDP/TCP ffmpeg receivers, RTP UDP socket capture) plus timeout cleanup.
- **Remaining gaps**: inbound REST/WS TLS listeners remain unimplemented; outbound live
  `rtmps`/`rist` commands are validation/argument-tested only (no local TLS-RTMP or RIST receiver
  peer in tests) and `rtmps` server-certificate trust follows the installed ffmpeg build;
  live publish jobs are runtime-only and not persisted in the state file.
- **Licensing**: `Cargo.toml`/`Cargo.lock` add `rustls` 0.23, `rustls-native-certs` 0.8,
  `rustls-pemfile` 2.2 and dev-dependency `rcgen` 0.13 plus 38 resolved transitive packages (all
  permissive); `THIRD_PARTY_NOTICES.md` and `licenses/rust/` list versions, license expressions,
  usage and copied license texts for all 84 lockfile packages.

## M2 P1 round: signed outbound webhooks and RTMPS/RIST peer verification (2026-12-19)

- **Module `src/webhooks.rs` (new)**: `WebhookStore` is a cloneable `Arc<Mutex<WebhookInner>>`
  shared handle held in `AppState.webhooks` (Default and `from_persist_json`). Inner state:
  `subscriptions` (`WebhookSubscription`: id, validated name, URL, secret, normalized event
  filter, enabled, created/updated ms, `WebhookStats`), monotonic `next_id`, bounded `VecDeque`
  delivery log (newest first, max 200, entries never include secrets or signatures) and a lazy
  `SyncSender<DeliveryJob>` (bounded `sync_channel(256)`). `snapshot_json`/`from_snapshot_json`
  serialize `{"next_id","items"}` (items include secret + stats for persistence only); public
  JSON (`to_public_json`) replaces the secret with `has_secret: true`. URL validation requires a
  lowercase `http://`/`https://` scheme, non-empty host, valid port, no userinfo/fragment/
  whitespace/control/backslash/non-ASCII; events must be `"*"` or a non-empty subset of
  `KNOWN_EVENTS`; secrets are 8..=256 non-control characters.
- **Envelope, signing, transport**: `build_envelope` emits `{"id","type","timestamp",
  "timestamp_ms","data"}` (RFC 3339 ms via chrono, 64 KiB bound); `signature_header` uses the
  existing pure-std `sigv4::hmac_sha256`/`hex_encode` (no new dependencies) producing
  `X-OCStream-Signature: sha256=<hex>` over the exact body bytes. `build_request` adds
  `X-OCStream-Event`, `X-OCStream-Delivery`, `X-OCStream-Timestamp`, `X-OCStream-Attempt`,
  `Content-Type`, `Content-Length`, `User-Agent` and `Connection: close`. `attempt_delivery` uses
  `TcpStream` for `http://` and `rustls::StreamOwned` (`s3push::build_tls_client_config`,
  `s3push::tls_ca_file_path`, shared `looks_like_tls_error`/`tls_error_detail`) for `https://`;
  connect/read/write timeouts are 5 s (`DELIVERY_TIMEOUT`), response header reads are capped at
  16 KiB, status-only parsing, no redirects. Status classification: 2xx delivered; 429/5xx
  retryable; all other non-2xx final. `deliver_with_retries` performs at most 3 attempts, sleeping
  `RETRY_BACKOFF_MS` = 200 ms then 500 ms between retryable failures; transport errors are
  retryable; an invalid CA file fails without retry. `WebhookInner::apply_outcome` updates stats
  and prepends the log entry (truncated to 200); queue overflow records a `dropped` outcome via
  `enqueue_locked`.
- **Worker model**: the first enqueue starts a single named thread (`ocstream-webhooks`) owning
  the `Receiver` and a `Weak` to the inner state; it exits when the store is dropped. `emit`
  locks the store only to snapshot matching enabled subscriptions/secret copies and `try_send`
  jobs (bodies serialized once, one delivery id per target), so no lock is held during network
  I/O and callers never block on delivery. `enqueue_test` bypasses enabled/filter and returns the
  delivery id, event id and envelope. `deliveries_json` filters by webhook id and applies the
  clamped limit; queue/worker/log are runtime-only.
- **Persistence/rollback**: `AppState::to_persist_json` adds `"webhooks"`;
  `from_persist_json` treats a missing/null section as an empty store and validates present
  entries (positive unique ids, name/url/secret/events/enabled types and rules, stats fields,
  monotonic `next_id`). `route_with_token` captures `snapshot_persist()` before a persistable
  mutation and calls `restore_persist()` together with the normal `AppState` rollback when
  `state.save()` fails.
- **HTTP routes** (`src/http.rs`): `list_webhooks_route`, `create_webhook_route`,
  `get_webhook_route`, `update_webhook_route`, `remove_webhook_route`, `test_webhook_route`,
  `webhook_deliveries_route`, `webhook_events_route` with `parse_webhook_id`,
  `parse_webhook_events_field`, `query_value` and `is_reserved_webhook_segment`; `known_path`
  includes the new paths; all `/api/webhooks*` routes are covered by the existing REST token
  auth gate. Error mapping: `WebhookError::Invalid` -> 400, `NotFound` -> 404, reserved literal
  ids on update/delete -> 405.
- **Event wiring**: `materialize_package` emits `package.materialization.completed` (package id,
  type, directory, files, count) / `.failed` (package id, type, error). `create_channel` emits
  `channel.created`; `channel_action` emits `channel.started` / `.stopped` with the channel JSON.
  `live_publish_start_route` emits `live.publish.started` with `{"job": job}` on accept and
  `live.publish.failed` with stage/request fingerprint/error on validation or start failures.
  `src/live_publish.rs` adds `PublishEvent` (`Completed`/`Failed`/`Stopped`) and
  `PublishEventSink = Arc<dyn Fn(PublishEvent, Value) + Send + Sync>` stored in
  `PublisherTable.event_sink` (installed by `LivePublisher::set_event_sink`). `Job::refresh`
  returns the transition when it leaves `Running` (natural exit -> Completed/Failed,
  try_wait error -> Failed, timeout watchdog -> Failed after `terminate(TimedOut)`), and
  `refresh_all`/`status_json`/`stop`/`cancel`/`stop_all`/watchdog emit it while holding the table
  lock (the sink must not call back into the publisher; `webhooks::live_publish_event_sink`
  only enqueues). `live_publisher_with_webhooks` wires the sink for every `AppState` created via
  `Default`/`from_persist_json`. Stop/cancel emit `Stopped`; already-finished stop/cancel emit
  nothing.
- **RTMPS/RIST**: `PublishRequest` gains optional `tls_ca_file` (accepted only for `rtmps`,
  readable regular file, no whitespace/control, <= 1024 chars); `build_args` appends
  `-ca_file <path>` after `-f flv` and before the target. `tests/live_publish_test.rs` adds
  `generate_pki`, `rtmps_server_config`, `run_rtmps_proxy_connection` (a single-connection
  in-process `rustls` TLS terminator pumping binary plaintext RTMP both ways with bounded polling
  and recording negotiated version/handshake kind) and `spawn_rtmps_proxy`, used by
  `live_publish_rtmps_and_rist_real_loopback_peers`. Rationale: installed ffmpeg 9.0.2
  (`--enable-gnutls --enable-librist --enable-libsrt`) rejects `-listen 1 -i rtmps://...` with
  `rtmp_listen not available for rtmps` and verifies the peer certificate (self-signed test peer
  fails with `Peer certificate failed verification` unless the CA is passed with `-ca_file`),
  hence the local TLS terminator + `tls_ca_file`; RIST uses ffmpeg's librist listener directly.
- **UI**: `ui/index.html` adds the eighth `Webhooks` settings tab/panel (`webhook-form`,
  `webhook-events`, `webhook-list`, `webhook-deliveries-table`, `webhook-refresh`), `ui/app.js`
  adds `renderWebhookEvents`, `renderWebhooks`, `loadWebhooks`, `resetWebhookForm`,
  `editWebhook`, `saveWebhook`, `testWebhook`, `removeWebhook` (DOM nodes via `el()`, no
  `innerHTML`), opens/refreshes the tab from Settings, and adds `zh-Hant` dictionary entries
  and dynamic rules for the new labels/messages; `ui/style.css` adds `.fieldset-plain`,
  `.check-grid`, `.webhook-events`. `src/ui.rs` tests expect eight tabs in order and assert the
  new markers/translations.
- **Licensing**: no new crates; `Cargo.toml`, `Cargo.lock`, `THIRD_PARTY_NOTICES.md` and
  `licenses/` are unchanged (HMAC-SHA256 and hex come from existing `sigv4.rs`; HTTPS reuses
  existing `rustls`/`rustls-native-certs`/`rustls-pemfile`; tests reuse dev-dependency `rcgen`).
- **Verification**: `tests/webhooks_test.rs` (6 tests) and the new
  `tests/live_publish_test.rs::live_publish_rtmps_and_rist_real_loopback_peers`, plus unit tests
  in `src/webhooks.rs` (URL/validation rules, RFC 4231 HMAC vector, store CRUD/redaction,
  snapshot round-trip/validation, event filtering, bounded log) and `src/live_publish.rs`
  (`tls_ca_file` validation/argv tests).
- **Remaining gaps**: no durable outbox or dead-letter store (queued/in-flight deliveries and
  the 200-entry log are lost on restart; delivery is at-least-once per queued job without
  cross-restart ordering), redirects are not followed, stats persistence waits for the next
  state save, and there is no verification-disable switch for RTMPS (custom private CAs must be
  passed per job with `tls_ca_file`).
