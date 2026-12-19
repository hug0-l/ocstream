# OpenCapture Stream

OpenCapture Stream is the clean-room Rust implementation of the `stream` product in the
OpenCapture suite. This repository contains the standalone product crate and binary, `ocstream`.

Own branding only: the product identity, service names, configuration contracts, HTTP API,
placeholder OIDs and localhost defaults in this repository are OpenCapture's own. No third-party
product marks, assets, binaries, SDKs, documentation, or endpoints are used.

## Identity

| Field | Value |
|---|---|
| Bundle id | `stream` |
| Product | **OpenCapture Stream** |
| Service name | **OpenCapture Stream Service** |
| Executable | `ocstream.exe` |
| Install directory | `Stream Server` |
| Shared suite persistence role | **OpenCapture Persistence Service** |
| Requirement prefix | `LV-` |
| Spec reference | `cleanroom-spec/local design notes` |
| Version | `ocstream` crate version (`0.1.0`) |

`ocstream version` prints only `OpenCapture Stream <crate version>`; no third-party version or
branding is reported.

## Current scope

This is the standalone product slice (state-file persistence, real worker child processes, real
ffmpeg-backed output package materialization, SigV4 HTTP(S) push and a bounded outbound live
publisher; no capture-card/NDI/ST2110 ingest pipeline yet):

- [x] Product, service, install, specification and shared persistence-role identity (`identity.rs`)
- [x] Channel state machine, in-memory channel manager, worker snapshot and **real per-channel
      worker child processes** (`channel.rs`, `worker.rs`): `start` spawns three
      `ocstream worker --kind ... --channel <id> [--id <guid>]` children through
      `Command::new(current_exe)`; `stop` kills `program`/`preview` while `encode` drains;
      `complete` kills `encode`; `fail`/`remove`/drop kill all children; `/api/workers` rows and
      channel action replies expose live PIDs
- [x] Output package model and store (`packages.rs`): `PackageType` with the eleven evidence
      lowercase strings (`hls`, `dash`, `rtmp`, `mp4`, `youtubelive`, `facebooklive`,
      `transportstream`, `cmaf`, `periscope`, `rtmpazure`, `mp3`), CRUD
      `GET/POST/PUT/DELETE /api/packages`, persisted in the state snapshot, and
      `POST /api/packages/{id}/materialize`:
      with a readable `source_file` ffmpeg builds real outputs for HLS, DASH, MP4, MPEG-TS
      (`transportstream`, `.ts` always), MP3 (`libmp3lame` with `libshine`/`mp3` encoder
      fallback, optional `mp3_encoder` override) and CMAF (fragmented MP4 HLS `index.m3u8` +
      `init.mp4` + `seg*.m4s` and DASH `manifest.mpd` + `init-stream*.m4s` +
      `chunk-stream*.m4s`); without a source minimal placeholder files are written; live/platform
      types (`rtmp`, `youtubelive`, `facebooklive`, `periscope`, `rtmpazure`) never fake media:
      without a target they emit an explicit `descriptor.json` (`"kind":"live_publish_destination"`,
      `"media_produced":false`), and with a target materialization refuses and points at
      `POST /api/live/publish`
- [x] S3-compatible push/deploy output configuration validation with configurable `region`
      (default `us-east-1`; `outputs.rs`), pure-std SHA-256/HMAC-SHA256/AWS SigV4 (`sigv4.rs`), and
      `POST /api/outputs/push` uploading via a path-style HTTP `PUT` with unchanged AWS4-HMAC-SHA256
      signing headers: `http://` uses the built-in `TcpStream` client and `https://` uses real
      `rustls` TLS 1.2/1.3 with certificate-chain and hostname verification against the platform
      public roots plus an optional extra CA PEM configured in `OCSTREAM_TLS_CA_FILE` (details in
      the HTTPS trust section), recording attempts/results in `AppState::last_push` (`S3PushState`)
- [x] Bounded outbound live publisher (`live_publish.rs`): `GET/POST /api/live/publish`,
      `GET /api/live/publish/{id}` and `POST /api/live/publish/{id}/{stop|cancel}` start long-running
      ffmpeg children with explicit argv (never a shell) for `rtmp`/`rtmps` (FLV, H.264/AAC),
      `srt`, `rist`, `mpegts` (TCP/UDP), `udp`, `rtp` (`rtp_mpegts`) and `tcp`; jobs honor the
      hwaccel encoder/capacity policy with CPU fallback for hardware init failures, expose
      PID/status/exit code/args/bounded stderr, enforce a concurrency bound, history cap and hard
      per-job timeout watchdog, and kill/reap children on stop, cancel, timeout or drop; `rtmps`
      accepts an optional `tls_ca_file` PEM bundle passed to ffmpeg as `-ca_file`
- [x] Outbound event webhooks (`webhooks.rs`, M2 P1): persisted subscriptions
      (`GET/POST /api/webhooks`, `GET/PUT/DELETE /api/webhooks/{id}`,
      `POST /api/webhooks/{id}/test`, `GET /api/webhooks/{deliveries|{id}/deliveries}`,
      `GET /api/webhooks/events`) with validated `http://`/`https://` URLs, per-webhook signing
      secret (write-only: never returned by list/get/create/update/delete responses), event filter
      (`*` or the nine known event types), enabled flag, created/updated timestamps and delivery
      statistics; JSON envelope `{"id","type","timestamp","timestamp_ms","data"}` signed with
      `X-OCStream-Signature: sha256=<HMAC-SHA256(secret, body)>`, explicit 5 s connect/read/write
      timeouts, bounded request/response/log/queue sizes, `rustls` HTTPS verification using the
      same trust logic as S3 push (platform roots + optional `OCSTREAM_TLS_CA_FILE`), background
      bounded single-worker queue (no mutex held across network I/O) and at most 3 attempts with
      bounded 200/500 ms backoff for transport errors, `5xx` and `429` (other `4xx`/`3xx` are
      final after one attempt); events fire on package materialization completed/failed, live
      publish started/completed/failed/stopped, channel created/started/stopped
- [x] SNMP agent configuration validation and a configurable clean-room placeholder OID map
      (`snmp.rs`)
- [x] Std-only HTTP/1.1 JSON server, Content-Length body parsing and the control API
      (`http.rs`), including capture sources, programs, schedules, seven-section settings,
      validated output updates, atomic configuration import and the asset library
      (`store.rs`, files under `data/assets/`)
- [x] Embedded Web GUI control room (`ui.rs` + `ui/index.html`, `ui/app.js`, `ui/style.css`,
      `ui/preview-*.html`, `ui/preview.js`, `ui/preview.css`):
      server-account Sign In with expiring session tokens (PBKDF2 over the stored user directory,
      `POST /api/login` / `POST /api/logout` / `POST /api/password`, role/ApiAccess enforcement when
      `require_api_token` is on) and an automatic local demo fallback (`admin` + any non-empty
      password) while the user store is empty, SPA shell with Sources / Programs / Encoders /
      Packages / Channels navigation plus Workers / SNMP diagnostics, functional CRUD screens for
      sources, programs, assets, schedules and channels, nested program editing (renditions,
      segments, materials, trigger conditions, audio tracks, drag/resize preview stage), encoder
      stream presets and validated codec editors, package variants / configuration / materialization /
      per-variant playlists/manifests + master playlist (real per-variant ffmpeg transcoding to the
      variant's configured resolution/bitrate/codec when a source exists; HLS master `BANDWIDTH`,
      `RESOLUTION` and `CODECS` are measured post-encode with ffprobe on the generated variant
      segments), standards-compliant QR code preview (`POST /api/qr`, ECC L/M/Q/H, versions 1..=40,
      numeric / alphanumeric / byte mode selection) with an error-correction selector and mode
      details, real caption track upload (WebVTT with regions/settings/voice tags, SRT, SCC with
      CEA-608 pop-on/direct/roll-up, colors, special and extended characters, inline, cues JSON),
      sanitized WebVTT STYLE subset (color, background-color, text-align, position) applied to the
      styled timeline overlay, SCC/WebVTT/SRT export, optional same-origin live HLS video preview via
      a locally vendored hls.js/dash.js player with own fallback and `/live/captions/...` screen,
      structured recurring schedule events with a persisted IANA timezone selector (DST-aware) plus
      legacy fixed-offset fallback, monthly anchor-day / Nth-weekday / all-matching-weekdays modes,
      standalone HLS and MPEG-DASH preview pages with shared manifest parsing
      (`preview-parse.js`: HLS variants + `EXT-X-MEDIA` alternate renditions; DASH BaseURL,
      SegmentTemplate/Timeline, SegmentList, SegmentBase, multi-Period timelines, `ContentProtection`
      DRM detection, XLink references and EventStream/Event events) and rendition switching for HLS
      variants, alternate audio/subtitles and DASH Representations, editable Packages/outputs
      configuration, eight-tab editable Settings (including the Webhooks tab with subscription
      form, test delivery, stats and bounded delivery history) with an English / Traditional Chinese (`zh-Hant`)
      language selector (`localStorage`) including dynamic toasts/statuses/tooltips, real
      configuration import/export, real asset upload and real `POST /api/command` Protocol Console
- [x] Restart persistence: full `AppState` (channels incl. state/workers, sources, programs,
      packages incl. variants, encoders incl. streams, schedules incl. recurrence fields + `fired`
      + `next_schedule_id`, settings, outputs incl. `region`, SNMP, OIDs, `users`, `auth` and
      `webhooks` subscriptions incl. signing secrets and delivery stats; not asset bytes,
      materialized package files, transient push state, runtime login sessions, live publish jobs
      or the webhook delivery log/queue)
      serialized to `./data/ocstream-state.json`
      (override: `OCSTREAM_STATE_PATH`), loaded on startup via `AppState::load_or_new`, saved
      atomically after every successful mutating HTTP route and protocol command with in-memory
      rollback + `500` on save failure
- [x] Schedule executor: `AppState::tick_schedules(now_ms)` starts due `Waiting` channels
      (`fired` for one-off schedules; recurring `daily`/`weekly`/`monthly` schedules honor
      `weekdays` (S M T W T F S), local event-time windows (`time_start`..`time_end`, including
      overnight windows) and weekday/month-end matching evaluated in the schedule's local wall
      clock via persisted IANA `timezone` when configured (DST-aware, with the legacy
      `tz_offset_minutes` fixed offset as fallback when no zone is set; default 0 = UTC),
      month-end anchors (`month_day`), monthly modes `anchor_day` / `nth_weekday` (with signed
      `ordinal` 1..=5 or -5..=-1) / `all_matching_weekdays`, `range_start_ms`/`range_end_ms` and
      `end_ms`, skipping non-matching days and missed windows before re-arming; monthly
      `anchor_day` recurrence applies `weekdays` as an extra filter on the anchor day so months
      whose anchor falls on another weekday are skipped), runs inside the
      non-blocking 200 ms `serve` loop, and is exposed deterministically as `POST /api/schedules/tick`
- [x] CLI: `version`, `serve <port>`, `serve-ws <port>`, `gen-config <path>`, plus the hidden
      internal `worker --kind program|encode|preview --channel <id> [--id <guid>]` child loop
      (`main.rs`, `worker.rs`)
- [x] Unit, HTTP TCP round-trip, WebSocket, CLI, real-worker-process, package-manifest and
      local-mock-S3-push integration tests

Not in this slice: media capture/encode/preview orchestration beyond the documented ffmpeg
pipeline helpers, gRPC, a Windows service/MSI installer, inbound TLS/HTTPS listeners (the HTTP API
and WebSocket listener still speak plain HTTP/WS on loopback; outbound `https://` S3 push has real
verified TLS, inbound TLS listeners remain a gap), SNMP packet processing beyond the documented
agent, and loading a generated `gen-config` document into `serve`. Outbound live publishing is
verified locally with loopback peers for RTMP, SRT, RIST, UDP, TCP and RTP, and for RTMPS through a
local `rustls` TLS 1.3 terminator in front of an ffmpeg RTMP receiver (the installed ffmpeg's
`rtmps` protocol refuses listen mode with `rtmp_listen not available for rtmps`); the RTMPS test
trusts an ephemeral test CA through `tls_ca_file` and keeps certificate/hostname verification on.
Without `tls_ca_file`, `rtmps` server-certificate trust comes from the installed ffmpeg build's
protocol stack (there is no global OCSTREAM TLS option for `rtmps` publishing; no switch disables
verification). `serve` and `serve-ws` load the JSON state file and bind loopback only;
uploaded assets are decoded and written to `data/assets/` on disk as separate files (their bytes
are not stored in the state JSON) and materialized package files live under `data/packages/<id>/`
(also not stored in the state JSON). The standalone WebSocket command listener is started
separately with `serve-ws <port>`. Runtime login sessions, the push queue, live publish jobs,
the webhook delivery log and pending webhook queue, and `last_push` are held in memory only and
are not persisted, so restarting the server clears them (webhook subscriptions and their
persisted delivery statistics survive restarts).

## Build and run

```sh
cargo test -q
cargo test --all-targets
```

CLI:

```sh
ocstream version
ocstream serve 8080
ocstream serve-ws 8083
ocstream gen-config ocstream.json
# Internal worker child (normally spawned by `ChannelManager::start`, not listed in --help):
ocstream worker --kind program|encode|preview --channel <id> [--id <guid>]
```

With Cargo, use `cargo run -- version`, `cargo run -- serve 8080`, or
`cargo run -- gen-config ocstream.json`. The hidden `worker` command prints one JSON `ready` line
(`{"event":"ready","pid":N,"kind":"program","channel":1,"id":"<guid>","ts_ms":N}`) on stdout,
then a JSON `heartbeat` line every 500 ms (`seq` increments), and exits cleanly with an `exit`
line (`"reason":"stdin_eof"`) when stdin reaches EOF; it also exits on broken stdout or any
SIGTERM/kill. Malformed worker arguments exit `64` without printing usage in the public help.

- `serve <port>` loads the state file, binds `127.0.0.1:<port>` (port `1..=65535`) and serves the
  JSON API and the Web GUI (`http://127.0.0.1:<port>/`) until interrupted. The startup line on
  stderr includes the state file path, e.g.
  `ocstream: HTTP API listening on http://127.0.0.1:8080 (state file: ./data/ocstream-state.json; Ctrl+C to stop)`.
  If the state file exists but is corrupt/invalid, `serve` prints `ocstream: cannot load state ...`
  and exits with code `1` without binding or overwriting the file.
