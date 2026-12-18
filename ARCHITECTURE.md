# OpenCapture Stream architecture

## 1. Purpose and boundaries

OpenCapture Stream is the `stream` product of the OpenCapture suite. This crate (`ocstream`) is a
self-contained initial product slice built only on the Rust standard library and `serde_json`.
It provides an own-brand identity, a channel/worker model, pure configuration validation, a
std-only HTTP/1.1 JSON control API, and a CLI.

Design boundaries for this slice:

- **Own contracts only.** Product/service/install names, JSON shapes, placeholder OIDs and default
  endpoints are defined by OpenCapture. No third-party marks, binaries, SDKs, endpoints or MIB
  object numbers are referenced.
- **No hidden side effects in validation.** Output and SNMP validation only inspect strings.
- **No outbound network.** The HTTP server listens on a caller-supplied `TcpListener`; the CLI binds
  loopback. Nothing in the crate connects to S3 or sends SNMP packets.
- **In-memory state.** Channels and workers live in `AppState`; there is no persistence layer or
  Windows service host yet.

## 2. Module map

| File | Responsibility | Key public API |
|---|---|---|
| `src/lib.rs` | Crate root and re-exports | modules + common types |
| `src/identity.rs` | Product/service/install/spec identity and shared persistence role | `PRODUCT_INFO`, `info()`, `version_string()`, `version_json()`, `PERSISTENCE_SERVICE` |
| `src/channel.rs` | State machine, worker flags, channel operations, in-memory manager, worker snapshot | `ChannelState`, `Workers`, `WorkerKind`, `Channel`, `ChannelManager`, `ChannelError` |
| `src/outputs.rs` | S3-compatible push/deploy output config shape and pure validation | `S3OutputConfig`, `OutputMode`, `OutputConfigError` |
| `src/snmp.rs` | SNMP agent config validation and configurable placeholder OID map | `SnmpAgentConfig`, `OidMap`, `SnmpConfigError`, `PLACEHOLDER_ENTERPRISE_BASE` |
| `src/http.rs` | `AppState`, routing, HTTP/1.1 parser/writer, listener loop | `AppState`, `route()`, `serve()`, `handle_connection()` |
| `src/main.rs` | CLI entry point | `version`, `serve <port>`, `gen-config <path>` |
| `tests/cli.rs` | Binary-level CLI integration tests | – |

Dependency graph (all arrows point from higher-level modules to lower-level ones):

```
main.rs ──> http.rs ──> channel.rs
   │           ├──────> identity.rs
   │           ├──────> outputs.rs
   │           └──────> snmp.rs
   └──────────────────> identity.rs, outputs.rs, snmp.rs
```

There is no I/O in `identity`, `channel`, `outputs` or `snmp`; file and socket I/O live only in
`main.rs` and `http.rs`.

## 3. Identity (LV-ID-01, LV-SVC-01)

`identity::ProductInfo` mirrors the OpenCapture suite bundle manifest for id `stream`:

| Field | Value |
|---|---|
| `id` | `stream` |
| `display_name` | `OpenCapture Stream` |
| `service_name` | `OpenCapture Stream Service` |
| `exe_name` | `ocstream.exe` |
| `install_dir` | `Stream Server` |
| `spec_ref` | `cleanroom-spec/50-livestream-3.1.7-spec.md` |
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

A `Channel` stores `id`, `name`, `source`, `state`, and `Workers { program, encode, preview }`.
`Workers::spawn(kind)` and `Workers::exit(kind)` model worker process start/exit; `Channel`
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

`ChannelManager` wraps a `Vec<Channel>` and a monotonically increasing `next_id` starting at 1. It
exposes `create`, `list`, `get`, `start`, `stop`, `complete`, `fail`, and `workers_json`. Missing
ids produce `ChannelError::NotFound(id)`. `workers_json` emits one row per channel and
`WorkerKind` (`program`, `encode`, `preview`) regardless of running state, plus `active` and
`total` counts.

## 5. HTTP server and routing

### 5.1 State

`http::AppState` owns:

- `channels: ChannelManager` (initially empty);
- `outputs: S3OutputConfig` (`Default`: localhost placeholder, mode `push`);
- `snmp: SnmpAgentConfig` (`Default`: disabled, community `opencapture`, no trap destination);
- `oids: OidMap` (`Default`: clean-room placeholder).

`route()` is a pure function over `(&mut AppState, method, path, body)` returning
`(status, serde_json::Value)`, which makes every route testable without sockets.

### 5.2 Routing table and status mapping

