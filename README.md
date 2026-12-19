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

This is the standalone product slice (state-file persistence, real worker child processes, output
package materialization and built-in SigV4 HTTP push; no media capture/encode pipeline yet):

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
      `POST /api/packages/{id}/materialize` writing real minimal files under
      `data/packages/<id>/` (HLS `index.m3u8` + `seg000000.ts`, DASH `manifest.mpd`, others
      `descriptor.json`)
- [x] S3-compatible push/deploy output configuration validation with configurable `region`
      (default `us-east-1`; `outputs.rs`), pure-std SHA-256/HMAC-SHA256/AWS SigV4 (`sigv4.rs`), and
      `POST /api/outputs/push` uploading via a path-style HTTP `PUT` from a `TcpStream` client to
      `http://endpoint/bucket/key` (AWS4-HMAC-SHA256 signed; `https://` rejected with a clear
      error), recording attempts/results in `AppState::last_push` (`S3PushState`)
- [x] SNMP agent configuration validation and a configurable clean-room placeholder OID map
      (`snmp.rs`)
- [x] Std-only HTTP/1.1 JSON server, Content-Length body parsing and the control API
      (`http.rs`), including capture sources, programs, schedules, seven-section settings,
      validated output updates, atomic configuration import and the asset library
      (`store.rs`, files under `data/assets/`)
