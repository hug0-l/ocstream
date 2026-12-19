# Third-Party Notices

OpenCapture Stream is licensed under Apache-2.0 (see `LICENSE`). This file
records the third-party components and assets distributed with or built into the
`ocstream` crate, together with their versions, licenses and license text locations.
No third-party product names, logos or assets are used as product branding.

## Vendored browser players (served from `/ui/vendor/`)

| Component | Version | License | Bundled file | License files | Source |
|---|---|---|---|---|---|
| hls.js | 1.7.5 | Apache-2.0 | `ui/vendor/hls.min.js` | `licenses/hls.js/LICENSE`, `licenses/hls.js/NOTICE.txt` | npm package `hls.js@1.7.5` (`dist/hls.min.js`) |
| dash.js | 5.3.0 | BSD-3-Clause | `ui/vendor/dash.all.min.js` | `licenses/dash.js/LICENSE.md`, `licenses/dash.js/NOTICE.txt` | npm package `dashjs@5.3.0` (`dist/modern/umd/dash.all.min.js`) |

- **hls.js** is loaded by the standalone HLS preview page and the control-room
  captioning live preview. Its `LICENSE` file also notes that `src/remux/mp4-generator.js`
  and `src/demux/exp-golomb.ts` are derived from the HLS library for video.js
  (Apache-2.0, Copyright (c) 2013-2015 Brightcove).
- **dash.js** is loaded by the standalone MPEG-DASH preview page; its BSD-3-Clause
  license and disclaimer are reproduced in `licenses/dash.js/LICENSE.md`.
- Both players are optional enhancements: when they are unavailable or unsupported,
  the preview pages keep their own manifest parser, selector UI and details fallback.

## Rust crate dependencies (Cargo.lock)

The table lists every package recorded in `Cargo.lock` except the `ocstream`
workspace crate itself (84 entries). Crates marked **added** were introduced
relative to the original dependency baseline; this change set adds 38 crate
packages for outbound HTTPS push TLS and the loopback TLS tests (direct
dependencies `rustls`, `rustls-native-certs`, `rustls-pemfile`, and
dev-dependency `rcgen`, plus their resolved transitive dependencies). All listed
licenses are permissive (MIT, Apache-2.0, ISC, BSD-3-Clause or Apache-2.0 with
LLVM exception); no copyleft dependency is used. License texts are copied
verbatim under `licenses/rust/<crate>/` from the published crates.