- The state path is `./data/ocstream-state.json` relative to the working directory by default,
  overridable with the environment variable `OCSTREAM_STATE_PATH` (an empty value falls back to the
  default). Missing parent directories are created on save. `serve-ws` uses and prints the same
  state file. See [State persistence and schedule executor](#state-persistence-and-schedule-executor).
- `gen-config <path>` is unchanged: it writes a pretty-printed JSON document with `product`,
  `outputs`, `snmp` and `snmp_oids` sections. It uses the same defaults as `AppState::new()` and
  exits with code 74 if the file cannot be written. Its output is not the state-file format.

## HTTP API

All `/health` and `/api/*` responses are JSON with `Content-Type: application/json; charset=utf-8`,
`Content-Length` and `Connection: close`. Requests are one per connection over HTTP/1.1. The Web
GUI asset routes (`GET /`, `GET /ui/app.js`, `GET /ui/style.css`) are listed after the JSON table
and return HTML, JavaScript and CSS instead.

| Method | Path | Body | Success | Result |
|---|---|---|---|---|
| GET | `/health` | – | 200 | `{"status":"ok","product":"OpenCapture Stream","service":"OpenCapture Stream Service"}` |
| GET | `/api/version` | – | 200 | `{"id":"stream","name":"OpenCapture Stream","version":"0.1.0"}` |
| GET | `/api/channels` | – | 200 | `{"channels":[...]}` in creation order |
| POST | `/api/channels` | `{"name":"Studio A","source":"sdi://1", ...optional metadata}` | 201 | `{"ok":true,"id":1,"channel":{...}}` |
| PUT | `/api/channels/{id}` | partial channel fields | 200 | `{"ok":true,"channel":{...}}` |
| POST | `/api/channels/{id}/start` | ignored (empty or `Content-Length: 0`) | 200 | `{"ok":true,"state":"Recording","channel":{...},"workers":[{"channel_id":1,"channel_name":"...","kind":"program","running":true,"pid":1234},...]}` (spawns three real worker children) |
| POST | `/api/channels/{id}/stop` | ignored | 200 | `{"ok":true,"state":"Pending","channel":{...},"workers":[...]}` (kills program + preview children; encode drains) |
| POST | `/api/channels/{id}/complete` | ignored | 200 | `{"ok":true,"state":"Complete","channel":{...},"workers":[...]}` (kills the encode child) |
| GET | `/api/workers` | – | 200 | `{"workers":[{"channel_id":1,"channel_name":"...","kind":"program","running":true,"pid":1234},...],"active":N,"total":M}` (`pid` is `null` when the worker is not running) |
| GET | `/api/sources` | – | 200 | `{"sources":[...]}` |
| POST | `/api/sources` | `{"name":"Cam 1","kind":"SDI","url":"sdi://1","config":{}}` | 201 | `{"ok":true,"id":1,"source":{...}}` |
| PUT | `/api/sources/{id}` | partial source fields | 200 | `{"ok":true,"source":{...}}` |
| DELETE | `/api/sources/{id}` | – | 200 | `{"ok":true,"id":1,"removed":{...}}` |
| GET | `/api/programs` | – | 200 | `{"programs":[...]}` |
| POST | `/api/programs` | `{"name":"News","description":"...","renditions":["1080p"]}` | 201 | `{"ok":true,"id":1,"program":{...}}` |
| GET | `/api/programs/{id}` | – | 200 | `{"program":{...}}` |
| PUT | `/api/programs/{id}` | partial program fields (`name`, `description`, `renditions`; renditions may be strings or structured `{name,audio_tracks,segments,materials}` objects) | 200 | `{"ok":true,"program":{...}}` |
| POST | `/api/programs/{id}/copy` | – | 201 | `{"ok":true,"id":2,"program":{...}}` (full rendition tree copied, name `<name> copy`) |
| PUT | `/api/programs/{id}/renditions/{ri}/segments/{si}/conditions` | `{"start"?:{"type","value"?,"offset_ms"?},"end"?:...}` (null clears a side) | 200 | `{"ok":true,"program":{...},"rendition_index":0,"segment_index":0,"segment":{...}}` |
| PUT | `/api/programs/{id}/renditions/{ri}/audio-tracks` | `{"audio_tracks":[{"name":"Main","language"?:"en","channels"?:2,"description"?:"..."}]}` | 200 | `{"ok":true,"program":{...},"rendition_index":0,"rendition":{...}}` |
| GET | `/api/encoders` | – | 200 | `{"encoders":[{"id","name","encoder_type","streams":[...]}],"presets":[...]}` |
| GET | `/api/encoders/presets` | – | 200 | `{"presets":[...]}` |
| POST | `/api/encoders` | `{"name":"Main","encoder_type"?:"software\|hardware\|custom"}` | 201 | `{"ok":true,"id":1,"encoder":{...}}` |
| GET | `/api/encoders/{id}` | – | 200 | `{"encoder":{...}}` |
| PUT | `/api/encoders/{id}` | `{"name"?, "encoder_type"?}` | 200 | `{"ok":true,"encoder":{...}}` |
| DELETE | `/api/encoders/{id}` | – | 200 | `{"ok":true,"id":1,"removed":{...}}` |
| POST | `/api/encoders/{id}/copy` | – | 201 | `{"ok":true,"id":2,"encoder":{...}}` (streams copied with fresh ids) |
| POST | `/api/encoders/{id}/streams` | `{"preset":"H.264 1080p30"}` or `{"preset":"*"}` (all presets) or custom `{name,video_codec,video_profile,width,height,framerate,video_bitrate_kbps,rate_control,keyframe_interval,audio_codec,audio_bitrate_kbps,audio_sample_rate,audio_channels}` | 201 | `{"ok":true,"stream":{...},"streams":[...],"encoder":{...}}`; all-presets returns `{"ok":true,"added":N,"streams_added":[...],"encoder":{...}}` |
| PUT | `/api/encoders/{id}/streams/{sid}` | partial stream fields | 200 | `{"ok":true,"stream":{...},"streams":[...],"encoder":{...}}` |
| DELETE | `/api/encoders/{id}/streams/{sid}` | – | 200 | `{"ok":true,"id":sid,"removed":{...},"encoder":{...}}` |
| POST | `/api/encoders/{id}/streams/{sid}/copy` | – | 201 | `{"ok":true,"stream":{...},"streams":[...],"encoder":{...}}` |
| GET | `/api/packages` | - | 200 | `{"packages":[{"id","name","package_type","channel_id","config","variants":[...]}]}` |
| POST | `/api/packages` | `{"name":"HLS","package_type":"hls","channel_id"?:1,"config"?:{}}` | 201 | `{"ok":true,"id":1,"package":{...}}` |
| GET | `/api/packages/{id}` | - | 200 | `{"package":{...}}` |
| PUT | `/api/packages/{id}` | partial package fields (`name`, `package_type`, `channel_id` incl. `null` to clear, `config`) | 200 | `{"ok":true,"package":{...}}` |
| DELETE | `/api/packages/{id}` | - | 200 | `{"ok":true,"id":1,"removed":{...}}` |
| POST | `/api/packages/{id}/copy` | - | 201 | `{"ok":true,"id":2,"package":{...}}` (config + variants copied) |
| POST | `/api/packages/{id}/materialize` | ignored | 200 (500 when a live type has a configured target) | `{"ok":true,"id":1,"package_type":"hls","directory":"data/packages/1","files":[...],"written":[...],"package":{...}}`; a readable `source_file` (variant config first, then package config) runs ffmpeg: `hls` writes a VOD playlist + TS segments, `dash` a static MPD + `init-stream*.m4s`/`chunk-stream*.m4s` in the package dir, `mp4` `<stem>.mp4`, `transportstream` `<stem>.ts` (always, copied or transcoded for variants), `mp3` `<stem>.mp3` (real audio encode, optional `audio_bitrate_kbps` 16..=320 default 192, optional `mp3_encoder` with fallback `libmp3lame` → `libshine` → `mp3`), `cmaf` fragmented MP4 HLS (`index.m3u8` with `EXT-X-MAP:URI="init.mp4"`, `init.mp4`, `seg*.m4s`) plus DASH (`manifest.mpd`, `init-stream*.m4s`, `chunk-stream*.m4s`); packages with variants also write `variants/<vid>/…` (same per-type layout, transcoded ladder) and an HLS `master.m3u8`; without a source minimal placeholders are written; live/platform types (`rtmp`, `youtubelive`, `facebooklive`, `periscope`, `rtmpazure`) write only an explicit destination `descriptor.json` (`kind:"live_publish_destination"`, `media_produced:false`) when no target is configured, and return 500 pointing at `POST /api/live/publish` when `target`/`publish_url`/`destination_url`/`rtmp_url` is set |
| GET | `/api/packages/{id}/materialization` | – | 200 | `{"id","package_type","directory","materialized":bool,"manifest","manifest_file":{...}|null,"files":[{"name","size"}],"stream_url","preview_page","hls_preview","dash_preview","master_url","master_preview","variants":[{"id","name","rendition","materialized","manifest","files","stream_url","preview_page",...}]}` (file names are relative, including `variants/<vid>/…`) |
| GET | `/api/packages/{id}/preview` | – | 200 | materialization fields plus `"package":{...}` (top-level/master/variant URLs point at `/preview/hls.html?stream=…` / `/preview/dash.html?stream=…` and `/packages/{id}/…`) |
| GET | `/api/packages/{id}/variants` | – | 200 | `{"package_id":1,"variants":[{"id","name","rendition","video_stream","audio_stream","config"}]}` |
| POST | `/api/packages/{id}/variants` | `{"name":"1080p","rendition"?:"1080p","video_stream"?:"video-0","audio_stream"?:"audio-0","config"?:{}}` | 201 | `{"ok":true,"variant":{...},"package":{...}}` |
| PUT | `/api/packages/{id}/variants/{vid}` | partial variant fields | 200 | `{"ok":true,"variant":{...},"package":{...}}` |
| DELETE | `/api/packages/{id}/variants/{vid}` | – | 200 | `{"ok":true,"id":vid,"removed":{...},"package":{...}}` |
| POST | `/api/packages/{id}/variants/{vid}/copy` | – | 201 | `{"ok":true,"variant":{...},"package":{...}}` |
| POST | `/api/channels/{id}/preview` | ignored | 200 | `{"ok":true,"channel_id":1,"preview":{"channel_id","machine_id":"local","captioning":bool,"video_stream","audio_stream","program","source","path":"/live/captions/local/1","hash":"#/live/captions/local/1","cue_source":"channel\|generated\|none","cue_count":N,"captions":[{"start_ms","end_ms","text","settings","region","speaker"}],"preview_available":bool,"preview_url":null\|"/channels/1/live/index.m3u8","preview_message":"..."}}` (read-only; stored `caption_cues` win, captioning-enabled channels without cues fall back to generated samples; `preview_url` is present when the channel media-pipeline output directory contains `index.m3u8`) |
| GET | `/api/channels/{id}/captions` | - | 200 | `{"ok":true,"channel_id":1,"captioning":bool,"count":N,"cues":[{"start_ms","end_ms","text","settings","region","speaker"}]}` |
| PUT/POST | `/api/channels/{id}/captions` | `{"content":"WEBVTT... / SRT / Scenarist_SCC... / inline lines / cues JSON","format"?:"vtt\|srt\|scc\|inline\|cues"}` or `{"cues":[...]}` | 200 | `{"ok":true,"channel_id":1,"count":N,"cues":[...],"channel":{...}}` (WebVTT cue settings/regions/voice tags preserved as `settings`/`region`/`speaker`; sanitized WebVTT `STYLE` subset `color`/`background-color`/`text-align`/`position` stored per cue as `style`; SCC CEA-608 pop-on/direct/roll-up text, mid-row/background colors, special North American and extended Spanish/French/Portuguese/German/Danish characters decoded; invalid or empty caption input is `400`; at most 500 cues, 500 chars per cue) |
| DELETE | `/api/channels/{id}/captions` | – | 200 | `{"ok":true,"channel_id":1,"count":0,"cues":[],"channel":{...}}` |
| GET | `/api/channels/{id}/captions/export` | optional `?format=scc\|cea608\|vtt\|srt` (default `scc`) | 200 | `{"ok":true,"channel_id":1,"format":"scc\|vtt\|srt","count":N,"filename":"channel-1.scc","content":"...","cues":[...]}` (exports stored cues; `scc`/`cea608` emit Scenarist SCC pop-on CEA-608 with colors/special/extended characters; empty cue list is `400`) |
| POST | `/api/channels/{id}/captions/export` | `{"format"?:"scc\|cea608\|vtt\|srt","cues"?:[...]}` | 200 | Same shape as GET; exports the supplied cues (validated/sanitized) without changing stored cues |
| POST | `/api/qr` | `{"text":"http://.../preview/hls.html?stream=...","ecc"?:"L\|M\|Q\|H"}` (numeric up to 7089 digits, alphanumeric up to 4296 chars, byte up to 2953 bytes at ECC L / version 40) | 200 | `{"ok":true,"payload","ecc":"L..H","version":1..=40,"size":17+4*version,"mask":0..=7,"mode":"numeric\|alphanumeric\|byte","utf8_eci":bool,"encoding":"iso-8859-1"\|"utf-8","modules":["0101...",...],"svg":"<svg ...>"}` - standards-compliant QR Code (compact numeric/alphanumeric/byte segment mode selection, all ECC levels L/M/Q/H, versions 1..=40, Reed-Solomon + masking, UTF-8 ECI assignment 26 for non-ASCII byte payloads); never mutates state |
| DELETE | `/api/programs/{id}` | – | 200 | `{"ok":true,"id":1,"removed":{...}}` |
| GET | `/api/assets` | – | 200 | `{"assets":[{"name":"...","size":N}]}` |
| POST | `/api/assets` | `{"name":"logo.png","content_base64":"..."}` | 201 | `{"ok":true,"asset":{"name":"logo.png","size":N}}` |
| DELETE | `/api/assets/{name}` | – | 200 | `{"ok":true,"name":"logo.png"}` |
| GET | `/api/schedules` | - | 200 | `{"schedules":[{"id","channel_id","start_ms","end_ms","note","fired","recurrence","weekdays","month_day","timezone","tz_offset_minutes","monthly_mode","ordinal","range_start_ms","range_end_ms","time_start","time_end","title"}]}` |
| POST | `/api/schedules` | `{"channel_id":1,"start_ms":1700000000000,"note":"...", "recurrence"?:"once\|daily\|weekly\|monthly", "weekdays"?:[1,3,5], "month_day"?:1..31, "timezone"?:"America/New_York"\|null, "tz_offset_minutes"?:-840..840, "monthly_mode"?:"anchor_day\|nth_weekday\|all_matching_weekdays", "ordinal"?:1..5\|-5..-1, "end_ms"?:..., "range_start_ms"?:..., "range_end_ms"?:..., "time_start"?:"09:00", "time_end"?:"10:00", "title"?:"..."}` | 201 | `{"ok":true,"id":1,"schedule":{...}}` (new schedule has `"fired":false`, `"recurrence":"once"` by default, `timezone` defaults to `null` with `tz_offset_minutes` `0` (UTC); monthly `anchor_day` schedules derive `month_day` from the local date of `start_ms` in `timezone` when set; `nth_weekday` requires at most one weekday and an ordinal in 1..=5 or -5..=-1; `all_matching_weekdays` requires a non-empty weekday list; invalid IANA `timezone`, `end_ms <= start_ms`, `range_end_ms < range_start_ms` or out-of-range offset is `400`) |
| POST | `/api/schedules/{id}` | partial event fields (same keys as create plus `fired`) | 200 | `{"ok":true,"id":1,"schedule":{...}}` (existing `PUT /api/schedules/{id}` remains `405`; changing `timezone` without an explicit `month_day` re-derives the anchor day) |
| POST | `/api/schedules/tick` | optional `{"now_ms":1700000000000}` (empty body/`null`/omitted = current epoch ms) | 200 | `{"ok":true,"now_ms":N,"started":[channel ids]}` (one-off schedules set `fired`; recurring schedules run only on matching recurrence days/weekdays/wall-clock windows in the configured IANA `timezone` (DST-aware; legacy fixed `tz_offset_minutes` when unset), handle monthly `anchor_day`/`nth_weekday`/`all_matching_weekdays` modes, skip missed event-time and overnight windows, skip forward to `range_start_ms`, and advance `start_ms` to the next occurrence until `end_ms`/`range_end_ms` is exceeded) |
| DELETE | `/api/schedules/{id}` | – | 200 | `{"ok":true,"id":1,"removed":{...}}` |
| GET | `/api/settings` | – | 200 | `{"settings":{...seven tab objects...}}` |
| POST | `/api/settings` | partial (or `{"settings":{...}}`) settings patch | 200 | `{"ok":true,"settings":{...}}` |
| GET | `/api/outputs/config` | – | 200 | `{"outputs":{"endpoint":...,"bucket":...,"access_key":...,"secret_key":...,"mode":"push","region":"us-east-1"}}` |
| PUT/POST | `/api/outputs/config` | outputs object (or `{"outputs":{...}}`); `region` optional, defaults to `us-east-1`, and a region-less update keeps the current region | 200 | `{"ok":true,"outputs":{...}}` |
| POST | `/api/outputs/push` | `{"file_name":"index.m3u8","content_base64":"..."}` or `{"file_name":"seg.ts","path":"/path/to/seg.ts"}`, optional `"object":"key"` / `"s3_path":"prefix"`, `"compress_manifest"?:bool` | 200 | `{"ok":true,"file_name":"...","push":{S3PushState},"result":{"status":200,"region":"us-east-1","key":"...","url":"http://host/bucket/key or https://host/bucket/key","etag":...,"bytes_sent":N,"payload_sha256":"...","amz_date":"...","authorization":"AWS4-HMAC-SHA256 ..."}}`; `https://` uses verified TLS (`OCSTREAM_TLS_CA_FILE` adds an extra CA PEM; TLS/hostname failures return 502 with a clear `TLS ...` error) |
| GET | `/api/live/publish` | – | 200 | `{"ok":true,"jobs":[{"id","name","package_id","protocol","muxer","target","input","status":"running\|exited\|failed\|stopped\|cancelled\|timed_out","running":bool,"pid","exit_code","started_ms","finished_ms","elapsed_ms","timeout_secs","encoder","hardware","vendor","args":[...],"stderr":"...","stderr_truncated":bool,"stderr_bytes":N}],"running_count":N,"max_running":N,"max_history":N,"protocols":["rtmp","rtmps","srt","rist","mpegts","udp","rtp","tcp"]}` |
| POST | `/api/live/publish` | `{"protocol"?:"rtmp\|rtmps\|srt\|rist\|mpegts\|udp\|rtp\|tcp","target":"<scheme>://...","source_file"?: "<path>" \| "source_url"?: "<url>\|lavfi:<graph>", "loop"?:bool,"timeout_secs"?:1..=86400 (default 3600),"video_bitrate"?:"2500k","audio_bitrate"?:"128k","keyframe_secs"?:1..=60,"package_id"?:id,"name"?:"...","tls_ca_file"?:"<PEM CA path, rtmps only>","encode"?:{...} or top-level "prefer"/"threads"/"low_priority"/"encoder"/"codec"/...}` | 201 | `{"ok":true,"job":{...}}`; validation errors 400, concurrency/capacity bound 429, spawn failure 500. RTMP/RTMPS require an `app/stream` path and H.264/AAC (`-f flv`); `rtmps` accepts an optional readable `tls_ca_file` passed to ffmpeg as `-ca_file` (certificate/hostname verification stays enabled); SRT/RIST/MPEG-TS/UDP/TCP use `-f mpegts`; RTP uses `-f rtp_mpegts`; targets must include explicit host:port except RTMP/RTMPS and contain no whitespace/control characters. Arguments are passed as an argv vector (no shell) |
| GET | `/api/live/publish/{id}` | – | 200 | `{"ok":true,"job":{...}}` (refreshes live status; unknown id 404, bad id 400) |
| POST | `/api/live/publish/{id}/stop` | ignored | 200 | `{"ok":true,"stopped":bool,"already_finished":bool,"job":{...}}` (sends `q` to ffmpeg stdin, waits up to 2 s, then kills/reaps; finished jobs unchanged) |
| POST | `/api/live/publish/{id}/cancel` | ignored | 200 | `{"ok":true,"cancelled":bool,"already_finished":bool,"job":{...}}` (immediate kill/reap) |
| GET | `/api/webhooks` | – | 200 | `{"ok":true,"webhooks":[{"id","name","url","events","enabled","has_secret":true,"created_ms","updated_ms","stats":{"attempts","delivered","failed","dropped","last_status","last_error","last_attempt_ms","last_success_ms"}}],"events":[...9 known event types...],"test_event":"webhook.test","signature_header":"X-OCStream-Signature","max_attempts":3,"retry_backoff_ms":[200,500],"delivery_timeout_secs":5,"log_bound":200,"queue_bound":256}` (signing secrets are never returned) |
| POST | `/api/webhooks` | `{"name","url":"http://...\|https://...","secret":"8..=256 chars","events"? :["*"] \| ["channel.created",...],"enabled"?:true}` | 201 | `{"ok":true,"webhook":{...redacted...}}`; `400` on invalid name/url/secret/unknown event/empty filter |
| GET | `/api/webhooks/{id}` | – | 200 | `{"ok":true,"webhook":{...redacted...}}`; `404` unknown, `400` bad id |
| PUT/POST | `/api/webhooks/{id}` | partial `{"name"?,"url"?,"secret"?,"events"?,"enabled"?}`; omitted or blank `secret` keeps the stored signing secret, a non-empty one rotates it | 200 | `{"ok":true,"webhook":{...redacted...}}` |
| DELETE | `/api/webhooks/{id}` | – | 200 | `{"ok":true,"id":1,"removed":{...redacted...}}` |
| POST | `/api/webhooks/{id}/test` | optional `{"note":"..."}` | 202 | `{"ok":true,"queued":bool,"webhook_id":1,"delivery_id":"dlv_...","event_id":"evt_...","event":{envelope}}`; queues a `webhook.test` delivery to that hook regardless of enabled/filter |
| GET | `/api/webhooks/deliveries`, `/api/webhooks/{id}/deliveries` | optional `?limit=N` (1..=200, default 50) | 200 | `{"ok":true,"deliveries":[{"id","webhook_id","webhook_name","event_id","event_type","url","test":bool,"status":"delivered\|failed\|dropped","success":bool,"attempts":N,"http_status":N\|null,"error":null\|"...","duration_ms","enqueued_ms","completed_ms","attempt_log":[{"attempt","http_status","error","retryable","duration_ms"}]}],"retained":N,"bound":200,"limit":N}` newest first; in-memory bounded log (cleared on restart) |
| GET | `/api/webhooks/events` | – | 200 | `{"ok":true,"events":[...],"test_event":"webhook.test","signature_header":"X-OCStream-Signature","events_headers":["X-OCStream-Event","X-OCStream-Delivery","X-OCStream-Timestamp"]}` |
| POST | `/api/config/import` | `{"outputs"?,"settings"?,"sources"?,"programs"?,"schedules"?}` | 200 | `{"ok":true,"applied":[...],"counts":{...}}` |
| POST | `/api/command` | command envelope JSON | 200 | protocol reply envelope (see below) |
| GET | `/api/snmp` | – | 200 | `{"snmp":{...},"snmp_oids":{...},"valid":true,"error":null}` |
| GET/POST | `/api/users` | `GET` list; `POST` `{"user_name"\|"name","password","role"?,"permissions"?}` | 200/201 | `{"users"\|"user":{...}}` (GUID identifiers, PBKDF2 password hash never returned, roles Administrator/Operator/Viewer) |
| GET | `/api/users/{id}` | – | 200 | `{"user":{...}}` |
| GET | `/api/auth` | – | 200 | `{"require_api_token":bool,"env_override":bool,"effective_require_api_token":bool,"users_configured":bool,"users_count":N,"demo_fallback":bool,"session_ttl_ms":N,"session_remember_ttl_ms":N,"token_header":"token","required_permission":"ApiAccess","unauthorized_body":"..."}` (public; stays available when token enforcement is on) |
| POST | `/api/auth` | `{"require_api_token":bool}` | 200 | Updated auth document; protected like any `/api` route once enabled |
| POST | `/api/login` | `{"username"\|"user_name"\|"name","password","remember"?:bool}` | 200 | `{"ok":true,"token":"<64 hex>","expires_at_ms":N,"expires_in_ms":N,"remember":bool,"role":"...","api_access":bool,"user":{...}}` (verifies PBKDF2 against the user store, issues an expiring server-side session token: 8 h, or 7 days with `remember:true`; invalid credentials `401`, missing fields `400`; when the user store is empty `409 {"error":"...","demo_fallback":true}` so the UI keeps its local demo fallback; public even when `require_api_token` is on) |
| POST | `/api/logout` | optional `{"token":"..."}` (or `token` header) | 200 | `{"ok":true,"revoked":bool}` (revokes the session token; idempotent; public) |
| POST | `/api/password` | `{"old_password"\|"current_password","new_password"}` with `token` header/body | 200 | `{"ok":true,"token":"<new 64 hex>","expires_at_ms":N,"role":"...","api_access":bool,"user":{...}}` (verifies the current PBKDF2 hash, stores a freshly salted hash, revokes all sessions for that user and issues a new session token; wrong current password `403`, missing identity `401`, same password `400`, empty store `409` demo fallback) |
| GET | `/api/session` | – (with `token` header) | 200 | `{"ok":true,"user":{...},"role":"...","api_access":bool,"session":bool,"expires_at_ms":N\|null,"remember":bool}` (`401` without a valid static user GUID or unexpired session token) |
| GET | `/` | – | 200 | Web GUI document (`text/html; charset=utf-8`), `index.html` |
| GET | `/ui/app.js` | – | 200 | Web GUI script (`text/javascript; charset=utf-8`), `app.js` |
| GET | `/ui/style.css` | – | 200 | Web GUI stylesheet (`text/css; charset=utf-8`), `style.css` |
| GET | `/preview/hls.html` | optional `?stream=/packages/<id>/index.m3u8` | 200 | Standalone HLS preview page (`text/html`), same-origin `preview-parse.js`, `preview.js`, `preview.css` and locally vendored `vendor/hls.min.js` |
| GET | `/preview/dash.html` | optional `?stream=/packages/<id>/manifest.mpd` | 200 | Standalone MPEG-DASH preview page (`text/html`), locally vendored `vendor/dash.all.min.js` |
| GET | `/ui/preview-parse.js`, `/ui/preview.js`, `/ui/preview.css` | - | 200 | Shared standalone-preview HLS/DASH manifest parser (`OCPreviewParse`: HLS `EXT-X-MEDIA` alternate renditions, DASH BaseURL/SegmentTemplate/Timeline/SegmentList/SegmentBase/multi-Period/DRM/XLink/EventStream) / page script with HLS variant, alternate audio/subtitle and DASH Representation switching / stylesheet |
| GET | `/ui/vendor/hls.min.js`, `/ui/vendor/dash.all.min.js` | - | 200 | Locally vendored hls.js 1.7.5 (Apache-2.0) and dash.js 5.3.0 (BSD-3-Clause) players; see `THIRD_PARTY_NOTICES.md` and `licenses/` |
| GET | `/live/captions/{machine_id}/{channel_id}` | - | 200 | Serves the embedded SPA document for the in-app `#/live/captions/{machine_id}/{channel_id}` captioning preview screen (other methods `405`) |
| GET | `/packages/{id}/{file}` or `/packages/{id}/variants/{vid}/{file}` | - | 200 | Materialized package/variant artifact (`index.m3u8` `application/vnd.apple.mpegurl`, `master.m3u8`, `manifest.mpd` `application/dash+xml`, `.ts` `video/mp2t`, `.mp4`, `.m4s`, `descriptor.json`); each path segment must be allow-listed (max depth 3), traversal/unknown files `404`, non-GET `405` |
| GET | `/channels/{id}/live/{file}` | - | 200 | Same-origin live channel HLS preview artifact (`index.m3u8` `application/vnd.apple.mpegurl`, `.ts` `video/mp2t`, `.m4s`, `.mp4`) read from the channel's media-pipeline output directory (default `data/channels/<id>`); missing files/unknown channels `404`, non-GET `405` |

`GET /api/snmp` returns the current SNMP agent configuration (`snmp`), the placeholder/configurable
OID map (`snmp_oids`, same shape as the `gen-config` `snmp_oids` section), a combined `valid`
boolean and the first validation error as `error` (or `null`). The Web GUI treats a missing route
(404) as "SNMP panel unavailable", so the panel also works against servers without this route.

Asset routes accept an optional query string, ignore it, and respond with `Cache-Control: no-cache`,
`X-Content-Type-Options: nosniff`, `Referrer-Policy: no-referrer` and a strict
`Content-Security-Policy` (`default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'
data:; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'`). A non-GET
method on an asset route is `405 {"error":"method not allowed"}`; unknown asset paths are `404`.
In library terms `http::route()` remains the JSON-only router, while `http::route_http()` is the
full router (embedded assets plus JSON API) used by `handle_connection()`.

A channel object is (optional metadata fields default to empty strings / `false` when omitted):

```json
{
  "id": 1,
  "name": "Studio A",
  "source": "sdi://1",
  "state": "Waiting",
  "workers": { "program": false, "encode": false, "preview": false },
  "description": "Main studio",
  "program": "News",
  "video_stream": "video-0",
  "audio_stream": "audio-0",
  "captioning": false,
  "package": "default",
  "outputs": "primary"
}
```

`POST /api/channels` accepts the optional fields `description`, `program`, `video_stream`,
`audio_stream`, `captioning` (boolean), `package` and `outputs`; `PUT /api/channels/{id}` applies
a partial update using the same field names (plus `name`/`source`, which must stay non-empty).

Source objects are `{"id","name","kind","url","config"}` with `kind` one of `SDI`, `TS`,
`RTMP`, `SRT`, `NDI`, `ST2110` (normalized to uppercase). Program objects are
`{"id","name","description","renditions"}` where `renditions` is a JSON array. Package objects are
`{"id","name","package_type","channel_id","config"}` where `package_type` is one of the eleven
lowercase strings `hls`, `dash`, `rtmp`, `mp4`, `youtubelive`, `facebooklive`, `transportstream`,
`cmaf`, `periscope`, `rtmpazure`, `mp3` (evidence `PackageType` enum values 1..11), `channel_id`
is a positive integer or `null`, and `config` is a JSON object (default `{}`). `POST
/api/packages/{id}/materialize` writes files below `<PACKAGE_DIR>/<id>/` where `PACKAGE_DIR`
defaults to `./data/packages` (override: `OCSTREAM_PACKAGE_DIR`). With no readable `source_file`
(variant config first, then package config) it writes minimal placeholders: `hls` an `index.m3u8`
(`#EXTM3U` / `#EXT-X-VERSION:3` / `#EXT-X-TARGETDURATION:2` / `#EXTINF:2.0,` + `seg000000.ts` /
`#EXT-X-ENDLIST`) and a 188-byte `seg000000.ts` (first byte `0x47`), `dash` a minimal static
`manifest.mpd`, and all other types `descriptor.json`. With a readable `source_file`, ffmpeg
materializes real outputs: `hls` (VOD playlist + MPEG-TS segments), `dash` (static MPD plus
`init-stream*.m4s`/`chunk-stream*.m4s` in the package directory), `mp4` (`<stem>.mp4`),
`transportstream` (`<stem>.ts` always, remuxed or transcoded for variants), `mp3` (audio-only
`<stem>.mp3`; `audio_bitrate_kbps` 16..=320 default 192; optional `mp3_encoder`, default
`libmp3lame` with automatic fallback to `libshine` then ffmpeg's `mp3` encoder when the selected
encoder is unavailable), and `cmaf` (fragmented MP4 HLS `index.m3u8` with
`#EXT-X-MAP:URI="init.mp4"`, `init.mp4` containing `ftyp`+`moov`, `seg*.m4s` containing
`moof`+`mdat`, plus a static DASH `manifest.mpd` with `init-stream*.m4s`/`chunk-stream*.m4s`).
Variants are materialized under `variants/<vid>/` with the same per-type layout/transcoding rules,
and HLS packages with variants also write `master.m3u8`. Live/platform package types
(`rtmp`, `youtubelive`, `facebooklive`, `periscope`, `rtmpazure`) are publish destinations: without
a configured target materialization writes only `descriptor.json` with
`"kind":"live_publish_destination"`, `"media_produced":false`, `"requires_live_publish":true`,
`"publish_endpoint":"/api/live/publish"` and a descriptor string that explicitly says no media
file was materialized; when a target is configured (`target`, `publish_url`, `destination_url` or
`rtmp_url`) it refuses with HTTP 500 and points at `POST /api/live/publish` instead of faking
media. Live publishing itself uses the bounded `/api/live/publish` API (see the route table):
jobs run at most `OCSTREAM_LIVE_PUBLISH_MAX_JOBS` concurrently (default 4, clamp 1..=32), keep
at most `OCSTREAM_LIVE_PUBLISH_MAX_HISTORY` records (default 64, clamp 1..=512), honor a hard
`timeout_secs` watchdog (1..=86400 s), expose PID/status/exit code/args/stderr tail (last 8 KiB)
and are killed and reaped by stop, cancel, timeout or publisher drop. `POST /api/outputs/push`
performs one SigV4-signed path-style `PUT` of one object (source `content_base64` or local file
`path`, exactly one) to `endpoint/bucket/key`, where `key` is `object` when given or
`s3_path + "/" + file_name` otherwise; it returns the `S3PushState` snapshot (`uploaded`,
`attempts`, `failed`, `manifestComplete`, ...) and the upload result, and stores that state in
`AppState::last_push`. The request bytes, path-style canonical URI and SigV4 signing headers are
identical for `http://` and `https://`; only the transport differs (see HTTPS trust below). HTTP
failures map to `502` (transport/protocol/TLS failure or non-2xx target response); invalid inputs
(including an unreadable or invalid `OCSTREAM_TLS_CA_FILE`) map to `400`. Schedule objects
are `{"id","channel_id","start_ms","note","fired"}`; `start_ms` is epoch milliseconds and
`channel_id` must refer to an existing channel. `fired` becomes `true` once the schedule executor
has started the channel for that schedule and is persisted in the state file. Settings expose seven objects (`network`,
`external_resources`, `notifications`, `thumbnails`, `social_accounts`, `audio_descriptions`,
`advanced`) with defaults; `POST /api/settings` merges fields one level deep per section and
validates the merged document. `PUT/POST /api/outputs/config` validates through `outputs.rs`
before replacing `AppState.outputs`. `POST /api/config/import` validates every supplied section
first and applies them atomically (replace semantics for sources, programs and schedules; partial
merge for settings; replacement for outputs); missing `channel_id` references in imported
schedules are rejected. Assets are standard base64 decoded with a std implementation, limited to
5 MiB decoded, validated to safe file names and written under `data/assets/`.

`GET /api/workers` returns three rows per channel (`program`, `encode`, `preview`), each shaped as
`{"channel_id":1,"channel_name":"Studio A","kind":"program","running":false,"pid":null}`;
while a worker runs, `pid` is the live OS process id of its `ocstream worker` child (and `null`
if the process has already exited on its own). `active` counts running workers and `total`
counts rows. Channel objects themselves are unchanged: their `workers` member is still the three
booleans, and worker PIDs are reported in `/api/workers` rows and in the `"workers"` array of
channel action replies.

Error responses use `{"error":"..."}`:

| Status | Meaning |
|---|---|
| 400 | Malformed JSON/body, missing or mistyped fields, blank required fields, unknown source kind, invalid channel/source/program/package/schedule/publish job id, unknown `package_type`, invalid settings or outputs config (including `region`), invalid base64, invalid push source/object key, unreadable/invalid `OCSTREAM_TLS_CA_FILE`, invalid live publish target/source/protocol/bitrate/timeout or missing package reference, malformed `Content-Length`, incomplete/non-UTF-8 body |
| 404 | Unknown route or action, or channel/source/program/package/schedule/asset/publish job id or name does not exist |
| 405 | Known route called with the wrong method |
| 409 | Illegal channel state transition (for example starting a `Recording` channel) |
| 413 | Declared body exceeds 8 MiB, request headers exceed 64 KiB, a decoded asset exceeds 5 MiB, or a `path` push source exceeds 64 MiB |
| 429 | Live publish concurrency bound (`OCSTREAM_LIVE_PUBLISH_MAX_JOBS`) or hwaccel capacity guard is exhausted (`{"ok":false,"error":"capacity: ..."}`) |
| 500 | Storage/runtime failure such as an asset write error, a package materialization write/ffmpeg error, live publish spawn failure, a worker child spawn failure, or a state-file save failure (`{"error":"state save failed: ..."}`; the in-memory mutation is rolled back) |
| 502 | Push target transport/protocol/TLS (certificate, hostname or handshake) failure or non-2xx response from the S3-compatible endpoint (`{"ok":false,"error":"...","push":{...}}`) |

Example session with PowerShell:

```powershell
$base = 'http://127.0.0.1:8080'
Invoke-RestMethod "$base/health"
$created = Invoke-RestMethod -Method Post -Uri "$base/api/channels" `
  -ContentType 'application/json' -Body '{"name":"Studio A","source":"sdi://1"}'
Invoke-RestMethod -Method Post -Uri "$base/api/channels/$($created.id)/start"
Invoke-RestMethod "$base/api/workers"
Invoke-RestMethod -Method Post -Uri "$base/api/channels/$($created.id)/stop"
Invoke-RestMethod -Method Post -Uri "$base/api/channels/$($created.id)/complete"
```

## State persistence and schedule executor

- **State file:** one JSON document with `format_version: 1` and sections `channels`
  (`{"next_id","items"}`, each item the channel JSON including `state` and `workers`), `sources`,
  `programs`, `packages` and `encoders` (same `next_id`/`items` shape; each package item is
  `{"id","name","package_type","channel_id","config","variants":[...]}` and `packages.next_variant_id`
  keeps variant ids monotonic; each encoder item is `{"id","name","encoder_type","streams":[...]}`
  with `encoders.next_stream_id`), `schedules` (with `fired`, `recurrence`, `weekdays`,
  `month_day`, `timezone`, `tz_offset_minutes`, `monthly_mode`, `ordinal`, `end_ms`,
  `range_start_ms`, `range_end_ms`, `time_start`, `time_end`, `title`),
  `next_schedule_id`, `settings`, `outputs` (including `region`), `snmp`, `oids`, `users`
  (GUID identifiers + PBKDF2 `password_hash`), `auth` (`require_api_token`) and `webhooks`
  (`{"next_id","items":[{"id","name","url","secret","events","enabled","created_ms","updated_ms","stats":{...}}]}`;
  signing secrets are stored here so delivery keeps working after restart, and the state file is
  the only place the secret is written; API responses never include it). Asset bytes,
  materialized package files, the last push state, runtime login sessions, live publish jobs
  and the in-memory webhook delivery log/queue are not included.
  A state document written before `packages`/`encoders`/`region`/variant/schedule-event fields
  existed still loads: missing `webhooks` is an empty store (next id 1), missing `packages` or
  `encoders` is an empty store, missing `variants` is
  `[]`, missing event fields default to a one-off activation (`recurrence: "once"`,
  `weekdays: []`, null `month_day`/`timezone`/`ordinal` and bounds/title; monthly `anchor_day`
  schedules derive `month_day` from the local date of `start_ms` in `timezone` when set, missing
  `tz_offset_minutes` defaults to `0` for legacy UTC schedules, missing `monthly_mode` defaults
  to `anchor_day`), missing channel `caption_cues` is `[]`, missing `users` is an empty store,
  missing `auth` is `require_api_token: false`, and missing `outputs.region` defaults to
  `us-east-1`. Sessions are runtime-only, so a reload starts with no active login sessions.
- **Load:** `AppState::load_or_new(path)` returns fresh defaults bound to `path` if the file is
  missing. An unreadable file, malformed JSON, unsupported `format_version`, wrong field types,
  duplicate ids, a schedule referencing a missing channel, invalid settings or invalid outputs make
  it return an error; the CLI prints the error and exits `1` before binding and never rewrites the
  corrupt file. Unknown fields at any object level are ignored; a missing schedule `fired` reads as
  `false`. Schedules, sources and programs keep their saved ids; `next_schedule_id` stays monotonic.
- **Save:** after every successful (`2xx`) mutating HTTP request — channel create/update/start/
  stop/complete, source/program/package/schedule create/update/delete, settings, outputs, config import,
  and a tick that started at least one channel — and after every successful mutating protocol
  command (`Add`/`Update`/`Remove` for Channel, Source, Program, Package, Schedule, whether sent through
  `POST /api/command` or either WebSocket server), the whole state is written atomically: create
  parent directories, write `.<name>.tmp-<pid>-<nanos>` in the same directory, `sync_all`, rename
  over the target (brief retries on Windows `PermissionDenied`); the temp file is removed on
  failure. GET routes, asset routes, package materialization, `POST /api/outputs/push`
  (runtime-only `last_push`) and rejected requests do not write the file.
- **Rollback:** if a save fails, the pre-request state snapshot is restored and the HTTP route
  returns `500 {"error":"state save failed: ..."}`; a protocol command returns its normal 200 reply
  envelope with `data: {"Description":"state save failed: ..."}` after rolling back. (A scheduled
  start inside the `serve` loop has no HTTP caller; a save failure there is logged to stderr.)
- **`AppState::tick_schedules(now_ms) -> Vec<u32>`:** for each schedule in order with `fired ==
  false` and `start_ms <= now_ms`, if its channel is `Waiting`, start it (`Waiting -> Queued ->
  Recording`, spawning program/encode/preview workers), mark the schedule `fired = true`, and
  return the started channel id. Channels in any other state (e.g. `Recording`) are skipped and
  their schedules stay unfired; fired schedules never fire again; two due schedules for the same
  channel start it only once.
- **`serve` loop:** the listener is switched to non-blocking. Every iteration calls
  `tick_schedules(current epoch ms)` (saving when a channel started), then accepts one pending
  connection and handles it in blocking mode, or sleeps 200 ms on `WouldBlock`. Schedules therefore
  fire while the server is idle. `serve-ws` does not tick schedules.
- `POST /api/qr` never mutates state and selects numeric, alphanumeric or byte mode by payload. Packages with variants produce a `master.m3u8` whose `BANDWIDTH`, `RESOLUTION` and `CODECS` attributes come from post-encode `ffprobe` measurements of the generated variant playlist/segments (actual pixel size, video/audio codec tags, duration and total media bytes) when probing succeeds, falling back to the configured variant targets for placeholder/unprobeable output; per-variant materialization transcodes via ffmpeg to the variant's configured `width`/`height`, `video_bitrate_kbps` (or `bandwidth_bps`) and `video_codec` (`h264`/`hevc`/`av1`, `copy:true`/`transcode:false` opts out to remux) using `-vf scale`, `-b:v`, `-c:v` and AAC audio, falling back to placeholder files only when no readable source exists.
- **Schedule executor:** recurring occurrences are computed in the schedule's IANA `timezone`
  when configured (DST-aware via chrono-tz) or in the legacy fixed `tz_offset_minutes` offset when
  no zone is stored; `weekdays` filters daily/weekly recurrences and, for monthly `anchor_day`
  recurrences, additionally requires the anchor day (`month_day`, clamped to month end) to fall
  on one of the listed local weekdays, skipping months that do not match. Monthly `nth_weekday`
  fires on the 1st–5th (or last, with negative `ordinal`) target weekday; `all_matching_weekdays`
  fires on every listed weekday of each month. Spring-forward gaps resolve to the first valid
  local instant after the gap (for example 02:30 becomes 03:00 on the transition day); fall-back
  overlaps choose the earliest instant for the occurrence start and the later instant for the
  event-window end so the window covers the repeated local time. Event-time windows are inclusive
  at `time_start` and exclusive past `time_end`; an end at or before the start wraps past local
  midnight (for example 22:00-02:00). Legacy schedules without `timezone` continue to use their
  fixed offset (UTC by default).
- The standalone preview pages load `/ui/preview-parse.js` (same-origin) for manifest parsing:
  HLS variants and `#EXT-X-MEDIA` alternate renditions, media segments/encryption/playlist type;
  DASH `BaseURL` chains, `SegmentTemplate` (duration + `SegmentTimeline`), `SegmentList`,
  `SegmentBase`/`Initialization` ranges, multi-`Period` timelines, generic `ContentProtection`
  DRM detection, `XLink` references (`xlink:href`/`actuate`/`show`/`role` on Period,
  AdaptationSet, Representation, EventStream and segment containers) and `EventStream`/`Event`
  in-band events (scheme/value/timescale/presentationTime/duration/id/messageData). Playback
  selection uses the locally vendored hls.js (`/ui/vendor/hls.min.js`) for HLS variant, alternate
  audio and subtitle switching and dash.js (`/ui/vendor/dash.all.min.js`) for DASH Representation
  selection, with native-player and parsed-details fallbacks when the players are unavailable or
  unsupported.
- `GET /api/channels/{id}/preview` reports `preview_available`/`preview_url` (`/channels/{id}/live/index.m3u8`)
  when the channel's output directory has a live `index.m3u8`; the captioning dialog and screen bind
  that same-origin playlist to their video element through native HLS or the locally vendored
  hls.js player, and show a clear note when neither is available. WebVTT cue settings/regions/voice
  tags and the sanitized per-cue `style` subset (color, background-color, text-align, position)
  position and style the preview overlay; SCC/WebVTT/SRT export buttons download stored cues from
  `/api/channels/{id}/captions/export`.
- **`POST /api/schedules/tick`:** deterministic trigger for tests and GUI refresh. Body is optional:
  `{"now_ms": <non-negative integer>}` (numeric strings accepted; `null`/omitted/empty body use the
  current epoch milliseconds). Returns `{"ok":true,"now_ms":N,"started":[...channel ids...]}`.
  Invalid JSON or `now_ms` returns 400; `GET` returns 405.

Server limits and safety: Rust `std` HTTP/1.1 server plus `serde_json` and chrono/chrono-tz for
IANA timezone math, single-threaded sequential connections, 64 KiB header cap,
8 MiB request body cap (needed for base64 asset envelopes; decoded assets are capped at 5 MiB),
`Content-Length` only (`Transfer-Encoding` is rejected), 10 s read/write timeouts on accepted
sockets, loopback-only bind in the CLI, plain HTTP only for the inbound API/WS listener (inbound
TLS listeners are not implemented and remain a documented gap). Outbound network I/O is explicit:
`POST /api/outputs/push` (and the push queue) sends SigV4-signed path-style `PUT` requests with
10 s connect/read/write timeouts to the configured endpoint — plain HTTP/1.1 over `TcpStream` for
`http://`, or the identical HTTP/1.1 bytes over a verified `rustls` TLS 1.2/1.3 session for
`https://` — and the `/api/live/publish` routes spawn bounded ffmpeg publishers to configured
targets. Asset writes are restricted to safe names under `data/assets/`; package materialization
writes only below `data/packages/<numeric id>/` (or `OCSTREAM_PACKAGE_DIR/<id>/`); live publish
arguments are passed to `Command::args` as an argv vector with no shell involvement; `data/` is
git-ignored.

### HTTPS trust for outbound S3 push

- `http://` endpoints keep the original built-in `TcpStream` HTTP/1.1 client and SigV4 signing
  headers unchanged.
- `https://` endpoints use the same signed request head/body with `rustls` (ring crypto provider,
  TLS 1.2/1.3), verifying the server certificate chain and hostname (SNI + DNS/IP SAN checks)
  against the platform native public root store loaded by `rustls-native-certs`.
- `OCSTREAM_TLS_CA_FILE` optionally names an extra PEM CA certificate bundle (one or more
  `-----BEGIN CERTIFICATE-----` blocks) that is added on top of the platform roots, for private
  CAs or local test certificates. A missing, unreadable, malformed or empty CA file is rejected
  before any connection attempt with a validation error (`400`) naming the variable.
- Certificate-chain failures, hostname mismatches and TLS handshake failures are reported as
  transport errors (`502`) whose message starts with a clear `TLS ...` explanation
  (`TLS certificate verification failed ...`, `TLS hostname verification failed ...` or
  `TLS handshake with ... failed: ...`).
- There is no option to disable certificate or hostname verification and no plaintext fallback for
  `https://` endpoints. Inbound TLS listeners for the REST/WebSocket server are separate and remain
  unimplemented.

### Outbound event webhooks (M2 P1)

- **Endpoints and secrets:** `GET/POST /api/webhooks`, `GET/PUT/DELETE /api/webhooks/{id}`,
  `POST /api/webhooks/{id}/test`, `GET /api/webhooks/deliveries` (+ `/{id}/deliveries`, optional
  `?limit=1..=200`) and `GET /api/webhooks/events`. Subscriptions have a validated name, an
  `http://` or `https://` URL (lowercase scheme, host required, optional port/path/query, no
  userinfo/fragment/whitespace/control/backslash), an 8..=256 character signing secret, an event
  filter (`["*"]` = all events, or a non-empty subset of the nine known types or `"webhook.test"`),
  an `enabled` flag, `created_ms`/`updated_ms` and persisted `stats` (`attempts`, `delivered`,
  `failed`, `dropped`, `last_status`, `last_error`, `last_attempt_ms`, `last_success_ms`).
  List/get/create/update/delete responses expose `"has_secret": true` and never the secret value;
  `PUT/POST /api/webhooks/{id}` with no `secret` (or a blank one) preserves the stored secret,
  and a new non-empty secret rotates it.
- **Event envelope and signature:** each event body is compact JSON
  `{"id":"evt_...","type":"<event>","timestamp":"<RFC3339 UTC ms>","timestamp_ms":N,"data":{...}}`
  (bounded to 65 536 bytes). The request is `POST <url path?query> HTTP/1.1` with `Content-Type:
  application/json`, `User-Agent: ocstream/<version>`, `X-OCStream-Event`, `X-OCStream-Delivery`,
  `X-OCStream-Timestamp` (the envelope `timestamp_ms`), `X-OCStream-Attempt` and
  `X-OCStream-Signature: sha256=<lowercase hex HMAC-SHA256(secret, raw body)>` (pure-std
  `sigv4::hmac_sha256`; RFC 4231 vectors are unit-tested). Retries reuse the identical signed body.
  Deliveries are genuine `POST` requests; no shell is ever invoked.
- **Events wired to real actions:** `package.materialization.completed` (after a successful
  `POST /api/packages/{id}/materialize`, with package id/type/directory/files), and
  `package.materialization.failed` (failed materialization, with the error);
  `live.publish.started` (job accepted), `live.publish.completed` (natural exit code 0),
  `live.publish.failed` (request validation/start failure, non-zero exit or timeout watchdog) and
  `live.publish.stopped` (graceful stop/cancel via the API; terminal transitions come from the
  publisher watchdog/refresh/stop/cancel paths, so completion fires even without status polling);
  `channel.created`, `channel.started` and `channel.stopped`.
- **Delivery engine:** each `WebhookStore` lazily starts one background worker thread fed by a
  bounded `sync_channel` (256 queued deliveries). Emitting an event only locks the store briefly to
  snapshot matching enabled subscriptions and `try_send` jobs; queue overflow is recorded as
  `dropped` (never blocks the HTTP route or live publisher) and no lock is ever held across network
  I/O. Each attempt has a 5 s connect/read/write timeout and reads at most 16 KiB of response
  headers; redirects are not followed. At most 3 attempts are made, with bounded backoff of 200 ms
  then 500 ms, for transport failures (DNS/connect/timeout/TLS/protocol) and HTTP `5xx` or `429`;
  every other non-2xx response (including `400`, `404`, other `4xx` and `3xx`) is final after one
  attempt. `https://` uses the same `rustls` client configuration and trust store as S3 push
  (platform roots + optional `OCSTREAM_TLS_CA_FILE`, hostname verification always on, no plaintext
  fallback or verification switch).
- **History and persistence:** the delivery log keeps the newest 200 finished deliveries in memory
  (newest first; entries include attempt log, status, HTTP status, error, durations; no secrets or
  signatures) and is cleared on restart. Subscription statistics are updated when each delivery
  finishes and are written to the state file on the next successful state save. `POST
  /api/webhooks/{id}/test` queues a `webhook.test` envelope to any existing hook regardless of its
  enabled flag/filter and returns `202` immediately; poll `GET /api/webhooks/deliveries`.
- **UI:** the Settings dialog has a new eighth **Webhooks** tab with the subscription form
  (name, endpoint URL, write-only signing secret, enabled flag, per-event checkboxes, save/reset),
  the subscription list with Edit / Test delivery / Remove and delivery statistics, and a Recent
  deliveries table (time, event, status, attempts, HTTP, detail) with Refresh. All new labels,
  validation messages and toasts have Traditional Chinese (`zh-Hant`) entries and dynamic rules.

## Web GUI

`ocstream serve <port>` embeds a self-contained control room at `http://127.0.0.1:<port>/`. The three
assets live under `ui/` and are compiled into the binary with `include_str!` by `src/ui.rs`, so no
files are read from disk at runtime and no external network requests are made (handwritten CSS,
system fonts, inline SVG logo and icons, vanilla JS `fetch` against same-origin `/api/*` only). The
layout and navigation follow the reference streaming service SPA structure recorded in
`cleanroom-spec/evidence/livestream-ui-screens.md`, using own branding, visuals and generic
screen/panel/field labels only; no third-party templates, styles, fonts, images, logos or long text
are copied.

### Auth gate and shell

- **Sign In** (`#/signin`): `Username`, `Password`, `Remember Me` and `Sign In`. When the user
  store is non-empty, the form posts to `POST /api/login`; the server verifies the PBKDF2 password
  hash in `users.rs`, issues an opaque 64-hex-character session token with an 8-hour expiry (7 days
  with `Remember Me`) and the UI sends it in the `token` header on every `/api` request. A small
  `/api/auth` status probe tells the UI whether stored users exist; while the user store is empty
  the gate keeps the local demo fallback (`admin` with any non-empty password, no token). The
  signed-in session is kept in `sessionStorage` and mirrored to `localStorage` so the
  `/live/captions/...` route works in a new tab; expired or rejected tokens clear the stores and
  return to Sign In. `Change Password` calls `POST /api/password` (verify current password, store
  a fresh PBKDF2 hash, revoke all sessions for the account, adopt the new token) for server
  sessions, or explains the local demo fallback when no users exist. `Log Out` calls
  `POST /api/logout` and clears local state. Signed-out visits to any `#/live/*` route redirect to
  `#/signin`, retaining the intended route.
- **Top bar**: own SVG logo, product/service/version, ON AIR tally, live worker badge
  (`active / total`), connection pill, language selector (`English` / `繁體中文`, stored in
  `localStorage`), account menu (`Change Password`, `Log Out`) and overflow menu
  (`Export Configuration`, `Import Configuration`, `Upload Assets`, `Settings`,
  `Download System Logs`, `About`).
- **Left navigation**: the five workspace destinations in workflow order — `Sources`, `Programs`,
  `Encoders`, `Packages`, `Channels` — followed by a `Diagnostics` group: `Workers`, `SNMP` and
  `Protocol Console` (opens the command protocol drawer). Hash routes are `#/live/sources`,
  `#/live/programs`, `#/live/encoders`, `#/live/packages`, `#/live/channels`, `#/live/workers` and
  `#/live/snmp`; signed-in users landing on `/` go to `#/live/sources`.

### Screens

| Screen | Backend | Behaviour |
|---|---|---|
| Sources | `/api/sources` (GET/POST/PUT/DELETE) | Real CRUD: source list, `Configure Source` form (Name, Source type SDI/TS/RTMP/SRT/NDI/ST2110, URL, JSON config) for create and edit, `Source Statistics`, `Remove Source`, descriptor preview, and `Audio Tracks` / `Text Tracks` lists stored in the source config (`audio_tracks` / `text_tracks`) with add and remove actions |
| Programs | `/api/programs` (GET/POST/PUT/DELETE), `/api/programs/{id}/copy`, segment conditions + audio-track routes, `/api/assets` | Real CRUD plus nested depth editor: program list and `Configure Program` form on the left, `Copy Program` / `Remove Program`, and a `Program → Rendition → Segment → Material` tree with add/edit/copy/remove and up/down reorder for every level. `Rendition` dialog edits audio tracks (name, language, channels, description); `Trigger Conditions` dialog edits start/end condition type, value and offset (`PUT …/conditions`); segment detail shows an own 16:9 preview stage with draggable/resizable material layers (guides + labels toggles, geometry persisted through `PUT /api/programs/{id}`), a `Materials` layer list, and the `Resource Browser` modal backed by `GET /api/assets` (filter by kind/name, metadata preview, upload shortcut, select) |
| Encoders | `/api/encoders` (GET/POST/PUT/DELETE, copy, streams CRUD, presets) + `/api/workers` | Encoder list and detail (`Configure Encoder`, `Copy Encoder`, `Remove Encoder`) plus a `Streams` panel with the `Add a new stream.` preset menu (each built-in preset, `Custom Stream`, `All Presets`), a streams table (codec/profile/resolution, bitrate + rate control + GOP, audio summary) and `Edit` / `Duplicate` / `Remove` actions. `Configure Stream` exposes real H.264 / HEVC / AV1 + AAC / Opus / MP3 / AC-3 fields with client + server validation; live worker counts and per-channel slots stay in the `Workers` panel |
| Packages | `/api/packages` (+ variants, copy, materialize, materialization, preview), `POST /api/qr` and `/api/outputs/config` | Package list and detail with `Edit Package` / `Copy Package` / `Remove Package` / `Preview Package`, a `Variants` panel (add, edit, duplicate, remove variants with rendition, video/audio streams and JSON config), a `Package configuration` JSON editor saved through `PUT /api/packages/{id}`, and a `Materialization status` card (`Materialize`, `Refresh status`, files on disk, master playlist, per-variant materialized counter). `Preview Package` shows the selected variant (or `All variants (default)` → master playlist when present) with its actual top-level/master/variant URL, copy/open actions, files and a standards-compliant QR code rendered on canvas from `POST /api/qr`. The existing Outputs Mode/Bucket/Endpoint/Access key/Secret key editor with `Validate` / `Save` / `Reset` remains below | Per-variant ffmpeg transcoding targets the variant config resolution/bitrate/codec when a source is present; the QR canvas has an Error correction selector (L/M/Q/H).
| Channels | `/api/channels`, `POST /api/channels`, `PUT /api/channels/{id}`, `POST /api/channels/{id}/{start\|stop\|complete\|preview}`, `/api/channels/{id}/captions`, `/api/packages` | Machine/channel list, detail pane with state badge, worker chips, lifecycle actions enabled only for the legal next action, `Configure Channel` (create and edit all metadata fields; Packages bundle list with add/remove chips backed by the package list), `Schedule Channel Activation`, `Captioning Preview` dialog (URL copy/open, caption track import/edit, `StartPreview`, timeline and cues), live `Program` tab and `Packages` tab listing packages attached to the channel with `Preview Package`, `Open Packages Screen` and schedule shortcut | Caption import accepts WebVTT (regions/settings/voice tags), SRT, SCC (CEA-608), inline text and cues JSON; the preview dialog styles cues from WebVTT settings/regions and binds a same-origin live HLS video preview when the channel exposes one.
| Captions screen | `POST /api/channels/{id}/preview`, `/api/channels/{id}/captions`, route `/live/captions/{machine}/{channel}` (and hash `#/live/captions/local/{id}`) | In-app captioning preview: `StartPreview`, mute toggle, progress bar, 16:9 stage with live caption overlays cycled from the stored/generated preview cues, clickable cue list and `Back to Channel`; the path route is served by the embedded SPA shell | When the channel has a live HLS preview playlist the video element is bound to `/channels/{id}/live/index.m3u8` with a clear browser-playback note; otherwise captions cycle on the stage using stored/generated cues.
| Workers | `/api/workers` | Diagnostics copy of the worker counts and grouped per-channel rows |
| SNMP | `/api/snmp` | Agent, community, trap destination, enterprise base, OID count and validation status; if a server answers 404 the panel shows "route absent" |
| Protocol Console | `POST /api/command` | Slide-in diagnostics drawer that sends the request envelope to the server's protocol handler over same-origin HTTP and shows the real reply frame and error envelopes; the standalone WebSocket listener is available via `ocstream serve-ws <port>` |

### Dialogs and header actions

- **Configure Channel**: `Channel Start` (Name, Source, Description, Program, Video Stream,
  Audio Stream), `Captioning` (enable checkbox) and `Packages / Outputs` (Package with Add a
  package. chip list, Outputs) are all enabled and functional. Create posts `POST /api/channels`;
  editing loads the selected channel and saves with `PUT /api/channels/{id}`; Program options are
  populated from `/api/programs` and package suggestions from `/api/packages`.
- **Schedule Channel Activation**: month calendar with clickable day buttons, selected-day note and
  schedule markers, quick add form (channel, date, time, note) and a live `Scheduled Streams` list
  loaded from `GET /api/schedules` with per-item `Copy`, `Edit` and `Delete`. `+` opens
  **Configure Channel Event** (also used for editing/copying), where channel, Start/End datetime,
  Title, Schedule (Once/Daily/Weekly/Monthly), Time zone (IANA list, or fixed legacy offset),
  Monthly mode (anchor day / Nth weekday / all matching weekdays), ordinal, anchor day, Weekdays
  (S M T W T F S), Event Time and Range fields are resolved in the selected zone and sent as
  structured fields to `POST /api/schedules` / `POST /api/schedules/{id}`; invalid ranges,
  end-before-start, missing weekdays for all-matching mode or multiple weekdays for Nth-weekday
  mode show a validation message and nothing is saved. Each row shows the recurrence, monthly
  mode, weekday list, event-time window, timezone/wall time, range and end bound.
- **Program depth dialogs**: `Configure Rendition` (name + audio-track rows), `Configure Segment`
  (name), `Configure Material` (name, kind, resource with `Browse`, label, X/Y/Width/Height %,
  opacity, z-order), `Trigger Conditions` (start/end type, value, offset ms) and `Resource Browser`
  (kind filter, name filter, resource list from `GET /api/assets`, metadata preview, select/upload).
- **Encoder dialogs**: `Configure Encoder` / `Edit Encoder` (Name, Encoder type) and `Configure
  Stream` / `Edit Stream` (Name, video codec H.264/HEVC/AV1/None, profile per codec, width, height,
  framerate, video bitrate, rate control, keyframe interval, audio codec AAC/Opus/MP3/AC-3/None,
  audio bitrate, sample rate, channels) with inline validation mirroring the server ranges.
- **Package dialogs**: `Configure Package` / `Edit Package` (Name, type, channel, config JSON),
  `Configure Variant` / `Edit Variant` (Name, Rendition with datalist from program renditions,
  Video Stream, Audio Stream, config JSON) and `Preview Package` (variant selector wired to the
  actual top-level/master/variant URL from `/api/packages/{id}/preview`, `Copy URL`,
  `Open Preview Page`/`Open Artifact`, `Materialize Package`, `Refresh Status`, materialized pill,
  variant/package files, and a standards-compliant QR code drawn from `POST /api/qr` whose note
  reports version, ECC, mask and the selected payload mode (`numeric`, `alphanumeric` or `byte`)).
- **Channel Captioning Preview**: preview URL (absolute `/live/captions/local/<channel>`), `Copy to
  clipboard.`, `Open in new window.`, **Caption Track** import (`Import WebVTT / SRT file` or paste
  WebVTT / SCC / SRT / inline lines / cues JSON, format selector with auto-detect, `Save Captions` →
  `PUT /api/channels/{id}/captions`, `Clear Captions` → `DELETE`,
  `Export SCC` / `Export WebVTT` / `Export SRT` → `/api/channels/{id}/captions/export`, `StartPreview`
  → `POST /api/channels/{id}/preview`) showing cue timeline, clickable cue list and caption overlay.
  Stored cues are returned by the preview and drive the in-app captions screen as well. The
  overlay applies cue settings, regions and the sanitized WebVTT `STYLE` subset (`color`,
  `background-color`, `text-align`, `position`) through individual CSS properties only, never HTML.
- **Settings**: seven editable tabs in order — `Network Configuration`, `External Resources`,
  `Notifications`, `Thumbnails`, `Social Media Accounts`, `Audio Descriptions`, `Advanced`.
  Network exposes interface/ws_port/rest_port plus the informational reference port map;
  External Resources manages a draft resource list (`Add Resource`, `Browse` opens assets);
  Notifications edits email/trap flags and email; Thumbnails edits width/height/interval; Social
  Media Accounts and Audio Descriptions manage draft lists; Advanced edits log level/debug and
  embeds the live SNMP panel plus console/screen shortcuts. `Save` validates and sends
  `POST /api/settings`; the server stores the merged document in `AppState.settings`.
- **Upload Assets** (overflow menu): opens the Assets dialog with a file input, browser base64
  encoding (`FileReader.readAsDataURL`), `POST /api/assets` (5 MB decoded limit), the live uploaded
  asset list from `GET /api/assets`, and per-item `Remove` via `DELETE /api/assets/{name}`.
  `Browse` in Programs and Settings → External Resources opens the same dialog.
- **Export Configuration** downloads JSON built from `/api/channels`, `/api/outputs/config`,
  `/api/settings`, `/api/sources`, `/api/programs` and `/api/schedules`
  (`opencapture-stream-config.json`). **Import Configuration** parses a picked JSON file and posts
  the supported sections (`outputs`, `settings`, `sources`, `programs`, `schedules`) to
  `POST /api/config/import`; the server validates all sections before applying them atomically and
  the GUI refreshes from the new state. **Download System Logs** downloads a diagnostic snapshot
  built from the live API routes. **About** shows own product/version/service, runtime counts,
  license note and local documents.

The dashboard polls its data routes every 1.5 s (paused while the tab is hidden) and skips DOM
re-rendering when a response is unchanged, so dialog input, form edits and console output are not
disturbed. All dynamic values are inserted as text nodes (no `innerHTML`), failed requests leave
other panels usable with panel-level errors, and actions report success or the server's
`{"error": ...}` message as a toast. Layout is responsive: two panes above 980 px, a wrapping nav
bar and single-column panes below, stacked forms below 760 px, and no page-level horizontal overflow
on phone widths.

### Standalone preview pages

- `GET /preview/hls.html?stream=/packages/<id>/index.m3u8` renders **HLS Live Stream Preview**:
  own 640×480-ish `<video id="hls-player">` with controls, a manifest panel, reload, open-manifest
  link and a status line. `GET /preview/dash.html?stream=/packages/<id>/manifest.mpd` renders the
  equivalent **MPEG-DASH Live Stream Preview** (`<video id="dash-player">`).
- Both pages share `/ui/preview-parse.js`, `/ui/preview.js`, `/ui/preview.css` and locally vendored
  players (`/ui/vendor/hls.min.js` for HLS, `/ui/vendor/dash.all.min.js` for MPEG-DASH; licenses
  and notices in `THIRD_PARTY_NOTICES.md`). The `?stream=` value must be a same-origin absolute
  path (no scheme/host, no `..`); anything else is rejected without a request. The script always
  fetches and parses the manifest: HLS master playlists list every variant stream with
  resolution/bandwidth/codecs and `EXT-X-MEDIA` alternate renditions, media playlists list
  segments/durations, VOD/live state, target duration and encryption; DASH MPDs are parsed into
  type, duration, profiles, Period timelines, Representations, BaseURL chains,
  `SegmentTemplate`/`SegmentTimeline`/`SegmentList`/`SegmentBase` sample URLs, `ContentProtection`
  DRM metadata, `XLink` references and `EventStream`/`Event` entries.
- **Rendition switching:** an HLS master exposes Variant stream, Alternate audio and Subtitles
  selectors. With hls.js available these switch hls.js levels, `audioTrack` and `subtitleTrack`;
  with native HLS the variant playlist is loaded into the video element and subtitle renditions are
  attached as same-origin `<track>` elements; without a player the selectors still resolve and
  display the same-origin playlist URLs. A DASH manifest exposes Video/Audio Representation
  selectors; with dash.js available the selection pins the representation through
  `setRepresentationForTypeById` / `setRepresentationForTypeByIndex`, with native or parser-only
  fallback otherwise. All selector URLs are resolved relative to the stream and restricted to
  same-origin paths.
- Materialized package files are served read-only at `GET /packages/{id}/<file>` (including
  `master.m3u8` and `variants/<variant id>/<file>`) with proper content types so the preview pages
  and `Preview Package` URLs work without any upload.
- The in-app captioning preview (`/live/captions/...` and the dialog) binds the channel's live HLS
  playlist through native HLS when available, otherwise through the locally vendored hls.js when
  supported, and otherwise shows the captions-on-timeline fallback note.

### Languages (i18n)

- The top bar language selector switches between `English` and `繁體中文` (`zh-Hant`), stores the
  choice in `localStorage` under `ocstream.lang`, updates `<html lang>` and document titles, and
  re-translates the shell, workspace screens, and all new dialogs from an English-keyed dictionary
  plus dynamic rewrite rules in `ui/app.js` (no vendor names or external translation services).
  Dynamic toasts, status lines/pills and `title`/`placeholder`/`aria-label` tooltips are localized
  too (for example `Live · N programs`, `previewing · N cues`, `N stored cues`, `saved/added/
  updated/removed`, `materialized`, `Cleared caption cues for channel #N`). Caption cue text is
  marked `data-no-i18n` so user captions are never altered. English stays the default and the
  static HTML source remains English for tests and no-JS readability.

## Channel lifecycle and workers

States are serialized in PascalCase: `Waiting`, `Queued`, `Recording`, `Pending`, `Complete`,
`Failed`.

```
Waiting --start--> Queued --spawn workers--> Recording --stop--> Pending --complete--> Complete
   \                  \                         \                  \
    +------------------+-------------------------+------------------+--fail--> Failed
```

| State | Allowed next states |
|---|---|
| `Waiting` | `Queued`, `Failed` |
| `Queued` | `Recording`, `Failed` |
| `Recording` | `Pending`, `Failed` |
| `Pending` | `Complete`, `Failed` |
| `Complete` | none (terminal) |
| `Failed` | none (terminal) |

| Operation | Allowed from | Transition | Worker effect |
|---|---|---|---|
| `start` | `Waiting` | `Waiting -> Queued -> Recording` | Spawns three real `ocstream worker` child processes (`program`, `encode`, `preview`) with `Command::new(current_exe)`; each child gets `--kind`, `--channel <id>` and a GUID-shaped `--id` |
| `stop` | `Recording` | `Recording -> Pending` | Kills and reaps the `program` and `preview` children; the `encode` child stays alive (with its stdin pipe open) to drain the pending output |
| `complete` | `Pending` | `Pending -> Complete` | Kills and reaps the draining `encode` child; all worker flags cleared |
| `fail` | any non-terminal | `* -> Failed` | All worker children are killed and reaped |
| `remove` | any state | channel removed | All worker children of the channel are killed and reaped |

`ChannelManager` stores the `Child` handles, PIDs and child stdin pipes in a shared
`ProcessTable` keyed by `(channel id, worker kind)`. The piped stdin handle stays open for the
lifetime of the worker; if the parent process exits or is killed, the OS closes the pipe and the
worker's stdin reader sees EOF, so the child exits on its own rather than lingering as an orphan.
Dropping the last `ChannelManager`/`AppState` clone kills every remaining child
(`ProcessTable::drop`), and if spawning any child fails the already-spawned children of that
attempt are terminated and the channel becomes `Failed`. `GET /api/workers` rows and the
`"workers"` array returned by channel `start`/`stop`/`complete` include the live `"pid"`; channel
JSON itself is unchanged. Tests can redirect worker spawning with
`ChannelManager::with_worker_exe(path)`; the default remains `std::env::current_exe()`.

| State | `program` | `encode` | `preview` |
|---|---|---|---|
| `Waiting` | false | false | false |
| `Queued` (transient inside `start`) | false | false | false |
| `Recording` | true | true | true |
| `Pending` | false | true | false |
| `Complete` / `Failed` | false | false | false |

Creating a channel requires non-empty `name` and `source` after trimming; ids start at 1 and the
manager allocates ids monotonically. Illegal transitions return an error and change neither state
nor worker flags.

## Configuration generated by `gen-config`

```json
{
  "product": { "...": "identity.rs ProductInfo" },
  "outputs": {
    "endpoint": "http://127.0.0.1:9000",
    "bucket": "opencapture-stream",
    "access_key": "opencapture",
    "secret_key": "change-me-before-use",
    "mode": "push",
    "region": "us-east-1"
  },
  "snmp": { "enabled": false, "community": "opencapture", "trap_destination": "" },
  "snmp_oids": { "enterprise_base": "1.3.6.1.4.1.32473.1", "objects": { "...": "..." } }
}
```

### Outputs (`outputs.rs`)

Validation is pure; it performs no network I/O and uses no vendor cloud SDK.

- `endpoint` must start with lowercase `http://` or `https://`, contain a non-empty authority
  (host, optionally port), and contain no whitespace or control characters.
- `bucket`, `access_key` and `secret_key` must each be non-empty after trimming.
- `mode` must be exactly `push` or `deploy`.
- `region` is optional in JSON (defaults to `us-east-1`, so pre-region documents load). It must
  be non-empty and contain only ASCII letters, digits, `-` or `_`; `PUT /api/outputs/config`
  keeps the currently configured region when the request omits the key.
- The default endpoint is localhost and the default secret is a placeholder. Replace both before
  using any real S3-compatible service. Configuration validation itself performs no network I/O;
  only `POST /api/outputs/push` (and the push-queue processor) sends a signed HTTP(S) request to
  the configured `http://` or verified-TLS `https://` endpoint, with `OCSTREAM_TLS_CA_FILE` as the
  optional extra CA PEM bundle described in the HTTPS trust section.

### SNMP (`snmp.rs`)

`SnmpAgentConfig` validates:

- `community` must contain no whitespace/control characters; it must be non-empty when `enabled`
  is true (a blank community is tolerated only while the agent is disabled).
- `trap_destination` is either empty (no trap receiver) or `host:port` / `[IPv6]:port`, with a
  non-empty hostname, IPv4 or bracketed IPv6 literal and a numeric port in `1..=65535`.

`OidMap` is our own configurable `enterprise_base -> { object_name: oid }` map. The placeholder
base `1.3.6.1.4.1.32473.1` uses the IANA documentation enterprise number (32473) and carries no
third-party MIB object numbers. Before production use, set `enterprise_base` to the deployment's
assigned enterprise subtree and replace the six sample objects (`product_name`, `product_version`,
`service_state`, `channel_count`, `channel_state`, `channel_state_trap`). Validation requires a
numeric base below `1.3.6.1.4.1.`, non-empty whitespace-free object names, and valid numeric object
OIDs strictly beneath the configured base.

## Tests

`cargo test -q` runs:

- identity branding/manifest/version tests;
- exhaustive 6×6 state-transition matrix, worker spawn/exit flags, channel lifecycle incl.
  failure cleanup, manager CRUD/lifecycle and worker snapshot tests;
- output config endpoint/bucket/key/mode validation and JSON round-trip tests;
- SNMP agent validation, trap-destination cases, placeholder/custom OID map validation and JSON
  tests;
- HTTP route tests for all endpoints/status codes plus a real `TcpListener` round-trip test
  covering split `Content-Length` bodies, state persistence across connections, malformed
  `Content-Length` (400) and oversized body (413);
- route tests for sources CRUD (kind/name/url/config validation, update, delete), programs CRUD
  (description/renditions, update, delete), assets (std base64 decode, 5 MiB decoded 413 limit,
  file write/list/delete under `data/assets/`, traversal-name rejection), channel metadata
  create/update, schedules (channel existence, `start_ms` bounds, note, list/delete), settings
  (seven defaults, partial merge, validation failures leave state unchanged), outputs update via
  PUT/POST (validation via `outputs.rs`), atomic config import (compound apply, invalid rollback)
  and 405 checks for new routes;
- base64 unit vectors, source/program store CRUD, settings merge/validation and asset-name
  validation tests in `src/store.rs`; protocol command tests for `GetSources`/`AddSource`/
  `UpdateSource`/`RemoveSource`, `GetPrograms`/`AddProgram`/`UpdateProgram`/`RemoveProgram`,
  `GetSchedules`/`AddSchedule`/`RemoveSchedule`, `UpdateChannel` and extended `AddChannel`/
  `DescribeChannel`;
- Web GUI route tests: `GET /` returns the embedded HTML containing `OpenCapture Stream`,
  `GET /ui/app.js` and `GET /ui/style.css` return the embedded script and stylesheet, query
  strings are ignored, non-GET methods are 405 and unknown asset paths are 404, plus a real
  `TcpListener` round trip asserting content types, `Content-Length`, CSP/security headers and the
  exact embedded bodies;
- `GET /api/snmp` route tests for the default valid configuration and for an invalid state;
- UI depth feature tests (`tests/ui_features_test.rs`): program tree persistence with conditions
  and audio-track routes (`ProgramStore::copy`, nested rendition/segment/material payloads),
  encoder CRUD / presets / custom + all-presets streams / validation / snapshot reload, package
  variants CRUD + copy + materialization status + preview + `/packages/...` artifact serving +
  standalone preview pages + `/live/captions/...` route, structured schedule events (weekdays,
  ranges, titles, edit route, daily/weekly/monthly recurrence tick re-arming and exhaustion,
  legacy state load), the read-only channel captioning preview route, and the follow-up tests in
  `tests/followup_test.rs`: weekday-filtered weekly/daily/monthly recurrence math (month-end
  anchors, leap years, no-match days, time windows, range/end bounds), tick behavior for matching
  and non-matching days, missed windows and range-start skipping, per-variant HLS/DASH/descriptor
  materialization + master playlist + nested `/packages/...` serving + `source_file` ffmpeg error
  and placeholder fallback, `POST /api/qr` matrix/SVG structure & validation, WebVTT/SRT/inline/
  cues parsing via `/api/channels/{id}/captions` and preview cue source switching, and every
  extended protocol command for captions, encoders/streams, package variants and program-depth
  entities including periodic state-file persistence;
- final gap-fill tests (`tests/final_pass_test.rs`): IANA timezone/DST spring-forward gaps,
  fall-back overlaps and window ends, HTTP tick re-arming across DST, invalid zone rejection;
  monthly `nth_weekday` (incl. fifth and last weekday), `all_matching_weekdays`, leap/non-leap
  anchor clamping, validation and HTTP/protocol persistence with timezone; real login/session
  tokens, PBKDF2 verification, expiry, `ApiAccess` role enforcement under `require_api_token`,
  demo fallback when users are empty, logout, password change/revocation and runtime-only
  session storage; caption SCC/WebVTT/SRT export routes and style sanitization; QR mode fields and
  numeric/alphanumeric maximums; embedded vendored player and UI-control contract; plus
  `src/qr.rs::known_vector_matrices_match_independent_encoder` (independent `qrcode` reference
  matrices for numeric, alphanumeric and byte modes) and `src/users.rs` session unit tests;
- final follow-up tests (`tests/followup2_test.rs`): non-zero UTC offsets with overnight/missed
  windows and legacy UTC default, monthly anchor-day weekday filtering, QR ECC L/M/Q/H with
  UTF-8 ECI and versions up to 40 via HTTP + protocol, SCC import + WebVTT metadata captions +
  live channel preview playlist route and `preview_available` fields, per-variant ffmpeg ladder
  transcoding checked with ffprobe and decode-to-null (skipped when ffmpeg is unavailable),
  structured `AddSchedule`/`UpdateSchedule`/`UpdateCalendarEvent` and package materialize/
  preview/QR protocol commands with persistence, plus `tests/preview_parse_test.js` fixture
  assertions run through Node (and `node --check` on app/preview scripts);
- Web GUI alignment tests in `src/ui.rs`: the left navigation keeps the five workspace
  destinations in order (`Sources`, `Programs`, `Encoders`, `Packages`, `Channels`) followed by
  `Workers` / `SNMP` / `Protocol Console`; all seven screen sections exist; the Sign In gate,
  account and system menus, screen/dialog labels, S3 Push hints, the seven Settings tabs (in
  order) and the reference port map labels appear in `index.html`; no statically disabled
  placeholder controls, no `Planned`/`not available in this build`/`Save (demo)` copy, and
  functional form/control IDs exist for sources, programs, assets, schedules, settings, channel
  metadata, outputs save/preview and encoder streams; `app.js` implements the persistent
  `sessionStorage` + `localStorage` auth gate, dynamic zh-Hant rewrites for statuses/errors,
  same-origin live preview binding, WebVTT overlay styling, hash routes, modal dialogs, real CRUD
  handlers, export/import/log actions, validation, the `POST /api/command` console and
  same-origin-only `fetchJson(...)` calls;
- embedded-asset tests proving the UI references no external URLs, fonts, CDNs or `WebSocket`
  dialing (vanilla same-origin `fetch` only);
- CLI integration tests for `version`, usage errors, `gen-config` output validation and `serve`
  rejecting a corrupt state file (exit 1, file untouched);
- state persistence tests: channel/source/program/schedule/settings/outputs mutations via routes
  plus a protocol command save atomically (parent dirs created, no temp file left), reload into an
  identical `AppState` JSON and identical API views, tick persistence of `fired`/`next_schedule_id`;
  malformed/invalid state files rejected without overwrite; unknown fields ignored; save failure
  rolls back in-memory changes and returns 500 / protocol error envelope; `OCSTREAM_STATE_PATH`
  override and default path fallback;
- schedule executor tests: `tick_schedules` boundary (not due/due/future), `Waiting` channel start
  with workers, `fired` marking, no double-fire, recording channel skipped and left unfired, two
  due schedules starting one channel once; `POST /api/schedules/tick` with numeric/string/omitted
  `now_ms`, invalid bodies (400), GET (405); a real non-blocking `serve()` loop firing a due
  schedule while answering HTTP;
- **real worker process tests** (`src/worker.rs`, `tests/workers_test.rs`): `ocstream worker`
  ready line with PID/kind/channel/id for all three kinds, heartbeat lines every ~500 ms with
  increasing `seq`, clean stdin-EOF exit + `exit` line, hidden help and exit-64 malformed args;
  `ChannelManager` start spawns real children whose OS PIDs are verified alive with an
  independent `tasklist` / `kill -0` probe, `stop` kills and reaps program/preview while encode
  stays alive and drains, `complete` kills encode and clears all PIDs, drop/`remove` kill live
  children, spawn failure fails the channel with no leaked workers; `serve` CLI end-to-end
  (health, GUI `GET /`, channel create/start with live PIDs, then hard-killing the server and
  proving the workers self-exit on stdin EOF with no orphans); `serve-ws` CLI WebSocket handshake
  + `GetLiveStreamVersion` + package commands persisted to the state file;
- **package tests** (`src/packages.rs`, `tests/packages_test.rs`): all eleven `PackageType`
  strings/numeric values round-trip; HLS playlist exact content and 188-byte `0x47` placeholder
  segment; minimal MPD XML; descriptor JSON for the other nine types; REST CRUD/validation/405s;
  materialization via `POST /api/packages/{id}/materialize` for every type; packages persisted in
  the state snapshot, reload equality, legacy documents without `packages`, and corrupt package
  snapshots rejected; protocol `GetPackages`/`AddPackage`/`UpdatePackage`/`RemovePackage`;
- **SigV4 and S3 push tests** (`src/sigv4.rs`, `src/s3push.rs`, `tests/push_test.rs`): SHA-256
  FIPS vectors, RFC 4231 HMAC-SHA256 vectors, URI encoding, AMZ date formatting, AWS S3
  `GET Object` documented SigV4 signature vector and a pinned path-style `PUT Object` vector;
  local TCP mock S3 server asserting `PUT /bucket/key HTTP/1.1`,
  `Authorization: AWS4-HMAC-SHA256 ...` (credential scope with configured region), signed
  payload hash and exact received body; path-style prefix and percent-encoded keys; non-2xx
  recorded as a failed attempt; `https://` transport failure (unreachable TLS listener) mapped to
  502; connection-refused transport error; `POST /api/outputs/push` for `content_base64` and
  `path` sources with independent signature recomputation, `S3PushState` recorded in
  `AppState::last_push`, request validation, 502 mapping, and configurable/preserved
  `outputs.region`;
- **HTTPS push + TLS trust tests** (`tests/tls_push_test.rs`): ephemeral `rcgen` test CA and
  server certificate, local loopback `rustls` TLS server, real `put_object`/`put_object_with_headers`
  and `POST /api/outputs/push` over `https://` with `OCSTREAM_TLS_CA_FILE`; request line, path
  encoding, headers, body and an independent SigV4 signature recomputation match the captured TLS
  request; untrusted certificate chain and hostname-mismatched certificate are rejected with
  clear `TLS certificate verification failed ...` / `TLS hostname verification failed ...` errors;
  missing/invalid/empty CA files fail as validation errors before connecting; route map for TLS
  failures is 502;
- **real media output tests** (`tests/media_outputs_test.rs`): lavfi H.264/AAC source clip
  generated on-host then materialized with ffmpeg into MPEG-TS (`<stem>.ts`, sync bytes at
  188-byte packet boundaries, ffprobe h264/aac, decode-to-null; TS variant transcode to
  160x90), MP3 (`<stem>.mp3`, ID3/MPEG sync magic, ffprobe mp3-only, duration, decode; plus
  configured missing `mp3_encoder` falling back to a working encoder), CMAF (`init.mp4`
  `ftyp`+`moov`, `seg*.m4s` `moof`+`mdat`, HLS `EXT-X-MAP` VOD playlist, DASH `manifest.mpd`
  `init-stream*.m4s`/`chunk-stream*.m4s`, ffprobe + decode), and pre-existing HLS/DASH/MP4
  outputs; REST materialization status/URLs and artifact serving content types for real
  TS/MP3/CMAF; live/platform package descriptor honesty (`media_produced:false`) and refusal
  when a target is configured;
- **live publish tests** (`tests/live_publish_test.rs` + `src/live_publish.rs`): request/target
  validation and argv construction for all eight protocols, no-shell metacharacter target kept
  as one argv entry, capacity bound/stop/cancel/status shapes, HTTP error mapping;
  real loopback publishing through `/api/live/publish` verified against local peers: RTMP with
  `ffmpeg -listen 1` receiver (FLV magic, ffprobe h264/aac, decode), SRT with libsrt listener
  receiver (MPEG-TS sync/ffprobe/decode), UDP and TCP with local ffmpeg receivers, RTP captured
  by a local UDP socket (RTP v2, payload type 33, reconstructed MPEG-TS ffprobe h264/aac), and a
  real timeout watchdog test that kills/reaps a long-running job (`timed_out`) plus terminal
  stop/cancel semantics; RTMPS through a local in-process `rustls` TLS 1.3 terminator (ephemeral
  `rcgen` CA supplied via `tls_ca_file`) in front of `ffmpeg -listen 1 rtmp://` (FLV magic,
  ffprobe h264/aac, decode, negotiated TLS version/handshake recorded) and RIST through a local
  `ffmpeg -i rist://@127.0.0.1:<port>` librist listener writing probeable H.264/AAC MPEG-TS before
  the job is stopped through the API;
- **webhook tests** (`tests/webhooks_test.rs` + `src/webhooks.rs`): CRUD/validation, secret
  redaction in every API reply, secret preserved on partial/blank-secret update and after state
  reload, legacy state without `webhooks` loading as an empty store, signed envelope verification
  against a local HTTP receiver (independent `sigv4::hmac_sha256` recomputation, envelope fields,
  headers, identical signed body on retries, `X-OCStream-Attempt`), retry policy (500→200 retried,
  400 tried once and never retried, 429→204 retried, 503×3 stops at 3 attempts, closed port
  transport retried 3 times), delivery log bound/order/filter, stats updates and persistence,
  HTTPS delivery with a trusted local `rustls`/`rcgen` receiver and rejection of an untrusted
  chain with a clear `TLS ...` error and no request delivered, and real action-triggered events
  for channel create/start/stop, package materialization completed/failed, live publish
  started/completed/failed/stopped plus an event-filter check.

A live browser smoke test (Firefox via the DevTools MCP) was also run against a compiled `ocstream
serve` instance: sign-in, source/program creation, channel dialog create, schedule quick-add and
event save/delete, settings save, outputs save and asset upload/list/delete all completed with no
JavaScript errors.

See [ARCHITECTURE.md](ARCHITECTURE.md) for module boundaries and verification mapping.

## Clean-room and license

This is an independent clean-room reimplementation. Product branding, documentation and
handwritten UI/assets are OpenCapture's own; third-party components are limited to the Rust crate
dependencies and the locally vendored browser players recorded with versions, licenses and license
files in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) and `licenses/`. Third-party product
names, if any appear in nominative contexts outside this repository, are used only for
identification. Licensed under Apache-2.0; see [LICENSE](LICENSE).