- [x] Embedded Web GUI control room (`ui.rs` + `ui/index.html`, `ui/app.js`, `ui/style.css`,
      `ui/preview-*.html`, `ui/preview.js`, `ui/preview.css`):
      local Sign In gate, SPA shell with Sources / Programs / Encoders / Packages / Channels
      navigation plus Workers / SNMP diagnostics, functional CRUD screens for sources,
      programs, assets, schedules and channels, nested program editing (renditions, segments,
      materials, trigger conditions, audio tracks, drag/resize preview stage), encoder stream
      presets and validated codec editors, package variants / configuration / materialization /
      per-variant playlists/manifests + master playlist (real per-variant ffmpeg transcoding to the
      variant's configured resolution/bitrate/codec when a source exists), standards-compliant QR
      code preview (`POST /api/qr`, ECC L/M/Q/H, versions 1..=40) with an error-correction selector,
      real caption track upload (WebVTT with regions/settings/voice tags, SRT, SCC with basic
      CEA-608 decoding, inline, cues JSON) with styled timeline preview dialog, optional same-origin
      live HLS video preview and `/live/captions/...` screen, structured recurring schedule events
      using the browser's local timezone offset, standalone HLS and MPEG-DASH preview pages with
      shared manifest parsing (`preview-parse.js`: HLS variants + `EXT-X-MEDIA` alternate renditions;
      DASH BaseURL, SegmentTemplate/Timeline, SegmentList, SegmentBase, multi-Period timelines and
      `ContentProtection` DRM detection) and segment/variant fallback, editable Packages/outputs configuration, seven-tab editable Settings with an
      English / Traditional Chinese (`zh-Hant`) language selector (`localStorage`) including
      dynamic toasts/statuses/tooltips, real configuration import/export, real asset upload and
      real `POST /api/command` Protocol Console
- [x] Restart persistence: full `AppState` (channels incl. state/workers, sources, programs,
      packages incl. variants, encoders incl. streams, schedules incl. recurrence fields + `fired`
      + `next_schedule_id`, settings, outputs incl. `region`, SNMP, OIDs; not asset bytes,
      materialized package files or transient push state) serialized to `./data/ocstream-state.json`
      (override: `OCSTREAM_STATE_PATH`), loaded on startup via `AppState::load_or_new`, saved
      atomically after every successful mutating HTTP route and protocol command with in-memory
      rollback + `500` on save failure
- [x] Schedule executor: `AppState::tick_schedules(now_ms)` starts due `Waiting` channels
      (`fired` for one-off schedules; recurring `daily`/`weekly`/`monthly` schedules honor
      `weekdays` (S M T W T F S), local event-time windows (`time_start`..`time_end`, including
      overnight windows) and weekday/month-end matching evaluated in the schedule's local wall
      clock via persisted `tz_offset_minutes` (east of UTC, default 0 for legacy schedules),
      month-end anchors (`month_day`), `range_start_ms`/`range_end_ms` and `end_ms`, skipping
      non-matching days and missed windows before re-arming; monthly recurrences apply `weekdays`
      as an extra filter on the anchor day so months whose anchor falls on another weekday are
      skipped), runs inside the
      non-blocking 200 ms `serve` loop, and is exposed deterministically as `POST /api/schedules/tick`
- [x] CLI: `version`, `serve <port>`, `serve-ws <port>`, `gen-config <path>`, plus the hidden
      internal `worker --kind program|encode|preview --channel <id> [--id <guid>]` child loop
      (`main.rs`, `worker.rs`)
- [x] Unit, HTTP TCP round-trip, WebSocket, CLI, real-worker-process, package-manifest and
      local-mock-S3-push integration tests

Not in this slice: media capture/encode/preview pipeline logic (worker children run the ready /
heartbeat / stdin-EOF lifecycle loop only), gRPC, a Windows service/MSI installer, TLS/HTTPS
transfer (`https://` endpoints are rejected with a clear error; the built-in push client speaks
plain HTTP/1.1 only), SNMP packet processing, authentication/TLS, and loading a generated
`gen-config` document into `serve`. `serve` and `serve-ws` load the JSON state file and bind
loopback only; uploaded assets are decoded and written to `data/assets/` on disk as separate
files (their bytes are not stored in the state JSON) and materialized package files live under
`data/packages/<id>/` (also not stored in the state JSON). The standalone WebSocket command
listener is started separately with `serve-ws <port>`.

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
| POST | `/api/packages/{id}/materialize` | ignored | 200 | `{"ok":true,"id":1,"package_type":"hls","directory":"data/packages/1","files":[...],"written":[...],"package":{...}}`; packages with variants also write `variants/<vid>/index.m3u8`+`seg000000.ts` (HLS) / `variants/<vid>/manifest.mpd` (DASH) / `variants/<vid>/descriptor.json` (other types) and an HLS `master.m3u8` referencing every variant; a readable `source_file` (variant config first, then package config) runs ffmpeg, otherwise minimal placeholders are written |
| GET | `/api/packages/{id}/materialization` | – | 200 | `{"id","package_type","directory","materialized":bool,"manifest","manifest_file":{...}|null,"files":[{"name","size"}],"stream_url","preview_page","hls_preview","dash_preview","master_url","master_preview","variants":[{"id","name","rendition","materialized","manifest","files","stream_url","preview_page",...}]}` (file names are relative, including `variants/<vid>/…`) |
| GET | `/api/packages/{id}/preview` | – | 200 | materialization fields plus `"package":{...}` (top-level/master/variant URLs point at `/preview/hls.html?stream=…` / `/preview/dash.html?stream=…` and `/packages/{id}/…`) |
| GET | `/api/packages/{id}/variants` | – | 200 | `{"package_id":1,"variants":[{"id","name","rendition","video_stream","audio_stream","config"}]}` |
| POST | `/api/packages/{id}/variants` | `{"name":"1080p","rendition"?:"1080p","video_stream"?:"video-0","audio_stream"?:"audio-0","config"?:{}}` | 201 | `{"ok":true,"variant":{...},"package":{...}}` |
| PUT | `/api/packages/{id}/variants/{vid}` | partial variant fields | 200 | `{"ok":true,"variant":{...},"package":{...}}` |
| DELETE | `/api/packages/{id}/variants/{vid}` | – | 200 | `{"ok":true,"id":vid,"removed":{...},"package":{...}}` |
| POST | `/api/packages/{id}/variants/{vid}/copy` | – | 201 | `{"ok":true,"variant":{...},"package":{...}}` |
| POST | `/api/channels/{id}/preview` | ignored | 200 | `{"ok":true,"channel_id":1,"preview":{"channel_id","machine_id":"local","captioning":bool,"video_stream","audio_stream","program","source","path":"/live/captions/local/1","hash":"#/live/captions/local/1","cue_source":"channel\|generated\|none","cue_count":N,"captions":[{"start_ms","end_ms","text","settings","region","speaker"}],"preview_available":bool,"preview_url":null\|"/channels/1/live/index.m3u8","preview_message":"..."}}` (read-only; stored `caption_cues` win, captioning-enabled channels without cues fall back to generated samples; `preview_url` is present when the channel media-pipeline output directory contains `index.m3u8`) |
| GET | `/api/channels/{id}/captions` | - | 200 | `{"ok":true,"channel_id":1,"captioning":bool,"count":N,"cues":[{"start_ms","end_ms","text","settings","region","speaker"}]}` |
| PUT/POST | `/api/channels/{id}/captions` | `{"content":"WEBVTT... / SRT / Scenarist_SCC... / inline lines / cues JSON","format"?:"vtt\|srt\|scc\|inline\|cues"}` or `{"cues":[...]}` | 200 | `{"ok":true,"channel_id":1,"count":N,"cues":[...],"channel":{...}}` (WebVTT cue settings/regions/voice tags preserved as `settings`/`region`/`speaker`; SCC basic CEA-608 text decoded; invalid or empty caption input is `400`; at most 500 cues, 500 chars per cue) |
| DELETE | `/api/channels/{id}/captions` | – | 200 | `{"ok":true,"channel_id":1,"count":0,"cues":[],"channel":{...}}` |
| POST | `/api/qr` | `{"text":"http://.../preview/hls.html?stream=...","ecc"?:"L\|M\|Q\|H"}` (up to 2953 bytes at ECC L / version 40) | 200 | `{"ok":true,"payload","ecc":"L..H","version":1..=40,"size":17+4*version,"mask":0..=7,"utf8_eci":bool,"encoding":"iso-8859-1"\|"utf-8","modules":["0101...",...],"svg":"<svg ...>"}` - standards-compliant QR Code (byte mode, all ECC levels L/M/Q/H, versions 1..=40, Reed-Solomon + masking, UTF-8 ECI assignment 26 for non-ASCII payloads); never mutates state |
| DELETE | `/api/programs/{id}` | – | 200 | `{"ok":true,"id":1,"removed":{...}}` |
| GET | `/api/assets` | – | 200 | `{"assets":[{"name":"...","size":N}]}` |
| POST | `/api/assets` | `{"name":"logo.png","content_base64":"..."}` | 201 | `{"ok":true,"asset":{"name":"logo.png","size":N}}` |
| DELETE | `/api/assets/{name}` | – | 200 | `{"ok":true,"name":"logo.png"}` |
| GET | `/api/schedules` | - | 200 | `{"schedules":[{"id","channel_id","start_ms","end_ms","note","fired","recurrence","weekdays","month_day","tz_offset_minutes","range_start_ms","range_end_ms","time_start","time_end","title"}]}` |
| POST | `/api/schedules` | `{"channel_id":1,"start_ms":1700000000000,"note":"...", "recurrence"?:"once\|daily\|weekly\|monthly", "weekdays"?:[1,3,5], "month_day"?:1..31, "tz_offset_minutes"?:-840..840, "end_ms"?:..., "range_start_ms"?:..., "range_end_ms"?:..., "time_start"?:"09:00", "time_end"?:"10:00", "title"?:"..."}` | 201 | `{"ok":true,"id":1,"schedule":{...}}` (new schedule has `"fired":false`, `"recurrence":"once"` by default, `tz_offset_minutes` defaults to `0` (UTC); monthly schedules anchor `month_day` from the local date of `start_ms`; `end_ms <= start_ms`, `range_end_ms < range_start_ms` or out-of-range timezone offset is `400`) |
| POST | `/api/schedules/{id}` | partial event fields (same keys as create plus `fired`) | 200 | `{"ok":true,"id":1,"schedule":{...}}` (existing `PUT /api/schedules/{id}` remains `405`) |
| POST | `/api/schedules/tick` | optional `{"now_ms":1700000000000}` (empty body/`null`/omitted = current epoch ms) | 200 | `{"ok":true,"now_ms":N,"started":[channel ids]}` (one-off schedules set `fired`; recurring schedules run only on matching recurrence days/weekdays/wall-clock windows in `tz_offset_minutes`, apply `weekdays` as an extra anchor-day filter for monthly recurrence, skip missed event-time and overnight windows, skip forward to `range_start_ms`, and advance `start_ms` to the next occurrence until `end_ms`/`range_end_ms` is exceeded) |
| DELETE | `/api/schedules/{id}` | – | 200 | `{"ok":true,"id":1,"removed":{...}}` |
| GET | `/api/settings` | – | 200 | `{"settings":{...seven tab objects...}}` |
| POST | `/api/settings` | partial (or `{"settings":{...}}`) settings patch | 200 | `{"ok":true,"settings":{...}}` |
| GET | `/api/outputs/config` | – | 200 | `{"outputs":{"endpoint":...,"bucket":...,"access_key":...,"secret_key":...,"mode":"push","region":"us-east-1"}}` |
| PUT/POST | `/api/outputs/config` | outputs object (or `{"outputs":{...}}`); `region` optional, defaults to `us-east-1`, and a region-less update keeps the current region | 200 | `{"ok":true,"outputs":{...}}` |
| POST | `/api/outputs/push` | `{"file_name":"index.m3u8","content_base64":"..."}` or `{"file_name":"seg.ts","path":"/path/to/seg.ts"}`, optional `"object":"key"` / `"s3_path":"prefix"` | 200 | `{"ok":true,"file_name":"...","push":{S3PushState},"result":{"status":200,"region":"us-east-1","key":"...","url":"http://host/bucket/key","etag":...,"bytes_sent":N,"payload_sha256":"...","amz_date":"...","authorization":"AWS4-HMAC-SHA256 ..."}}` |
| POST | `/api/config/import` | `{"outputs"?,"settings"?,"sources"?,"programs"?,"schedules"?}` | 200 | `{"ok":true,"applied":[...],"counts":{...}}` |
| POST | `/api/command` | command envelope JSON | 200 | protocol reply envelope (see below) |
| GET | `/api/snmp` | – | 200 | `{"snmp":{...},"snmp_oids":{...},"valid":true,"error":null}` |
| GET | `/` | – | 200 | Web GUI document (`text/html; charset=utf-8`), `index.html` |
| GET | `/ui/app.js` | – | 200 | Web GUI script (`text/javascript; charset=utf-8`), `app.js` |
| GET | `/ui/style.css` | – | 200 | Web GUI stylesheet (`text/css; charset=utf-8`), `style.css` |
| GET | `/preview/hls.html` | optional `?stream=/packages/<id>/index.m3u8` | 200 | Standalone HLS preview page (`text/html`), same-origin `preview.js`/`preview.css` only |
| GET | `/preview/dash.html` | optional `?stream=/packages/<id>/manifest.mpd` | 200 | Standalone MPEG-DASH preview page (`text/html`) |
| GET | `/ui/preview-parse.js`, `/ui/preview.js`, `/ui/preview.css` | - | 200 | Shared standalone-preview HLS/DASH manifest parser (`OCPreviewParse`: HLS `EXT-X-MEDIA` alternate renditions, DASH BaseURL/SegmentTemplate/Timeline/SegmentList/SegmentBase/multi-Period/DRM) / page script / stylesheet |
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
/api/packages/{id}/materialize` writes real minimal files below `<PACKAGE_DIR>/<id>/` where
`PACKAGE_DIR` defaults to `./data/packages` (override: `OCSTREAM_PACKAGE_DIR`): `hls` writes
`index.m3u8` (`#EXTM3U` / `#EXT-X-VERSION:3` / `#EXT-X-TARGETDURATION:2` / `#EXTINF:2.0,` +
`seg000000.ts` / `#EXT-X-ENDLIST`) and a 188-byte placeholder `seg000000.ts` (first byte `0x47`);
`dash` writes a minimal valid static `manifest.mpd` XML; every other type writes
`descriptor.json`. `POST /api/outputs/push` performs one SigV4-signed path-style HTTP `PUT` of
one object (source `content_base64` or local file `path`, exactly one) to
`endpoint/bucket/key`, where `key` is `object` when given or `s3_path + "/" + file_name`
otherwise; it returns the `S3PushState` snapshot (`uploaded`, `attempts`, `failed`,
`manifestComplete`, ...) and the upload result, and stores that state in `AppState::last_push`.
HTTP failures map to `502` (transport/protocol/non-2xx target response), invalid inputs and
`https://` endpoints to `400`. Schedule objects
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
| 400 | Malformed JSON/body, missing or mistyped fields, blank required fields, unknown source kind, invalid channel/source/program/package/schedule id, unknown `package_type`, invalid settings or outputs config (including `region`), invalid base64, invalid push source/object key, `https://` push endpoint (unsupported: clear error), malformed `Content-Length`, incomplete/non-UTF-8 body |
| 404 | Unknown route or action, or channel/source/program/package/schedule/asset id or name does not exist |
| 405 | Known route called with the wrong method |
| 409 | Illegal channel state transition (for example starting a `Recording` channel) |
| 413 | Declared body exceeds 8 MiB, request headers exceed 64 KiB, a decoded asset exceeds 5 MiB, or a `path` push source exceeds 64 MiB |
| 500 | Storage/runtime failure such as an asset write error, a package materialization write error, a worker child spawn failure, or a state-file save failure (`{"error":"state save failed: ..."}`; the in-memory mutation is rolled back) |
| 502 | Push target transport/protocol failure or non-2xx response from the S3-compatible endpoint (`{"ok":false,"error":"...","push":{...}}`) |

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
  `month_day`, `tz_offset_minutes`, `end_ms`, `range_start_ms`, `range_end_ms`, `time_start`, `time_end`, `title`),
  `next_schedule_id`, `settings`, `outputs` (including `region`), `snmp` and `oids`. Asset bytes,
  materialized package files and the last push state are not included. A state document written
  before `packages`/`encoders`/`region`/variant/schedule-event fields existed still loads: missing
  `packages` or `encoders` is an empty store, missing `variants` is `[]`, missing event fields
  default to a one-off activation (`recurrence: "once"`, `weekdays: []`, null `month_day` and
  bounds/title; monthly schedules derive `month_day` from the local date of `start_ms`, and
  missing `tz_offset_minutes` defaults to `0` for legacy UTC schedules), missing channel
  `caption_cues` is `[]`, and missing `outputs.region` defaults to `us-east-1`.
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
- `GET /api/qr` never mutates state. Packages with variants produce a `master.m3u8` carrying the computed `BANDWIDTH`/`CODECS` attributes for each variant; per-variant materialization transcodes via ffmpeg to the variant's configured `width`/`height`, `video_bitrate_kbps` (or `bandwidth_bps`) and `video_codec` (`h264`/`hevc`/`av1`, `copy:true`/`transcode:false` opts out to remux) using `-vf scale`, `-b:v`, `-c:v` and AAC audio, falling back to placeholder files only when no readable source exists.
- **Schedule executor:** recurring occurrences are computed in the schedule's local wall clock
  (`start_ms + tz_offset_minutes`); `weekdays` filters daily/weekly recurrences and, for monthly
  recurrences, additionally requires the anchor day (`month_day`, clamped to month end) to fall on
  one of the listed local weekdays, skipping months that do not match. Event-time windows are
  inclusive at `time_start` and exclusive past `time_end`; an end at or before the start wraps past
  local midnight (for example 22:00-02:00). Legacy schedules without `tz_offset_minutes` remain UTC.
