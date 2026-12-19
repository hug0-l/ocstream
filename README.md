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
| Spec reference | `cleanroom-spec/50-livestream-3.1.7-spec.md` |
| Version | `ocstream` crate version (`0.1.0`) |

`ocstream version` prints only `OpenCapture Stream <crate version>`; no third-party version or
branding is reported.

## Current scope

This is the initial in-memory product slice:

- [x] Product, service, install, specification and shared persistence-role identity (`identity.rs`)
- [x] Channel state machine, worker spawn/exit model, in-memory channel manager and worker
      snapshot (`channel.rs`)
- [x] S3-compatible push/deploy output configuration validation, with no network or cloud SDK
      (`outputs.rs`)
- [x] SNMP agent configuration validation and a configurable clean-room placeholder OID map
      (`snmp.rs`)
- [x] Std-only HTTP/1.1 JSON server, Content-Length body parsing and the control API
      (`http.rs`), including capture sources, programs, schedules, seven-section settings,
      validated output updates, atomic configuration import and the asset library
      (`store.rs`, files under `data/assets/`)
- [x] Embedded Web GUI control room (`ui.rs` + `ui/index.html`, `ui/app.js`, `ui/style.css`):
      local Sign In gate, SPA shell with Sources / Programs / Encoders / Packages / Channels
      navigation plus Workers / SNMP diagnostics, functional CRUD screens for sources,
      programs, assets, schedules and channels, editable Packages/outputs configuration,
      seven-tab editable Settings, real configuration import/export, real asset upload and
      real `POST /api/command` Protocol Console
- [x] CLI: `version`, `serve <port>`, `serve-ws <port>`, `gen-config <path>` (`main.rs`)
- [x] Unit, HTTP TCP round-trip, WebSocket and CLI integration tests

Not in this slice: real media capture/encode/preview processes, gRPC, a Windows service/MSI
installer, restart persistence, S3 network transfer, SNMP packet processing, authentication/TLS,
and loading a generated config into `serve`. `serve` starts with built-in defaults and bind
loopback only; uploaded assets are decoded and written to `data/assets/` on disk, while all other
stores are in memory and reset on restart. The standalone WebSocket command listener is started
separately with `serve-ws <port>`.

## Build and run

```sh
cargo test -q
cargo test --all-targets
```

CLI:

```sh
ocstream version
ocstream serve 8080
ocstream gen-config ocstream.json
```

With Cargo, use `cargo run -- version`, `cargo run -- serve 8080`, or
`cargo run -- gen-config ocstream.json`.

- `serve <port>` binds `127.0.0.1:<port>` (port `1..=65535`) and serves the JSON API and the Web
  GUI (`http://127.0.0.1:<port>/`) until interrupted.