## WebSocket command protocol core (2026-12-19)

`src/protocol.rs` — `handle_command(&mut AppState, text_frame) -> Vec<Value>` maps a JSON command
frame (`{"command","data","context"?,"identifier"}`) to reply frames (`{"command","identifier","data"}`).
Implemented commands (names from `evidence/livestream-ws-command-fields.tsv`):
`GetLiveStreamVersion`, `GetLiveSourceVersion`, `Authenticate`, `GetUser`, `GetChannels`,
`SubscribeChannels`, `GetChannel`, `SyncAndGetChannel`, `AddChannel`, `UpdateChannel`,
`RemoveChannel`, `DescribeChannel`, `RequestChannelPreview`, `GetSources`, `AddSource`,
`UpdateSource`, `RemoveSource`, `GetPrograms`, `AddProgram`, `UpdateProgram`, `RemoveProgram`,
`GetPackages`, `AddPackage`, `UpdatePackage`, `RemovePackage`, `GetSchedules`, `AddSchedule`,
`RemoveSchedule`. Package commands accept flexible field spellings (`Name`/`name`,
`PackageType`/`package_type`/`Type`/`type`, `ChannelId`/`channel_id`/`channelId`, `Config`/`config`)
and return `{"value": "<id>", "package": {...}}` for Add/Update; `AddPackage`, `UpdatePackage`
and `RemovePackage` are persisted like the other mutating commands. Own error shape
`data: {"Description": "..."}`.
The same handler is served over HTTP by `POST /api/command` and over the standalone WebSocket
listener (`ocstream serve-ws <port>`, `src/ws.rs`). The Web GUI's Command Protocol Console sends
real envelopes to `POST /api/command` and shows the returned reply frame; it does not open a
WebSocket from the browser.