| Crate | Version | License expression | Status | License files |
|---|---|---|---|---|
| `android_system_properties` | 0.1.7 | MIT OR Apache-2.0 | **added** | `licenses/rust/android_system_properties/LICENSE-APACHE`, `licenses/rust/android_system_properties/LICENSE-MIT` |
| `autocfg` | 1.5.2 | Apache-2.0 OR MIT | **added** | `licenses/rust/autocfg/LICENSE-APACHE`, `licenses/rust/autocfg/LICENSE-MIT` |
| `base64` | 0.22.1 | MIT OR Apache-2.0 | **added** | `licenses/rust/base64/LICENSE-APACHE`, `licenses/rust/base64/LICENSE-MIT` |
| `bitflags` | 2.13.2 | MIT OR Apache-2.0 | **added** | `licenses/rust/bitflags/LICENSE-APACHE`, `licenses/rust/bitflags/LICENSE-MIT` |
| `bumpalo` | 3.20.4 | MIT OR Apache-2.0 | **added** | `licenses/rust/bumpalo/LICENSE-APACHE`, `licenses/rust/bumpalo/LICENSE-MIT` |
| `cc` | 1.15.0 | MIT OR Apache-2.0 | **added** | `licenses/rust/cc/LICENSE-APACHE`, `licenses/rust/cc/LICENSE-MIT` |
| `cfg-if` | 1.0.5 | MIT OR Apache-2.0 | **added** | `licenses/rust/cfg-if/LICENSE-APACHE`, `licenses/rust/cfg-if/LICENSE-MIT` |
| `chrono` | 0.4.46 | MIT OR Apache-2.0 | **added** | `licenses/rust/chrono/LICENSE.txt` |
| `chrono-tz` | 0.10.4 | MIT OR Apache-2.0 | **added** | `licenses/rust/chrono-tz/LICENSE` |
| `core-foundation` | 0.10.1 | MIT OR Apache-2.0 | **added** | `licenses/rust/core-foundation/LICENSE-APACHE`, `licenses/rust/core-foundation/LICENSE-MIT` |
| `core-foundation-sys` | 0.8.7 | MIT OR Apache-2.0 | **added** | `licenses/rust/core-foundation-sys/LICENSE-APACHE`, `licenses/rust/core-foundation-sys/LICENSE-MIT` |
| `deranged` | 0.5.9 | MIT OR Apache-2.0 | **added** | `licenses/rust/deranged/LICENSE-Apache`, `licenses/rust/deranged/LICENSE-MIT` |
| `find-msvc-tools` | 0.1.18 | MIT OR Apache-2.0 | **added** | `licenses/rust/find-msvc-tools/LICENSE-APACHE`, `licenses/rust/find-msvc-tools/LICENSE-MIT` |
| `futures-core` | 0.3.34 | MIT OR Apache-2.0 | **added** | `licenses/rust/futures-core/LICENSE-APACHE`, `licenses/rust/futures-core/LICENSE-MIT` |
| `futures-task` | 0.3.34 | MIT OR Apache-2.0 | **added** | `licenses/rust/futures-task/LICENSE-APACHE`, `licenses/rust/futures-task/LICENSE-MIT` |
| `futures-util` | 0.3.34 | MIT OR Apache-2.0 | **added** | `licenses/rust/futures-util/LICENSE-APACHE`, `licenses/rust/futures-util/LICENSE-MIT` |
| `getrandom` | 0.2.17 | MIT OR Apache-2.0 | **added** | `licenses/rust/getrandom/LICENSE-APACHE`, `licenses/rust/getrandom/LICENSE-MIT` |
| `iana-time-zone` | 0.1.65 | MIT OR Apache-2.0 | **added** | `licenses/rust/iana-time-zone/LICENSE-APACHE`, `licenses/rust/iana-time-zone/LICENSE-MIT` |
| `iana-time-zone-haiku` | 0.1.2 | MIT OR Apache-2.0 | **added** | `licenses/rust/iana-time-zone-haiku/LICENSE-APACHE`, `licenses/rust/iana-time-zone-haiku/LICENSE-MIT` |
| `itoa` | 1.0.19 | MIT OR Apache-2.0 | existing | `licenses/rust/itoa/LICENSE-APACHE`, `licenses/rust/itoa/LICENSE-MIT` |
| `js-sys` | 0.3.107 | MIT OR Apache-2.0 | **added** | `licenses/rust/js-sys/LICENSE-APACHE`, `licenses/rust/js-sys/LICENSE-MIT` |
| `libc` | 0.2.191 | MIT OR Apache-2.0 | **added** | `licenses/rust/libc/LICENSE-APACHE`, `licenses/rust/libc/LICENSE-MIT` |
| `log` | 0.4.35 | MIT OR Apache-2.0 | **added** | `licenses/rust/log/LICENSE-APACHE`, `licenses/rust/log/LICENSE-MIT` |
| `memchr` | 2.8.4 | Unlicense OR MIT | existing | `licenses/rust/memchr/COPYING`, `licenses/rust/memchr/LICENSE-MIT` |
| `num-conv` | 0.2.2 | MIT OR Apache-2.0 | **added** | `licenses/rust/num-conv/LICENSE-Apache`, `licenses/rust/num-conv/LICENSE-MIT` |
| `num-traits` | 0.2.19 | MIT OR Apache-2.0 | **added** | `licenses/rust/num-traits/LICENSE-APACHE`, `licenses/rust/num-traits/LICENSE-MIT` |
| `once_cell` | 1.21.4 | MIT OR Apache-2.0 | **added** | `licenses/rust/once_cell/LICENSE-APACHE`, `licenses/rust/once_cell/LICENSE-MIT` |
| `openssl-probe` | 0.2.2 | MIT OR Apache-2.0 | **added** | `licenses/rust/openssl-probe/LICENSE-APACHE`, `licenses/rust/openssl-probe/LICENSE-MIT` |
| `pem` | 3.0.6 | MIT | **added** | `licenses/rust/pem/LICENSE.md` |
| `phf` | 0.12.1 | MIT | **added** | `licenses/rust/phf/LICENSE` |
| `phf_shared` | 0.12.1 | MIT | **added** | `licenses/rust/phf_shared/LICENSE` |
| `pin-project-lite` | 0.2.19 | Apache-2.0 OR MIT | **added** | `licenses/rust/pin-project-lite/LICENSE-APACHE`, `licenses/rust/pin-project-lite/LICENSE-MIT` |
| `powerfmt` | 0.2.1 | MIT OR Apache-2.0 | **added** | `licenses/rust/powerfmt/LICENSE-Apache`, `licenses/rust/powerfmt/LICENSE-MIT` |
| `proc-macro2` | 1.0.107 | MIT OR Apache-2.0 | existing | `licenses/rust/proc-macro2/LICENSE-APACHE`, `licenses/rust/proc-macro2/LICENSE-MIT` |
| `quote` | 1.0.47 | MIT OR Apache-2.0 | existing | `licenses/rust/quote/LICENSE-APACHE`, `licenses/rust/quote/LICENSE-MIT` |
| `rcgen` | 0.13.2 | MIT OR Apache-2.0 | **added** | `licenses/rust/rcgen/LICENSE` |
| `ring` | 0.17.14 | Apache-2.0 AND ISC | **added** | `licenses/rust/ring/LICENSE`, `licenses/rust/ring/LICENSE-BoringSSL`, `licenses/rust/ring/LICENSE-once_cell-APACHE`, `licenses/rust/ring/LICENSE-once_cell-MIT`, `licenses/rust/ring/LICENSE-other-bits` |
| `rustls` | 0.23.49 | Apache-2.0 OR ISC OR MIT | **added** | `licenses/rust/rustls/LICENSE-APACHE`, `licenses/rust/rustls/LICENSE-ISC`, `licenses/rust/rustls/LICENSE-MIT` |
| `rustls-native-certs` | 0.8.5 | Apache-2.0 OR ISC OR MIT | **added** | `licenses/rust/rustls-native-certs/LICENSE`, `licenses/rust/rustls-native-certs/LICENSE-APACHE`, `licenses/rust/rustls-native-certs/LICENSE-ISC`, `licenses/rust/rustls-native-certs/LICENSE-MIT` |
| `rustls-pemfile` | 2.2.0 | Apache-2.0 OR ISC OR MIT | **added** | `licenses/rust/rustls-pemfile/LICENSE`, `licenses/rust/rustls-pemfile/LICENSE-APACHE`, `licenses/rust/rustls-pemfile/LICENSE-ISC`, `licenses/rust/rustls-pemfile/LICENSE-MIT` |
| `rustls-pki-types` | 1.16.0 | MIT OR Apache-2.0 | **added** | `licenses/rust/rustls-pki-types/LICENSE-APACHE`, `licenses/rust/rustls-pki-types/LICENSE-MIT` |
| `rustls-webpki` | 0.103.17 | ISC | **added** | `licenses/rust/rustls-webpki/LICENSE` |
| `rustversion` | 1.0.23 | MIT OR Apache-2.0 | **added** | `licenses/rust/rustversion/LICENSE-APACHE`, `licenses/rust/rustversion/LICENSE-MIT` |
| `schannel` | 0.1.31 | MIT | **added** | `licenses/rust/schannel/LICENSE.md` |
| `security-framework` | 3.7.0 | MIT OR Apache-2.0 | **added** | `licenses/rust/security-framework/LICENSE-APACHE`, `licenses/rust/security-framework/LICENSE-MIT` |
| `security-framework-sys` | 2.17.0 | MIT OR Apache-2.0 | **added** | `licenses/rust/security-framework-sys/LICENSE-APACHE`, `licenses/rust/security-framework-sys/LICENSE-MIT` |
| `serde` | 1.0.230 | MIT OR Apache-2.0 | existing | `licenses/rust/serde/LICENSE-APACHE`, `licenses/rust/serde/LICENSE-MIT` |
| `serde_core` | 1.0.230 | MIT OR Apache-2.0 | existing | `licenses/rust/serde_core/LICENSE-APACHE`, `licenses/rust/serde_core/LICENSE-MIT` |
| `serde_derive` | 1.0.230 | MIT OR Apache-2.0 | existing | `licenses/rust/serde_derive/LICENSE-APACHE`, `licenses/rust/serde_derive/LICENSE-MIT` |
| `serde_json` | 1.0.157 | MIT OR Apache-2.0 | existing | `licenses/rust/serde_json/LICENSE-APACHE`, `licenses/rust/serde_json/LICENSE-MIT` |
| `shlex` | 2.0.1 | MIT OR Apache-2.0 | **added** | `licenses/rust/shlex/LICENSE-APACHE`, `licenses/rust/shlex/LICENSE-MIT` |
| `siphasher` | 1.0.5 | MIT OR Apache-2.0 | **added** | `licenses/rust/siphasher/COPYING`, `licenses/rust/siphasher/LICENSE-APACHE`, `licenses/rust/siphasher/LICENSE-MIT` |
| `slab` | 0.4.12 | MIT | **added** | `licenses/rust/slab/LICENSE` |
| `subtle` | 2.6.1 | BSD-3-Clause | **added** | `licenses/rust/subtle/LICENSE` |
| `syn` | 2.0.119 | MIT OR Apache-2.0 | **added** | `licenses/rust/syn/LICENSE-APACHE`, `licenses/rust/syn/LICENSE-MIT` |
| `syn` | 3.0.10 | MIT OR Apache-2.0 | existing | `licenses/rust/syn/LICENSE-APACHE`, `licenses/rust/syn/LICENSE-MIT` |
| `time` | 0.3.55 | MIT OR Apache-2.0 | **added** | `licenses/rust/time/LICENSE-Apache`, `licenses/rust/time/LICENSE-MIT` |
| `time-core` | 0.1.9 | MIT OR Apache-2.0 | **added** | `licenses/rust/time-core/LICENSE-Apache`, `licenses/rust/time-core/LICENSE-MIT` |
| `unicode-ident` | 1.0.27 | (MIT OR Apache-2.0) AND Unicode-3.0 | existing | `licenses/rust/unicode-ident/LICENSE-APACHE`, `licenses/rust/unicode-ident/LICENSE-MIT`, `licenses/rust/unicode-ident/LICENSE-UNICODE` |
| `untrusted` | 0.9.0 | ISC | **added** | `licenses/rust/untrusted/LICENSE.txt` |
| `wasi` | 0.11.1+wasi-snapshot-preview1 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | **added** | `licenses/rust/wasi/LICENSE-APACHE`, `licenses/rust/wasi/LICENSE-Apache-2.0_WITH_LLVM-exception`, `licenses/rust/wasi/LICENSE-MIT` |
| `wasm-bindgen` | 0.2.130 | MIT OR Apache-2.0 | **added** | `licenses/rust/wasm-bindgen/LICENSE-APACHE`, `licenses/rust/wasm-bindgen/LICENSE-MIT` |
| `wasm-bindgen-macro` | 0.2.130 | MIT OR Apache-2.0 | **added** | `licenses/rust/wasm-bindgen-macro/LICENSE-APACHE`, `licenses/rust/wasm-bindgen-macro/LICENSE-MIT` |
| `wasm-bindgen-macro-support` | 0.2.130 | MIT OR Apache-2.0 | **added** | `licenses/rust/wasm-bindgen-macro-support/LICENSE-APACHE`, `licenses/rust/wasm-bindgen-macro-support/LICENSE-MIT` |
| `wasm-bindgen-shared` | 0.2.130 | MIT OR Apache-2.0 | **added** | `licenses/rust/wasm-bindgen-shared/LICENSE-APACHE`, `licenses/rust/wasm-bindgen-shared/LICENSE-MIT` |
| `windows_aarch64_gnullvm` | 0.52.6 | MIT OR Apache-2.0 | **added** | `licenses/rust/windows_aarch64_gnullvm/license-apache-2.0`, `licenses/rust/windows_aarch64_gnullvm/license-mit` |
| `windows_aarch64_msvc` | 0.52.6 | MIT OR Apache-2.0 | **added** | `licenses/rust/windows_aarch64_msvc/license-apache-2.0`, `licenses/rust/windows_aarch64_msvc/license-mit` |
| `windows_i686_gnu` | 0.52.6 | MIT OR Apache-2.0 | **added** | `licenses/rust/windows_i686_gnu/license-apache-2.0`, `licenses/rust/windows_i686_gnu/license-mit` |
| `windows_i686_gnullvm` | 0.52.6 | MIT OR Apache-2.0 | **added** | `licenses/rust/windows_i686_gnullvm/license-apache-2.0`, `licenses/rust/windows_i686_gnullvm/license-mit` |
| `windows_i686_msvc` | 0.52.6 | MIT OR Apache-2.0 | **added** | `licenses/rust/windows_i686_msvc/license-apache-2.0`, `licenses/rust/windows_i686_msvc/license-mit` |
| `windows_x86_64_gnu` | 0.52.6 | MIT OR Apache-2.0 | **added** | `licenses/rust/windows_x86_64_gnu/license-apache-2.0`, `licenses/rust/windows_x86_64_gnu/license-mit` |
| `windows_x86_64_gnullvm` | 0.52.6 | MIT OR Apache-2.0 | **added** | `licenses/rust/windows_x86_64_gnullvm/license-apache-2.0`, `licenses/rust/windows_x86_64_gnullvm/license-mit` |
| `windows_x86_64_msvc` | 0.52.6 | MIT OR Apache-2.0 | **added** | `licenses/rust/windows_x86_64_msvc/license-apache-2.0`, `licenses/rust/windows_x86_64_msvc/license-mit` |
| `windows-core` | 0.62.2 | MIT OR Apache-2.0 | **added** | `licenses/rust/windows-core/license-apache-2.0`, `licenses/rust/windows-core/license-mit` |
| `windows-implement` | 0.60.2 | MIT OR Apache-2.0 | **added** | `licenses/rust/windows-implement/license-apache-2.0`, `licenses/rust/windows-implement/license-mit` |
| `windows-interface` | 0.59.3 | MIT OR Apache-2.0 | **added** | `licenses/rust/windows-interface/license-apache-2.0`, `licenses/rust/windows-interface/license-mit` |
| `windows-link` | 0.2.1 | MIT OR Apache-2.0 | **added** | `licenses/rust/windows-link/license-apache-2.0`, `licenses/rust/windows-link/license-mit` |
| `windows-result` | 0.4.1 | MIT OR Apache-2.0 | **added** | `licenses/rust/windows-result/license-apache-2.0`, `licenses/rust/windows-result/license-mit` |
| `windows-strings` | 0.5.1 | MIT OR Apache-2.0 | **added** | `licenses/rust/windows-strings/license-apache-2.0`, `licenses/rust/windows-strings/license-mit` |
| `windows-sys` | 0.52.0 | MIT OR Apache-2.0 | **added** | `licenses/rust/windows-sys/license-apache-2.0`, `licenses/rust/windows-sys/license-mit` |
| `windows-targets` | 0.52.6 | MIT OR Apache-2.0 | **added** | `licenses/rust/windows-targets/license-apache-2.0`, `licenses/rust/windows-targets/license-mit` |
| `yasna` | 0.5.2 | MIT OR Apache-2.0 | **added** | `licenses/rust/yasna/LICENSE-APACHE`, `licenses/rust/yasna/LICENSE-MIT` |
| `zeroize` | 1.9.2 | Apache-2.0 OR MIT | **added** | `licenses/rust/zeroize/LICENSE-APACHE`, `licenses/rust/zeroize/LICENSE-MIT` |
| `zmij` | 1.0.23 | MIT | existing | `licenses/rust/zmij/LICENSE-MIT` |