- The standalone preview pages load `/ui/preview-parse.js` (same-origin) for manifest parsing:
  HLS variants and `#EXT-X-MEDIA` alternate renditions, media segments/encryption/playlist type;
  DASH `BaseURL` chains, `SegmentTemplate` (duration + `SegmentTimeline`), `SegmentList`,
  `SegmentBase`/`Initialization` ranges, multi-`Period` timelines and generic
  `ContentProtection` DRM detection displayed in the details panel, with raw manifest and fallback
  messages when native playback is unavailable.
- `GET /api/channels/{id}/preview` reports `preview_available`/`preview_url` (`/channels/{id}/live/index.m3u8`)
  when the channel's output directory has a live `index.m3u8`; the captioning dialog and screen bind
  that same-origin playlist to their video element and show a clear note when the browser cannot
  play HLS natively. WebVTT cue settings/regions/voice tags position and style the preview overlay.
- **`POST /api/schedules/tick`:** deterministic trigger for tests and GUI refresh. Body is optional:
  `{"now_ms": <non-negative integer>}` (numeric strings accepted; `null`/omitted/empty body use the
  current epoch milliseconds). Returns `{"ok":true,"now_ms":N,"started":[...channel ids...]}`.
  Invalid JSON or `now_ms` returns 400; `GET` returns 405.