| Request | Handler behavior | Status |
|---|---|---|
| `GET /health` | Own liveness document | 200 |
| `GET /api/version` | `identity::version_json()` | 200 |
| `GET /api/channels` | Channel JSON array in creation order | 200 |
| `POST /api/channels` | Parse JSON object; require string `name` and `source`; trim and create | 201; 400 on bad input |
| `POST /api/channels/{id}/start\|stop\|complete` | Parse u32 id; apply matching manager operation; return `{"ok":true,"state":...,"channel":...}` | 200; 400 bad id; 404 missing channel; 409 illegal transition |
| `GET /api/workers` | `ChannelManager::workers_json()` | 200 |
| `GET /api/outputs/config` | `{"outputs": state.outputs.to_json()}` | 200 |
| Unknown path/action | `{"error":"not found"}` | 404 |
| Known path, wrong method | `{"error":"method not allowed"}` | 405 |

Path matching strips the query string, trims leading/trailing `/`, and compares segments. Channel
names and sources are trimmed and required to be non-empty; the manager is the single validation
point. Action routes ignore any body.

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
   - reject declared body lengths above 1 MiB (`MAX_BODY_BYTES`) with 413 before reading the body;
   - take any body bytes already buffered after the header terminator, truncate to
     `Content-Length` (one request per connection), and `read_exact` the remainder if needed;
   - require UTF-8 body and headers, then return `Request { method, target, body }`.
3. Call `route(state, &request.method, &request.target, &request.body)`.
4. Serialize the JSON value and write:

   ```http
   HTTP/1.1 <status> <reason>\r\n
   Content-Type: application/json; charset=utf-8\r\n
   Content-Length: <body byte length>\r\n
   Cache-Control: no-store\r\n
   Connection: close\r\n
   \r\n
   <JSON body>
   ```

5. Map parse failures to JSON error responses (400 for malformed/incomplete requests, 413 for
   size limits). IO timeouts/resets mid-request simply close the connection.

`serve(state, listener)` accepts connections sequentially and preserves `state` across them.
Connections are handled one at a time on the calling thread; there are no worker threads, TLS,
authentication, keep-alive, chunked bodies, or HTTP/2 in this slice.

## 6. Configuration models

### 6.1 S3-compatible outputs (`outputs.rs`)

`S3OutputConfig` holds `endpoint`, `bucket`, `access_key`, `secret_key`, and `mode`
(`push`/`deploy`). `validate()` enforces:

- endpoint starts with lowercase `http://` or `https://`, has a non-empty authority not beginning
  with `:`, and contains no whitespace or control characters;
- bucket, access key and secret key are non-empty after trimming;
- mode was parsed from exactly `push` or `deploy` (`OutputMode::parse`).

`from_json` performs structural parsing only (required strings, object shape, exact mode value);
callers call `validate()` to enforce semantic constraints. `Default` is a valid localhost
placeholder (`http://127.0.0.1:9000`, bucket `opencapture-stream`, secret `change-me-before-use`,
mode `push`) and performs no I/O.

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

## 7. CLI

`src/main.rs` matches `args.as_slice()`:

| Arguments | Behavior | Exit code |
|---|---|---|
| `version`, `--version` | Print `identity::version_string()` | 0 |
| `-h`, `--help` | Print usage line | 0 |
| `serve <port>` | Parse nonzero u16; bind `127.0.0.1:<port>`; print listening line to stderr; run `http::serve(AppState::new(), listener)` | 0 on clean end; 64 bad port; 6 bind failure; 1 server error |
| `gen-config <path>` | Serialize `{"product","outputs","snmp","snmp_oids"}` pretty JSON with trailing newline; write file | 0; 74 write failure |
| anything else | Print usage to stderr | 64 |

`gen-config` writes the same defaults as `AppState::new()`; `serve` does not yet load a config
file. Generated outputs and SNMP sections round-trip through `from_json` + `validate`.

## 8. Clean-room invariants

- All user-visible names start with OpenCapture; the executable is `ocstream` / `ocstream.exe`.
- The only external crate is `serde_json`, which is used for JSON values and serialization.
- No vendor endpoint, SDK, service name, MIB object number or binary is embedded.
- The shared persistence role `OpenCapture Persistence Service` is a string identity constant
  only; this crate does not implement the persistence service.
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
| `tests/cli.rs` | `cli_version_reports_own_version_and_usage_errors` | Binary version output, `--version`, usage exit code 64 |
| `tests/cli.rs` | `cli_gen_config_writes_valid_config_document` | Binary writes valid JSON config whose product/outputs/SNMP/OID sections validate |