Total: 84 crate packages (38 newly added in this change set; 73 marked **added** relative to the original baseline, 11 existing).

### Notes

- **Direct HTTPS/TLS dependencies:** `rustls` 0.23 (Apache-2.0 OR ISC OR MIT,
  built with the `ring` crypto provider) provides the TLS 1.2/1.3 client used by
  `src/s3push.rs` for `https://` S3 push and the local TLS test server;
  `rustls-native-certs` 0.8 (Apache-2.0 OR ISC OR MIT) loads the platform public
  root store; `rustls-pemfile` 2.2 (Apache-2.0 OR ISC OR MIT) parses the optional
  extra CA bundle configured through `OCSTREAM_TLS_CA_FILE`.
- **Test-only dependency:** `rcgen` 0.13 (MIT OR Apache-2.0) is a dev-dependency
  used by `tests/tls_push_test.rs` to generate ephemeral test CA and server
  certificates. It is not linked into the `ocstream` library or binary.
- `webpki-roots` / `ureq` are intentionally not used: the built-in client uses
  `rustls` directly over the existing std TCP/HTTP path, so no additional
  root-bundle or HTTP client license is introduced.
- `ring` 0.17 carries Apache-2.0 AND ISC metadata; its published package also
  includes `LICENSE-BoringSSL` (Apache-2.0/ISC notices for BoringSSL-derived
  code), `LICENSE-other-bits`, and the once_cell Apache/MIT texts embedded under
  `src/polyfill/once_cell/`, all copied into `licenses/rust/ring/`.