Server limits and safety: `std` only, single-threaded sequential connections, 64 KiB header cap,
8 MiB request body cap (needed for base64 asset envelopes; decoded assets are capped at 5 MiB),
`Content-Length` only (`Transfer-Encoding` is rejected), 10 s read/write timeouts on accepted
sockets, loopback-only bind in the CLI. The only outbound network I/O is the explicit
`POST /api/outputs/push` route: one plain-HTTP/1.1 `PUT` from a `TcpStream` client with 10 s
connect/read/write timeouts to the configured `http://` endpoint (TLS is not implemented, so
`https://` endpoints fail fast with a clear error). Asset writes are restricted to safe names
under `data/assets/`; package materialization writes only below `data/packages/<numeric id>/`
(or `OCSTREAM_PACKAGE_DIR/<id>/`); `data/` is git-ignored.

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

- **Sign In** (`#/signin`): client-side gate with `Username`, `Password`, `Remember Me` and `Sign In`.
  Only `admin` with any non-empty password is accepted; the local session is stored in
  `sessionStorage` (`ocstream.demo.session`) and mirrored to `localStorage`
  (`ocstream.demo.session.persist`, 8-hour expiry, cleared on Log Out) so opening the
  `/live/captions/...` route in a new tab stays signed in and resumes the caption screen without
  another login; `Remember Me` keeps only the username for the tab/remembered account. Signed-out
  visits to any `#/live/*` route redirect to `#/signin`, keeping the intended route and resuming
  it after sign-in.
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
  Title, Schedule (Once/Daily/Weekly/Monthly), Weekdays (S M T W T F S), Event Time and Range fields
  are sent as structured fields to `POST /api/schedules` / `POST /api/schedules/{id}`; invalid
  ranges and end-before-start show `Invalid range.` and nothing is saved. Each row shows the
  recurrence, weekday list, event-time window, range and end bound.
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
  variant/package files, and a standards-compliant QR code drawn from `POST /api/qr`).
