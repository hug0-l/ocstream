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
- [x] Embedded Web GUI dashboard (`ui.rs` + `ui/index.html`, `ui/app.js`, `ui/style.css`):
      channels, workers, outputs, SNMP and a client-side command protocol console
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

`ocstream serve <port>` embeds a self-contained control-room dashboard at `http://127.0.0.1:<port>/`.
The three assets live under `ui/` and are compiled into the binary with `include_str!` by
`src/ui.rs`, so no files are read from disk at runtime and no external network requests are made
(handwritten CSS, system fonts, an inline SVG logo and vanilla JS `fetch` against same-origin
`/api/*` only).

| Panel | Source | Behaviour |
|---|---|---|
| Header | `GET /health`, `GET /api/version`, `GET /api/workers` | Product + service name, own version, live worker count (`active / total`), ON AIR tally while any worker runs, connection state, manual Refresh |
| Channels | `GET /api/channels`, `POST /api/channels`, `POST /api/channels/{id}/{start\|stop\|complete}` | Table of id, name, source, state badge and Program/Encode/Preview worker chips (on/off); New channel form (name + source); Start/Stop/Complete buttons enabled only for the legal next action |
| Workers | `GET /api/workers` | Active / idle / total counts plus grouped rows per channel with per-worker running state |
| Outputs | `GET /api/outputs/config` | Mode, bucket, endpoint, access key and hidden secret state, with local validation status text (mirrors `outputs.rs` rules; no network probe) |
| SNMP | `GET /api/snmp` | Agent enabled state, community, trap destination, enterprise base, OID object count and validation status; shows "route absent" if a server answers 404 |
| Command protocol console | client-side only | Command + JSON data + identifier inputs; shows the request `{command,data,identifier}` and reply `{command,identifier,data}` envelopes. It never opens a socket: replies are simulated locally from the latest `/api/channels` snapshot using the `protocol.rs` command rules, and mutating commands (`AddChannel`, `RemoveChannel`, `RequestChannelPreview`) are labelled as not applied to the server |

The dashboard polls its data routes every 1.5 s (paused while the tab is hidden) and skips DOM
re-rendering when a response is unchanged, so form input and console output are not disturbed.
All dynamic values are inserted as text nodes (no `innerHTML`), failed requests leave the other
panels usable with panel-level errors, and mutating actions report success or the server's
`{"error": ...}` message as a toast. Layout is responsive: two columns on wide screens, a single
column below 1080 px, stacked forms below 760 px, and a horizontally scrollable channel table
without page-level overflow on phone widths.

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
- `GET /api/snmp` route tests for the default valid configuration and for an invalid state, and
  embedded-asset tests proving the UI references no external URLs, fonts, CDNs or `WebSocket`
  (vanilla same-origin `fetch` only);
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