- `yasna` 0.5.2 declares `MIT OR Apache-2.0` in its crate metadata but the
  published package does not ship license files; the standard MIT and Apache-2.0
  texts are included under `licenses/rust/yasna/` for that license expression.
- `rcgen` 0.13 ships a single dual MIT/Apache-2.0 `LICENSE` file; `pem` and
  `schannel` ship `LICENSE.md`; `wasi` includes the Apache-2.0 LLVM-exception
  text alongside Apache-2.0 and MIT.
- `chrono-tz` embeds IANA time zone database data generated from the public-domain
  IANA tzdb; its `LICENSE` states that the licenses do not apply to files in the `tzdb`
  folder. `chrono` and `chrono-tz` are dual-licensed MIT OR Apache-2.0.
- Platform- and target-specific dependencies (for example `windows-*`,
  `windows-sys`, `windows-targets`, `core-foundation`, `security-framework*`,
  `schannel`, `wasi`, `wasm-bindgen*`, `js-sys`, `iana-time-zone-haiku`,
  `android_system_properties`, `futures-*`) are resolved in `Cargo.lock` for
  cross-platform builds of the same dependency graph; their license files are
  included for completeness.
- `unicode-ident` carries `(MIT OR Apache-2.0) AND Unicode-3.0`; all three license
  files are included in `licenses/rust/unicode-ident/`.
- `memchr` and `siphasher` include an additional `COPYING` notice alongside their
  MIT/Apache files; the complete license-file set from each package is copied.