- **Channel Captioning Preview**: preview URL (absolute `/live/captions/local/<channel>`), `Copy to
  clipboard.`, `Open in new window.`, **Caption Track** import (`Import WebVTT / SRT file` or paste
  WebVTT / SRT / inline lines / cues JSON, format selector with auto-detect, `Save Captions` →
  `PUT /api/channels/{id}/captions`, `Clear Captions` → `DELETE`), `StartPreview` (calls
  `POST /api/channels/{id}/preview`) showing cue timeline, clickable cue list and caption overlay.
  Stored cues are returned by the preview and drive the in-app captions screen as well.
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
- Both pages share only `/ui/preview.js` and `/ui/preview.css` (same origin, no external player
  libraries, fonts or network calls). The `?stream=` value must be a same-origin absolute path
  (no scheme/host, no `..`); anything else is rejected without a request. The script always
  fetches and parses the manifest: HLS master playlists list every variant stream with
  resolution/bandwidth, media playlists list segments/durations, VOD/live state, target duration
  and encryption; DASH MPDs are parsed with `DOMParser` into type, duration, profiles,
  representations and sample segment URLs from `SegmentTemplate` (start number, duration or
  `SegmentTimeline`, `$Number$`/`$Time$`/`$RepresentationID$`/`$Bandwidth$`). When the browser has
  native HLS/DASH playback the manifest is also loaded into the video element; otherwise the page
  shows the parsed details, segment/variant list and raw manifest text with a clear fallback
  message.
