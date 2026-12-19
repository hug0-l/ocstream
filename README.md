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
- [x] Std-only HTTP/1.1 JSON server, Content-Length body parsing and the initial control API
      (`http.rs`)
- [x] Embedded Web GUI control room (`ui.rs` + `ui/index.html`, `ui/app.js`, `ui/style.css`):
      local demo Sign In gate, SPA shell with Sources / Programs / Encoders / Packages / Channels
      navigation plus Workers / SNMP diagnostics, aligned dialogs (Configure Channel, Schedule
      Channel Activation, Configure Channel Event, 7-tab Settings, About, Change Password), live
      channels/workers/outputs/SNMP panels and a client-side Command Protocol Console drawer
- [x] CLI: `version`, `serve <port>`, `gen-config <path>` (`main.rs`)
- [x] Unit, HTTP TCP round-trip and CLI integration tests

Not in this slice: real media capture/encode/preview processes, gRPC, a WebSocket server, a
Windows service/MSI installer, persistence storage, S3 network transfer, SNMP packet processing,
authentication/TLS, and loading a generated config into `serve`. `serve` currently starts with
built-in defaults and bind loopback only.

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
| POST | `/api/channels` | `{"name":"Studio A","source":"sdi://1"}` | 201 | `{"ok":true,"id":1,"channel":{...}}` |
| POST | `/api/channels/{id}/start` | ignored (empty or `Content-Length: 0`) | 200 | `{"ok":true,"state":"Recording","channel":{...}}` |
| POST | `/api/channels/{id}/stop` | ignored | 200 | `{"ok":true,"state":"Pending","channel":{...}}` |
| POST | `/api/channels/{id}/complete` | ignored | 200 | `{"ok":true,"state":"Complete","channel":{...}}` |
| GET | `/api/workers` | – | 200 | `{"workers":[...],"active":N,"total":M}` |
| GET | `/api/outputs/config` | – | 200 | `{"outputs":{"endpoint":...,"bucket":...,"access_key":...,"secret_key":...,"mode":"push"}}` |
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

A channel object is:

```json
{
  "id": 1,
  "name": "Studio A",
  "source": "sdi://1",
  "state": "Waiting",
  "workers": { "program": false, "encode": false, "preview": false }
}
```

`GET /api/workers` returns three rows per channel (`program`, `encode`, `preview`), each shaped as
`{"channel_id":1,"channel_name":"Studio A","kind":"program","running":false}`. `active` counts
running workers and `total` counts rows.

Error responses use `{"error":"..."}`:

| Status | Meaning |
|---|---|
| 400 | Malformed JSON/body, missing or mistyped `name`/`source`, blank name/source, invalid channel id, malformed `Content-Length`, incomplete/non-UTF-8 body |
| 404 | Unknown route or action, or channel id does not exist |
| 405 | Known route called with the wrong method |
| 409 | Illegal channel state transition (for example starting a `Recording` channel) |
| 413 | Declared body exceeds 1 MiB or request headers exceed 64 KiB |
| 500 | Defensive only: channel disappeared after a successful transition |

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
1 MiB body cap, `Content-Length` only (`Transfer-Encoding` is rejected), 10 s read/write timeouts
on accepted sockets, loopback-only bind in the CLI, no outbound network calls.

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

- **Sign In** (`#/signin`): client-side demo gate with `Username`, `Password`, `Remember Me` and
  `Sign In`. Only `admin` with any non-empty password is accepted; the demo session lives in
  `sessionStorage` (`ocstream.demo.session`) and `Remember Me` keeps only the username for the tab.
  The card states that this is a local demo sign-in and that the REST API and the unattached
  WebSocket transport are unauthenticated in this build. Signed-out visits to any `#/live/*` route
  redirect to `#/signin`.
- **Top bar**: own SVG logo, product/service/version, ON AIR tally, live worker badge
  (`active / total`), connection pill, account menu (`Change Password` demo dialog with Username,
  Old Password, New Password and Change; `Log Out`) and overflow menu (`Export Configuration`,
  `Import Configuration`, `Upload Assets` (disabled), `Settings`, `Download System Logs`, `About`).
- **Left navigation**: the five original destinations in workflow order — `Sources`, `Programs`,
  `Encoders`, `Packages`, `Channels` — followed by a `Diagnostics` group: `Workers`, `SNMP` and
  `Protocol Console` (opens the command protocol drawer). Hash routes are `#/live/sources`,
  `#/live/programs`, `#/live/encoders`, `#/live/packages`, `#/live/channels`, `#/live/workers` and
  `#/live/snmp`; signed-in users landing on `/` go to `#/live/sources`.

### Screens