- `gen-config <path>` writes a pretty-printed JSON document with `product`, `outputs`, `snmp` and
  `snmp_oids` sections. It uses the same defaults as `AppState::new()` and exits with code 74 if
  the file cannot be written.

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
| POST | `/api/channels/{id}/start` | ignored (empty or `Content-Length: 0`) | 200 | `{"ok":true,"state":"Recording","channel":{...}}` |
| POST | `/api/channels/{id}/stop` | ignored | 200 | `{"ok":true,"state":"Pending","channel":{...}}` |
| POST | `/api/channels/{id}/complete` | ignored | 200 | `{"ok":true,"state":"Complete","channel":{...}}` |
| GET | `/api/workers` | – | 200 | `{"workers":[...],"active":N,"total":M}` |
| GET | `/api/sources` | – | 200 | `{"sources":[...]}` |
| POST | `/api/sources` | `{"name":"Cam 1","kind":"SDI","url":"sdi://1","config":{}}` | 201 | `{"ok":true,"id":1,"source":{...}}` |
| PUT | `/api/sources/{id}` | partial source fields | 200 | `{"ok":true,"source":{...}}` |
| DELETE | `/api/sources/{id}` | – | 200 | `{"ok":true,"id":1,"removed":{...}}` |
| GET | `/api/programs` | – | 200 | `{"programs":[...]}` |
| POST | `/api/programs` | `{"name":"News","description":"...","renditions":["1080p"]}` | 201 | `{"ok":true,"id":1,"program":{...}}` |
| PUT | `/api/programs/{id}` | partial program fields | 200 | `{"ok":true,"program":{...}}` |
| DELETE | `/api/programs/{id}` | – | 200 | `{"ok":true,"id":1,"removed":{...}}` |
| GET | `/api/assets` | – | 200 | `{"assets":[{"name":"...","size":N}]}` |
| POST | `/api/assets` | `{"name":"logo.png","content_base64":"..."}` | 201 | `{"ok":true,"asset":{"name":"logo.png","size":N}}` |
| DELETE | `/api/assets/{name}` | – | 200 | `{"ok":true,"name":"logo.png"}` |
| GET | `/api/schedules` | – | 200 | `{"schedules":[{"id","channel_id","start_ms","note"}]}` |
| POST | `/api/schedules` | `{"channel_id":1,"start_ms":1700000000000,"note":"..."}` | 201 | `{"ok":true,"id":1,"schedule":{...}}` |
| DELETE | `/api/schedules/{id}` | – | 200 | `{"ok":true,"id":1,"removed":{...}}` |
| GET | `/api/settings` | – | 200 | `{"settings":{...seven tab objects...}}` |
| POST | `/api/settings` | partial (or `{"settings":{...}}`) settings patch | 200 | `{"ok":true,"settings":{...}}` |
| GET | `/api/outputs/config` | – | 200 | `{"outputs":{"endpoint":...,"bucket":...,"access_key":...,"secret_key":...,"mode":"push"}}` |
| PUT/POST | `/api/outputs/config` | outputs object (or `{"outputs":{...}}`) | 200 | `{"ok":true,"outputs":{...}}` |
| POST | `/api/config/import` | `{"outputs"?,"settings"?,"sources"?,"programs"?,"schedules"?}` | 200 | `{"ok":true,"applied":[...],"counts":{...}}` |
| POST | `/api/command` | command envelope JSON | 200 | protocol reply envelope (see below) |
| GET | `/api/snmp` | – | 200 | `{"snmp":{...},"snmp_oids":{...},"valid":true,"error":null}` |
| GET | `/` | – | 200 | Web GUI document (`text/html; charset=utf-8`), `index.html` |
| GET | `/ui/app.js` | – | 200 | Web GUI script (`text/javascript; charset=utf-8`), `app.js` |
| GET | `/ui/style.css` | – | 200 | Web GUI stylesheet (`text/css; charset=utf-8`), `style.css` |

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
`{"id","name","description","renditions"}` where `renditions` is a JSON array. Schedule objects
are `{"id","channel_id","start_ms","note"}`; `start_ms` is epoch milliseconds and `channel_id`
must refer to an existing channel. Settings expose seven objects (`network`,
`external_resources`, `notifications`, `thumbnails`, `social_accounts`, `audio_descriptions`,
`advanced`) with defaults; `POST /api/settings` merges fields one level deep per section and
validates the merged document. `PUT/POST /api/outputs/config` validates through `outputs.rs`
before replacing `AppState.outputs`. `POST /api/config/import` validates every supplied section
first and applies them atomically (replace semantics for sources, programs and schedules; partial
merge for settings; replacement for outputs); missing `channel_id` references in imported
schedules are rejected. Assets are standard base64 decoded with a std implementation, limited to
5 MiB decoded, validated to safe file names and written under `data/assets/`.

`GET /api/workers` returns three rows per channel (`program`, `encode`, `preview`), each shaped as
`{"channel_id":1,"channel_name":"Studio A","kind":"program","running":false}`. `active` counts
running workers and `total` counts rows.

Error responses use `{"error":"..."}`:

| Status | Meaning |
|---|---|
| 400 | Malformed JSON/body, missing or mistyped fields, blank required fields, unknown source kind, invalid channel/source/program/schedule id, invalid settings or outputs config, invalid base64, malformed `Content-Length`, incomplete/non-UTF-8 body |
| 404 | Unknown route or action, or channel/source/program/schedule/asset id or name does not exist |
| 405 | Known route called with the wrong method |
| 409 | Illegal channel state transition (for example starting a `Recording` channel) |
| 413 | Declared body exceeds 8 MiB, request headers exceed 64 KiB, or a decoded asset exceeds 5 MiB |
| 500 | Storage/runtime failure such as an asset write error |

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

Server limits and safety: `std` only, single-threaded sequential connections, 64 KiB header cap,
8 MiB request body cap (needed for base64 asset envelopes; decoded assets are capped at 5 MiB),
`Content-Length` only (`Transfer-Encoding` is rejected), 10 s read/write timeouts on accepted
sockets, loopback-only bind in the CLI, no outbound network calls. Asset writes are restricted to
safe names under `data/assets/`; `data/` is git-ignored.

## Web GUI

`ocstream serve <port>` embeds a self-contained control room at `http://127.0.0.1:<port>/`. The three
assets live under `ui/` and are compiled into the binary with `include_str!` by `src/ui.rs`, so no
files are read from disk at runtime and no external network requests are made (handwritten CSS,
system fonts, inline SVG logo and icons, vanilla JS `fetch` against same-origin `/api/*` only). The
layout and navigation follow the reference Live Stream SPA structure recorded in
`cleanroom-spec/evidence/livestream-ui-screens.md`, using own branding, visuals and generic
screen/panel/field labels only; no third-party templates, styles, fonts, images, logos or long text
are copied.

### Auth gate and shell

- **Sign In** (`#/signin`): client-side gate with `Username`, `Password`, `Remember Me` and `Sign In`.
  Only `admin` with any non-empty password is accepted; the local session lives in `sessionStorage`
  (`ocstream.demo.session`) and `Remember Me` keeps only the username for the tab. Signed-out visits
  to any `#/live/*` route redirect to `#/signin`.