- Materialized package files are served read-only at `GET /packages/{id}/<file>` (including
  `master.m3u8` and `variants/<variant id>/<file>`) with proper content types so the preview pages
  and `Preview Package` URLs work without any upload.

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
  only `POST /api/outputs/push` sends a signed HTTP request to the configured `http://` endpoint.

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
  recorded as a failed attempt; `https://` clear error; connection-refused transport error;
  `POST /api/outputs/push` for `content_base64` and `path` sources with independent signature
  recomputation, `S3PushState` recorded in `AppState::last_push`, request validation, 502
  mapping, and configurable/preserved `outputs.region`.

A live browser smoke test (Firefox via the DevTools MCP) was also run against a compiled `ocstream
serve` instance: sign-in, source/program creation, channel dialog create, schedule quick-add and
event save/delete, settings save, outputs save and asset upload/list/delete all completed with no
JavaScript errors.

See [ARCHITECTURE.md](ARCHITECTURE.md) for module boundaries and verification mapping.

## Clean-room and license

This is an independent clean-room reimplementation. It contains no third-party code, binaries,
images, fonts, presets, or documentation. Third-party product names, if any appear in nominative
contexts outside this repository, are used only for identification. Licensed under Apache-2.0;
see [LICENSE](LICENSE).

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
  `GET /api/auth` needs header `token: <user GUID>` for a user with `ApiAccess`; otherwise HTTP 401
  with the exact plain-text body `Unauthorized. To get authorization, see <host>:18000/Help`.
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