Extended commands (all persisted when the state is bound to a state file):
- **Encoders/streams:** `GetEncoders`/`GetEncoderInventory`, `GetEncoder`, `DescribeEncoder`,
  `AddEncoder`, `UpdateEncoder`, `CopyEncoder`, `RemoveEncoder`, `GetEncoderStreams`/
  `SubscribeEncoderStreams`, `GetEncoderStream`/`GetStream`/`DescribeStream`, `AddEncoderStream`
  (custom fields or `Preset`), `AddEncoderStreamFromPreset`, `AddEncoderStreamFromAllPresets`,
  `UpdateEncoderStream`, `CopyEncoderStream`, `RemoveEncoderStream`. Data uses `EncoderId`/
  `StreamId` (or `value` fallbacks) and camel/snake field aliases (`VideoCodec`, `video_codec`,
  `AudioBitrateKbps`, …); replies carry `Stream`/`Streams`/`Encoder` and `value` ids.
- **Packages/variants:** `GetPackage`, `CopyPackage`, `GetPackageVariants`/
  `SubscribePackageVariants`, `GetPackageVariant`, `DescribeVariant`, `AddPackageVariant`,
  `UpdatePackageVariant`, `CopyPackageVariant`, `RemovePackageVariant` with `PackageId`/
  `VariantId` and `Name`, `Rendition`, `VideoStream`, `AudioStream`, `Config` fields.