- **Top bar**: own SVG logo, product/service/version, ON AIR tally, live worker badge
  (`active / total`), connection pill, account menu (`Change Password`, `Log Out`) and overflow menu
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
| Programs | `/api/programs` (GET/POST/PUT/DELETE) + `/api/assets` | Real CRUD: program list, `Configure Program` form (Name, Description, Renditions), program structure tree, `Remove Program`, and a `Materials` panel listing uploaded assets with `Browse` opening the asset dialog |
| Encoders | `/api/workers`, `/api/channels` | Live worker counts and grouped rows plus the `Streams` section: the encoder list and streams table mirror live channels/streams (source, program, state) with `Add a new stream.`, `Custom Stream`, `Open` and `Configure` actions and an encoder detail pane |
| Packages | `/api/outputs/config` (GET/PUT) | Live Mode/Bucket/Endpoint/Access key/Secret key (hidden), validation status, editable form with `Validate`, `Save` and `Reset`, and `Preview Package` showing the resolved target; Save sends `PUT /api/outputs/config` and reports server validation errors |
| Channels | `/api/channels`, `POST /api/channels`, `PUT /api/channels/{id}`, `POST /api/channels/{id}/{start\|stop\|complete}` | Machine/channel list, detail pane with state badge, worker chips, lifecycle actions enabled only for the legal next action, `Configure Channel` (create and edit all metadata fields), `Schedule Channel Activation`, live `Program` tab (description, program, video/audio streams, captioning, package, outputs) and `Packages` tab with configured output and `Preview Package` |
| Workers | `/api/workers` | Diagnostics copy of the worker counts and grouped per-channel rows |
| SNMP | `/api/snmp` | Agent, community, trap destination, enterprise base, OID count and validation status; if a server answers 404 the panel shows "route absent" |
| Protocol Console | `POST /api/command` | Slide-in diagnostics drawer that sends the request envelope to the server's protocol handler over same-origin HTTP and shows the real reply frame and error envelopes; the standalone WebSocket listener is available via `ocstream serve-ws <port>` |

### Dialogs and header actions

- **Configure Channel**: `Channel Start` (Name, Source, Description, Program, Video Stream,
  Audio Stream), `Captioning` (enable checkbox) and `Packages / Outputs` (Package, Outputs) are all
  enabled and functional. Create posts `POST /api/channels`; editing loads the selected channel and
  saves with `PUT /api/channels/{id}`; Program options are populated from `/api/programs`.
- **Schedule Channel Activation**: month calendar with clickable day buttons, selected-day note and
  schedule markers, quick add form (channel, date, time, note) and a live `Scheduled Streams` list
  loaded from `GET /api/schedules` with per-item `Delete`. `+` opens **Configure Channel Event**,
  where channel, Start/End, Title, Schedule (Once/Daily/Weekly/Monthly), Weekdays, Event Time and
  Range fields are enabled; Save validates ranges (`Invalid range.` on bad ranges) and stores the
  event as a schedule via `POST /api/schedules` with the event type/repeat/title encoded in `note`.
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
| `start` | `Waiting` | `Waiting -> Queued -> Recording` | Spawns `program`, `encode`, `preview` |
| `stop` | `Recording` | `Recording -> Pending` | `program` and `preview` exit; `encode` stays alive to drain the pending output |
| `complete` | `Pending` | `Pending -> Complete` | `encode` exits; all worker flags cleared |
| `fail` | any non-terminal | `* -> Failed` | All workers exit |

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
    "mode": "push"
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
- The default endpoint is localhost and the default secret is a placeholder. Replace both before
  using any real S3-compatible service.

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
- Web GUI alignment tests in `src/ui.rs`: the left navigation keeps the five workspace
  destinations in order (`Sources`, `Programs`, `Encoders`, `Packages`, `Channels`) followed by
  `Workers` / `SNMP` / `Protocol Console`; all seven screen sections exist; the Sign In gate,
  account and system menus, screen/dialog labels, S3 Push hints, the seven Settings tabs (in
  order) and the reference port map labels appear in `index.html`; no statically disabled
  placeholder controls, no `Planned`/`not available in this build`/`Save (demo)` copy, and
  functional form/control IDs exist for sources, programs, assets, schedules, settings, channel
  metadata, outputs save/preview and encoder streams; `app.js` implements the `sessionStorage`
  auth gate, hash routes, modal dialogs, real CRUD handlers, export/import/log actions, validation,
  the `POST /api/command` console and same-origin-only `fetchJson(...)` calls;
- embedded-asset tests proving the UI references no external URLs, fonts, CDNs or `WebSocket`
  dialing (vanilla same-origin `fetch` only);
- CLI integration tests for `version`, usage errors and `gen-config` output validation.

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
`GetSchedules`, `AddSchedule`, `RemoveSchedule`. Own error shape `data: {"Description": "..."}`.
The same handler is served over HTTP by `POST /api/command` and over the standalone WebSocket
listener (`ocstream serve-ws <port>`, `src/ws.rs`). The Web GUI's Command Protocol Console sends
real envelopes to `POST /api/command` and shows the returned reply frame; it does not open a
WebSocket from the browser.
