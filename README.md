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
- [x] CLI: `version`, `serve <port>`, `gen-config <path>` (`main.rs`)
- [x] Unit, HTTP TCP round-trip and CLI integration tests

Not in this slice: real media capture/encode/preview processes, gRPC, a Windows service/MSI
installer, persistence storage, S3 network transfer, SNMP packet processing, authentication/TLS,
and loading a generated config into `serve`. `serve` currently starts with built-in defaults and
bind loopback only.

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

- `serve <port>` binds `127.0.0.1:<port>` (port `1..=65535`) and serves the JSON API until
  interrupted.
- `gen-config <path>` writes a pretty-printed JSON document with `product`, `outputs`, `snmp` and
  `snmp_oids` sections. It uses the same defaults as `AppState::new()` and exits with code 74 if
  the file cannot be written.

## HTTP API

All responses are JSON with `Content-Type: application/json; charset=utf-8`, `Content-Length`
and `Connection: close`. Requests are one per connection over HTTP/1.1.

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
Transport (WebSocket server) not included yet.