- **Program depth:** `GetProgram`, `CopyProgram`, `GetRenditionDetail`/`GetRenditionInventory`/
  `DescribeRendition`, `AddRendition`, `UpdateRendition`, `CopyRendition`, `RemoveRendition`,
  `SetRenditionAudioTracks`, `AddRenditionSegment`, `UpdateRenditionSegment`,
  `RemoveRenditionSegment`, `PrioritizeRenditionSegments` (`Order` or `From`/`To`),
  `AddSegmentMaterial`, `UpdateSegmentMaterial`, `RemoveSegmentMaterial`,
  `ReorderSegmentMaterials` (`Order` or `From`/`To`), `SetSegmentStartCondition`,
  `SetSegmentEndCondition` (`Condition` object or flat `Type`/`Value`/`OffsetMs`),
  `SetActiveSegmentCommand` — addressed by `ProgramId`, `RenditionIndex`, `SegmentIndex`,
  `MaterialIndex`. String renditions are promoted to structured objects with one default
  `Primary Segment`; object renditions keep an explicit empty `segments` array.
- **Captions:** `SetChannelCaptions` (`ChannelId` + `Content`/`Format` or `Cues`) and
  `GetChannelCaptions` (`ChannelId`).

## State persistence and schedule executor (2026-12-19)