| Screen | Backend | Behaviour |
|---|---|---|
| Sources | none (planned) | Own-styled "Planned · not available in this build" split pane with disabled documented panels and fields: source list, `Configure Source` (`Name`, `Description`, source type), `Preview`, `Source Statistics`, `Audio Tracks`, `Text Tracks` and disabled add/duplicate/edit/remove actions |
| Programs | none (planned) | Planned split pane: program list (`Standard` / `Custom`), Program → Rendition → Segment → Material tree, `Configure Program` (`Name`), segment preview with resource browser placeholder, `Materials` and `Trigger Conditions` (`Start`, `End`) shown disabled |
| Encoders | `/api/workers` (live) + Streams (planned) | Left encoder list is a placeholder; the main pane shows live worker counts (Active / Idle / Slots) and grouped per-channel rows, followed by a disabled `Streams` panel (`Add a new stream.`, `Custom Stream`, `All Presets`) |
| Packages | `/api/outputs/config` (live, read-only) + local edit/validate form | Left package list shows the configured output; the main pane shows Mode/Bucket/Endpoint/Access key/Secret key (hidden), validation status, an edit form (mode, bucket, endpoint, access key, blank secret meaning "keep stored secret") with `Validate`, `Save (demo)` and `Reset`, plus `S3 Push state hints` from `s3push.rs` (prefix key join `s3Path + fileName`, retries up to `max_attempts`, manifest completion via `#EXT-X-ENDLIST` / `</MPD>`). No PUT route exists: Save only validates locally and never displays the stored secret |
| Channels | `/api/channels`, `POST /api/channels`, `POST /api/channels/{id}/{start\|stop\|complete}` (live) | Left machine/channel list with state badge and Program/Encode/Preview chips; detail pane with state badge, worker chips, Start/Stop/Complete (enabled only for the legal next action), `Configure Channel` (read-only view of the selected channel) and `Schedule Channel Activation`; `Program` tab placeholder and `Packages` tab with the live output package read-only |
| Workers | `/api/workers` (live) | Diagnostics copy of the worker counts and grouped per-channel rows |
| SNMP | `/api/snmp` (live) | Agent, community, trap destination, enterprise base, OID count and validation status; if a server answers 404 the panel shows "route absent" |
| Protocol Console | client-side only | Slide-in diagnostics drawer with command/data/identifier inputs and request/reply envelope frames. It never opens a socket; replies are simulated from the latest `/api/channels` snapshot using `protocol.rs` rules and mutating commands are labelled as not applied |

### Dialogs and header actions

- **Configure Channel**: `Channel Start`, `Captioning` and `Packages / Outputs` sections. `Name` and
  `Source` are the only enabled fields and are submitted to `POST /api/channels`
  (`{"name","source"}`); `Description`, `Program`, `Video Stream`, `Audio Stream`, `Package` and
  `Outputs` are disabled placeholders. Footer: `Cancel`, `Save` (creates the channel), `Close`.
- **Schedule Channel Activation**: locally navigable month calendar grid (7 weekday headers and 42
  day cells, today highlighted) beside a `Scheduled Streams` list placeholder with add/copy/edit/
  delete buttons; `+` opens the smaller `Configure Channel Event` placeholder dialog (`Start`,
  `End`, `Weekdays` S M T W T F S, `Event Time` start/end, `Range` `Start By`/`End By`, `Title`,
  `Schedule` Once/Daily/Weekly/Monthly) with all inputs and `Save` disabled.
- **Settings**: seven tabs in the documented order — `Network Configuration`, `External Resources`,
  `Notifications`, `Thumbnails`, `Social Media Accounts`, `Audio Descriptions`, `Advanced` — with a
  `Cancel` / `Save` footer (Save closes with a read-only toast). `Network Configuration` shows this
  build's single listener plus an informational reference port map (8083 WebSocket command API,
  18000 REST, 8089 embedded web/HTTP server, 15000 Source REST, 1935 RTMP, 2379/2380 persistence,
  163 SNMP trap, 8084 companion port); none of those reference ports are opened or contacted by this
  build. `Advanced` embeds the live SNMP panel and buttons to open the console drawer or SNMP
  screen. The other tabs are disabled "planned" field maps.
- **Export Configuration** downloads JSON built from `GET /api/channels` and
  `GET /api/outputs/config` (`opencapture-stream-config.json`). **Import Configuration** uses a file
  picker, parses the JSON and, as a demo, pre-fills the Packages editor (retaining secret presence
  only, never the value) with a toast; server state is unchanged because no import endpoint exists.
  **Upload Assets** is disabled. **Download System Logs** downloads a placeholder diagnostic
  snapshot built from `/api/snmp` and `/api/workers`. **About** shows own product/version/service,
  runtime counts, license note and local documents.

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
- Web GUI route tests: `GET /` returns the embedded HTML containing `OpenCapture Stream`,
  `GET /ui/app.js` and `GET /ui/style.css` return the embedded script and stylesheet, query
  strings are ignored, non-GET methods are 405 and unknown asset paths are 404, plus a real
  `TcpListener` round trip asserting content types, `Content-Length`, CSP/security headers and the
  exact embedded bodies;
- `GET /api/snmp` route tests for the default valid configuration and for an invalid state;
- Web GUI alignment tests in `src/ui.rs`: the left navigation keeps the five workspace
  destinations in order (`Sources`, `Programs`, `Encoders`, `Packages`, `Channels`) followed by
  `Workers` / `SNMP` / `Protocol Console`; all seven screen sections exist; the Sign In gate,
  account and system menus, Configure Channel / Schedule Channel Activation / Configure Channel
  Event labels, S3 Push hints, the seven Settings tabs (in order) and the reference port map
  labels appear in `index.html`; `Upload Assets` is disabled; `app.js` implements the
  `sessionStorage` auth gate, hash routes, modal dialogs, export/import/log actions, local
  validation and the console simulation, and every `fetchJson(...)` call targets a same-origin
  relative path;
- embedded-asset tests proving the UI references no external URLs, fonts, CDNs or `WebSocket`
  dialing (vanilla same-origin `fetch` only);
- CLI integration tests for `version`, usage errors and `gen-config` output validation.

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
`SubscribeChannels`, `GetChannel`, `SyncAndGetChannel`, `AddChannel`, `RemoveChannel`,
`DescribeChannel`, `RequestChannelPreview`. Own error shape `data: {"Description": "..."}`.
Transport (WebSocket server) not included yet. The Web GUI's Command protocol console is a
client-side simulation of this envelope built on the latest REST channel snapshot; it does not
open a WebSocket or modify server state.