- `AppState` is persisted to `./data/ocstream-state.json` (override `OCSTREAM_STATE_PATH`) via
  `AppState::load_or_new(path)` and `AppState::save()`; `serve`/`serve-ws` load it before binding,
  print the state path in the startup line and exit `1` on a corrupt/invalid file without
  overwriting it. Saves are atomic (sibling temp file + rename, parent dirs created) and run after
  every successful mutating HTTP route (`POST`/`PUT`/`DELETE`, excluding file-only asset routes)
  and every successful mutating protocol command; save failure rolls the in-memory state back and
  returns `500 {"error":"state save failed: ..."}` (protocol: error envelope in 200 reply).
  `AppState::new()` remains in-memory with no state path.
- Schedules now carry `"fired"` (default `false`). `AppState::tick_schedules(now_ms)` starts due
  `Waiting` channels once and marks their schedule fired; `serve` ticks it on a non-blocking listener
  loop with a 200 ms idle sleep, and `POST /api/schedules/tick` (optional `{"now_ms":N}`) exposes
  it deterministically, returning `{"ok":true,"now_ms":N,"started":[channel ids]}`.
- `gen-config` is unchanged; its output is not the state-file format.

## Specimen-gap round: media pipeline, preview wiring, SNMP agent, REST token auth, push queue (2026-12-19)

- **Per-channel media pipeline (`src/media_pipeline.rs`)**: channels accept optional
  `source_url`, `output_dir` and `segment_secs` (1..=60, default 2). `POST /api/channels/{id}/start`
  spawns one real `ffmpeg` HLS live segmenter child per configured channel (`lavfi:<graph>`, looped
  local file, or URL) writing `<output_dir>/index.m3u8` plus `seg%06d.ts` segments (default output
  root `data/channels/<id>`, override `OCSTREAM_CHANNELS_DIR`; ffmpeg binary override `FFMPEG_BIN`).
  The child is tracked in `ChannelManager`/`AppState`; `stop`/`complete`/`fail`/remove/drop kill and
  reap it. Start/stop responses include a `pipeline` snapshot; `GET /api/pipelines` lists all
  configured and running pipelines with PID, playlist path, existence and segments.
- **Preview fMP4 wiring (`POST /api/preview/replay`, `src/preview.rs`)**: accepts `path`,
  `data_base64` or `data_hex` for a fragmented MP4 stream plus optional `duration` (u32, default 0);
  returns the replayed `ftyp`+`moov` init segment with the `moov` duration patched at offset 32 as
  `init_base64`/`init_hex`; optional 16-byte hex `identifier`/`context` also returns a framed
  binary preview message (`frame_base64`). Subscriber state endpoints: `POST /api/preview/subscribers`
  (`{"id"?}`), `POST /api/preview/subscribers/{id}/poll` (`{"saw_data"?}`; data resets the empty
  counter, the 301st consecutive empty poll auto-closes), `GET /api/preview/subscribers`,
  `DELETE /api/preview/subscribers/{id}`.
- **SNMPv2c UDP agent (`src/snmp_agent.rs`)**: std-only BER encode/decode and GetRequest (0xA0) /
  GetNextRequest (0xA1) -> Response (0xA2) over UDP with community check. Objects come from the
  configured `OidMap` (each object exposed as scalar `<oid>.0`, GET accepts base or `.0`, GETNEXT
  walks numerically and ends with `endOfMibView`); values derive from live state (`product_name`,
  `product_version`, `service_state`, `channel_count`, `channel_state`). `snmp.bind`
  (default `127.0.0.1:163`, port 0 = ephemeral for tests) is configurable with `snmp.community`.
  `GET /api/snmp/agent`, `POST /api/snmp/agent/start` (`{"bind"?,"community"?}`), and
  `POST /api/snmp/agent/stop` drive the background thread; `serve` auto-starts it when
  `snmp.enabled` is true and refreshes the view after each request.
- **User store and REST token auth (`src/users.rs`)**: `POST /api/users`
  (`{"user_name"|"name","password","role"?,"permissions"?}`) creates a GUID-identified user with
  `base64(salt24):base64(PBKDF2-HMAC-SHA1(password, salt, 1000, 20))` password storage; roles are
  `Administrator` (default, grants `ApiAccess`), `Operator`, `Viewer`, or explicit `permissions`.
  `GET /api/users`, `GET /api/users/{id}`, `GET /api/auth`, `POST /api/auth`
  (`{"require_api_token":bool}`, default `false`) manage the store and setting; env
  `OCSTREAM_REQUIRE_API_TOKEN=1` forces it on. When enabled, every `/api` request except public
  `GET /api/auth`, `POST /api/login` and `POST /api/logout` needs header `token:` containing either
  a user GUID with `ApiAccess` or an unexpired login session token (`POST /api/login`, 64 hex
  chars, 8 h or 7 days with `remember`) whose user has `ApiAccess`; otherwise HTTP 401 with the
  exact plain-text body `Unauthorized. To get authorization, see <host>:18000/Help`. Sessions are
  runtime-only and hashed at rest in memory; `POST /api/logout` revokes one and
  `POST /api/password` verifies the old PBKDF2 hash, re-hashes the new password, revokes all of
  that user's sessions and returns a new token. `GET /api/session` reports the caller identity.
  Inbound TLS listeners are not implemented (loopback plain HTTP remains a documented remaining
  gap; outbound S3 push HTTPS TLS is implemented separately).
- **Push queue scheduler (`src/push_daemon.rs`)**: `POST /api/push/queue/process`
  (`{"dir","prefix"?,"compress_manifest"?,"now_secs"?,"retry_interval_secs"?}`) drains a directory
  queue through the SigV4 push client using `push_policy` retries (2 local tries in round 1, 1 in
  later rounds, 3 outer rounds then drop, default 10 s between rounds), master-playlist-once and
  variant-release gating, and `put_manifest` stored-gzip + content-type + prefix keys.
  `GET /api/push/queue` reports runtime queue state; setting `OCSTREAM_PUSH_QUEUE_DIR` (plus
  optional `OCSTREAM_PUSH_QUEUE_PREFIX`, `OCSTREAM_PUSH_QUEUE_INTERVAL_MS`) also runs the queue
  from the `serve` loop.
- **Hardware acceleration**: `GET /api/hwaccel` / `GET /api/hwaccel/probe` report the selected
  encoder, probe results (Intel QSV, AMD AMF, NVIDIA NVENC, Microsoft MF, VAAPI), per-codec
  `choices` (CPU + usable hardware encoders) and a live `capacity` snapshot. Channel create/update
  accepts an optional `encode` object (or top-level `codec`, `prefer`, `encoder`, `device`/`gpu`,
  `force_gpu`, `threads`, `filter_threads`, `bitrate`, `low_priority`; `prefer` = string or array/
  comma-separated vendor order `auto`/`nvidia`/`amd`/`intel`/`microsoft`/`vaapi`/`cpu`, explicit
  `encoder` and NVENC `device` index supported). The channel HLS segmenter resolves the encoder
  with an active probe, fails on `force_gpu` without usable hardware, holds a capacity permit for
  the life of the child, and falls back to CPU when a hardware encoder exits during startup; the
  pipeline snapshot reports `encoder`, `hardware` and `vendor`. Admission limits: CPU load 70%,
  GPU load 85% when measurable, free memory reserve 512 MB, total jobs `clamp(cpus/4, 1, 4)`,
  hardware sessions per encoder 2, CPU thread budget; over-capacity starts return HTTP 429 with a
  `capacity:` error after the queue timeout (`OC_HWACCEL_MAX_JOBS`,
  `OC_HWACCEL_MAX_ENCODER_JOBS`, `OC_HWACCEL_MAX_CPU_PERCENT`, `OC_HWACCEL_MAX_GPU_PERCENT`,
  `OC_HWACCEL_MIN_FREE_MEMORY_MB`, `OC_HWACCEL_QUEUE_WAIT_MS`). Workers pass
  `-threads`/`-filter_threads`/`-filter_complex_threads` (env `OC_ENCODE_THREADS`/`OC_FILTER_THREADS`)
  and run at Windows below-normal priority unless `OC_ENCODE_LOW_PRIORITY=0`. On Windows capacity
  jobs/threads are coordinated across all product processes (`capacity.scope = "system-shared"`,
  dead PIDs cleaned); explicit `encoder` is strict and `device` is NVENC index or `any`.

## Final gap-fill round (2026-12-19)

- **Timezone/DST and monthly recurrence**: schedules persist an optional IANA `timezone`
  (`America/New_York`, etc.) alongside legacy `tz_offset_minutes`; day, weekday, month-day,
  event-time window, start/end, range and tick re-arming math resolve wall-clock times in that zone
  using `chrono` / `chrono-tz` (spring-forward gaps advance to the first valid instant, fall-back
  overlaps choose the earliest start and the later window end). Monthly recurrence adds
  `monthly_mode` (`anchor_day`, `nth_weekday`, `all_matching_weekdays`) and signed `ordinal`
  (`1..=5` or `-5..=-1`); HTTP and protocol (aliases `Timezone`, `MonthlyMode`, `Ordinal`) accept
  them, and the Web GUI event dialog adds a timezone selector plus monthly mode/ordinal/anchor-day
  controls with browser-side DST-aware conversion. Verified by spring-forward/fall-back tests,
  fifth-weekday/last-weekday/all-matching/leap tests, and HTTP tick + persistence tests.
- **QR optimization**: `src/qr.rs` selects numeric, alphanumeric or byte segments per payload
  (numeric max 7089, alphanumeric max 4296 at 40-L; UTF-8 ECI 26 for non-ASCII byte payloads);
  `POST /api/qr` returns `mode`, and the preview dialog shows it. Unit tests cover the independent
  matrix decoder, known reference matrices generated with the separate `qrcode` library, capacity
  boundaries and mask selection.
- **Captions depth**: SCC parsing handles pop-on memory (RCL/EOC/EDM/ENM), direct/roll-up modes
  (RDC/RU2-4, CR), backspace, mid-row and background colors, special North American characters and
  extended Spanish/French/Portuguese/German/Danish sets; exporters produce Scenarist SCC
  (`export_scc`/`export_cea608`), WebVTT and SRT, with HTTP export routes and dialog buttons.
  Imported WebVTT `STYLE` blocks/classes are sanitized to the allowlisted overlay subset
  (`color`, `background-color`, `text-align`, `position`) and applied to overlay elements through
  individual CSS properties with XSS-safety tests. Locally vendored hls.js/dash.js players power
  preview pages and the in-app captioning live preview, with native/parsed-details fallbacks.
- **HLS master measurements**: after per-variant ffmpeg transcoding, `probe_variant_media` runs
  `ffprobe` on each generated variant playlist and the master playlist advertises the measured
  resolution, H.264/HEVC/AV1 + AAC RFC 6381 `CODECS` and bandwidth derived from actual segment
  bytes/duration (falling back to configured targets only for placeholders/unprobeable output);
  the real transcode ladder test verifies the measured attributes against the generated files.
- **Preview parser and rendition switching**: `ui/preview-parse.js` adds XLink parsing
  (`xlink:href`/`actuate`/`show`/`role` on Period, AdaptationSet, Representation, EventStream and
  segment containers) and EventStream/Event parsing (scheme/value/timescale/presentationTime/
  duration/id/messageData), with fixtures in `tests/preview_parse_test.js` run by the Node-driven
  Rust test. Preview pages add HLS variant / alternate audio / subtitle selectors and DASH
  Video/Audio Representation selectors.
- **Real auth**: server-side `POST /api/login` verifies stored users against PBKDF2-HMAC-SHA1 and
  issues hashed-at-rest, expiring session tokens; `POST /api/logout`, `POST /api/password` and
  `GET /api/session` complete the flow. When `require_api_token` is enabled, both static user GUID
  tokens and login session tokens require `ApiAccess`; login/logout and `GET /api/auth` remain
  public. The Web GUI signs in through `/api/login` when users exist (falling back to the local
  demo `admin` gate while the store is empty), attaches the token header, logs out through the
  server, and changes passwords through `/api/password`. Sessions are runtime-only. Inbound TLS
  listeners remain unimplemented and are documented as a remaining gap (outbound `https://` S3
  push uses verified TLS).
- **Third-party notices**: `THIRD_PARTY_NOTICES.md` and `licenses/` record every Cargo.lock crate
  (versions, license expressions, license texts) and the vendored hls.js 1.7.5 (Apache-2.0) and
  dash.js 5.3.0 (BSD-3-Clause) assets. `Cargo.toml`/`Cargo.lock` add `chrono` 0.4 and
  `chrono-tz` 0.10 (MIT OR Apache-2.0) plus their lockfile transitive dependencies; the M2 round
  adds `rustls` 0.23 (Apache-2.0 OR ISC OR MIT, `ring` provider), `rustls-native-certs` 0.8 and
  `rustls-pemfile` 2.2 (Apache-2.0 OR ISC OR MIT), dev-dependency `rcgen` 0.13 (MIT OR
  Apache-2.0) and 38 resolved transitive crate packages, all permissively licensed.

## M2 round: HTTPS push TLS, real output packages and live publishing (2026-12-19)

- **HTTPS S3 push**: `http://` endpoints keep the original `TcpStream` client and SigV4 signing
  byte-for-byte. `https://` endpoints use the same signed request over a `rustls` TLS 1.2/1.3
  session with certificate-chain and hostname verification against the platform public roots plus
  an optional extra CA PEM bundle in `OCSTREAM_TLS_CA_FILE`. TLS/hostname failures return clear
  `TLS ...` transport errors (`502` via the push route); a missing/invalid CA file is a validation
  error (`400`) before connecting. No verification disable switch or plaintext fallback exists.
- **Real output materialization**: when `source_file` is configured, ffmpeg now builds real
  outputs for `transportstream` (`<stem>.ts` always), `mp3` (`<stem>.mp3`, real audio encode with
  `libmp3lame` and working fallback to `libshine`/`mp3`; `mp3_encoder` override and
  `audio_bitrate_kbps` supported) and `cmaf` (fragmented MP4 HLS `index.m3u8` + `init.mp4` +
  `seg*.m4s` and DASH `manifest.mpd` + `init-stream*.m4s` + `chunk-stream*.m4s`), while
  preserving HLS/DASH/MP4 and variant-ladder transcoding. DASH output files are now written in
  the package directory (via ffmpeg's working directory) rather than the process CWD.
- **Live/platform package types**: `rtmp`, `youtubelive`, `facebooklive`, `periscope` and
  `rtmpazure` never produce fake media files. Without a configured target, materialization writes
  `descriptor.json` with `kind:"live_publish_destination"`, `media_produced:false`,
  `requires_live_publish:true` and `publish_endpoint:"/api/live/publish"`; with a configured
  target it refuses and points to the live publish API.
- **Bounded live publisher API** (`src/live_publish.rs`, runtime-only `AppState::live_publisher`):
  `GET/POST /api/live/publish`, `GET /api/live/publish/{id}`,
  `POST /api/live/publish/{id}/stop` and `POST /api/live/publish/{id}/cancel`. Jobs run ffmpeg
  with explicit argv (no shell) for `rtmp`/`rtmps` (`-f flv`, H.264/AAC; RTMP targets require an
  `app/stream` path), `srt`/`rist`/`mpegts`/`udp`/`tcp` (`-f mpegts`) and `rtp`
  (`-f rtp_mpegts`). Source may be a local `source_file` (optionally looped), a
  `source_url`/`lavfi:<graph>`. Jobs resolve encoders and acquire capacity permits through the
  existing `hwaccel` policy (CPU fallback after a hardware init failure unless `force_gpu`),
  expose pid/status/exit code/args/bounded stderr tail, enforce `OCSTREAM_LIVE_PUBLISH_MAX_JOBS`
  (default 4, clamp 1..=32), `OCSTREAM_LIVE_PUBLISH_MAX_HISTORY` (default 64, clamp 1..=512) and
  a hard timeout watchdog (default 3600 s, 1..=86400 s), and kill/reap children on stop, cancel,
  timeout or drop. Capacity exhaustion maps to `429`.
- **UI**: the Packages screen adds a **Live Publish** panel with protocol/target/source/timeout/
  package inputs, Start/Refresh/Stop/Cancel actions, a job list, selected-job detail and stderr
  view backed by `/api/live/publish`; the outputs hints panel now describes the real HTTP/HTTPS
  SigV4 transport.
- **Limitations**: inbound TLS listeners (REST/WebSocket server) remain unimplemented. For
  outbound live publishing, local loopback peers verify RTMP, SRT, UDP, TCP and RTP; `rtmps` and
  `rist` command construction/validation is covered by tests but no local TLS-RTMP or RIST
  listener receiver is exercised, and `rtmps` server-certificate trust is whatever the installed
  ffmpeg build's protocol stack enforces. All live publisher job state is in memory only and is
  not part of the persisted state document.
- **Verification**: run `cargo test -q` with `CARGO_TARGET_DIR` set; the new test files are
  `tests/tls_push_test.rs`, `tests/media_outputs_test.rs` and `tests/live_publish_test.rs`.

## M2 P1 round: signed outbound webhooks and RTMPS/RIST peer verification (2026-12-19)

- **Webhook subscriptions** (`src/webhooks.rs`, `src/http.rs`, `src/lib.rs`): persisted
  `WebhookStore` (shared handle in `AppState.webhooks`) with `next_id`/`items`, per-subscription
  name, validated `http://`/`https://` URL, 8..=256-char signing secret, event filter (`*` or
  known events), enabled flag, created/updated timestamps and delivery statistics. The state
  document gains an optional `webhooks` section (`to_persist_json`/`from_persist_json`); state
  files without it load as an empty store, and the subscription snapshot is rolled back alongside
  the rest of `AppState` if a state save fails. API: `GET/POST /api/webhooks`,
  `GET/PUT/DELETE /api/webhooks/{id}` (PUT and POST both update), `POST /api/webhooks/{id}/test`,
  `GET /api/webhooks/deliveries`, `GET /api/webhooks/{id}/deliveries` (`?limit=1..=200`),
  `GET /api/webhooks/events`. Secrets are stored in the state file (like the S3 secret key) but
  every API response returns `has_secret: true` without the value; omitted/blank `secret` on
  update preserves the stored secret and a non-empty one rotates it. Reserved literal ids
  (`events`/`deliveries`) reject update/delete with `405`.
- **Signed delivery engine**: JSON envelope `{"id","type","timestamp","timestamp_ms","data"}`
  serialized once per event (64 KiB bound); `X-OCStream-Signature: sha256=<HMAC-SHA256(secret,
  body)>` using the existing pure-std `sigv4::hmac_sha256`/`hex_encode` (no new crates, no
  `Cargo.toml`/`Cargo.lock`/notice changes), plus `X-OCStream-Event`, `X-OCStream-Delivery`,
  `X-OCStream-Timestamp` and per-attempt `X-OCStream-Attempt` headers. One lazily started
  background worker thread per store consumes a bounded `sync_channel` (256); enqueue is
  non-blocking `try_send` and overflow records a `dropped` log entry/stats; no store lock is held
  during network I/O. 5 s connect/read/write timeouts; 16 KiB response-header bound; no redirects
  followed; `https://` reuses `s3push::build_tls_client_config` (platform roots +
  `OCSTREAM_TLS_CA_FILE`, hostname verification on) and the shared `TLS ...` error classification.
  Up to 3 attempts with 200 ms then 500 ms backoff for transport errors and `5xx`/`429`; all other
  non-2xx responses fail after one attempt. Newest 200 finished deliveries are kept in a bounded
  in-memory log (not persisted; restart clears it); subscription stats are persisted with the
  next state save.
- **Events wired**: `package.materialization.completed`/`.failed` from
  `materialize_package`; `live.publish.started` and live publish request/start failures from
  `live_publish_start_route`; `live.publish.completed`/`.failed`/`.stopped` from
  `LivePublisher` terminal transitions (new `PublishEvent`/`PublishEventSink` hooked in the
  watchdog, status/list refresh, stop and cancel paths, wired to the store in
  `live_publisher_with_webhooks`); `channel.created` from `create_channel` and
  `channel.started`/`.stopped` from `channel_action`. `src/live_publish.rs` also adds an optional
  `tls_ca_file` request field (RTMPS only, validated readable file, passed to ffmpeg as
  `-ca_file`, one argv entry, no shell).
- **RTMPS/RIST local peer verification** (`tests/live_publish_test.rs`):
  `live_publish_rtmps_and_rist_real_loopback_peers` starts the real `/api/live/publish` job for
  RTMPS against a local in-process `rustls` TLS terminator (ephemeral `rcgen` CA/server cert for
  `localhost`, test CA passed through `tls_ca_file`) that forwards decrypted RTMP to
  `ffmpeg -listen 1 rtmp://127.0.0.1:<inner>/live/key` writing FLV; the test asserts negotiated
  TLS 1.2/1.3 with a full handshake, FLV magic, ffprobe H.264/AAC and clean decode. The installed
  ffmpeg 9.0.2 (`--enable-gnutls`, `--enable-librist`, `--enable-libsrt`) cannot itself accept
  RTMPS connections: `ffmpeg -listen 1 -i rtmps://...` fails with `rtmp_listen not available for
  rtmps` (the `rtmps` protocol only wraps the client-side `tls://` connection), and without a
  trusted CA the publisher rejects a self-signed peer (`Peer certificate failed verification`) —
  hence the in-process TLS terminator plus `tls_ca_file`. RIST is verified with the ffmpeg librist
  listener (`-i rist://@127.0.0.1:<port>`) receiving looped MPEG-TS from the publish job until
  ffprobe reports H.264/AAC, then stopping the job through the API and checking TS sync bytes.
  Deterministic validation/argv tests cover `rtmps`/`rist` commands and `tls_ca_file` rules.
- **UI and i18n**: Settings gains an eighth **Webhooks** tab (subscription form with name, URL,
  write-only secret, enabled flag and event checkboxes, subscription list with Edit / Test
  delivery / Remove / stats, Recent deliveries table with status/attempts/HTTP/detail and Refresh),
  backed by `/api/webhooks*`. English labels live in `ui/index.html`/`ui/app.js` with matching
  Traditional Chinese (`zh-Hant`) dictionary entries and dynamic rewrite rules for statuses,
  validation messages and toasts. `src/ui.rs` tab-order test updated to eight tabs and asserts the
  new controls and translations.
- **Remaining gaps**: webhook delivery is at-least-once from a single worker with no durable
  outbox: queued/in-flight deliveries and the delivery log are lost on process restart, and there
  is no per-event ordering guarantee across restarts or a dead-letter store; redirects are not
  followed; statistics persist on the next state save rather than on every delivery; inbound TLS
  listeners remain unimplemented; RTMPS publishing without `tls_ca_file` still relies on the
  ffmpeg build's trust store; there is no way to disable RTMPS certificate verification.
