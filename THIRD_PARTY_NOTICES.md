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
workspace crate itself. Crates marked **added** were introduced in this change set
(chrono, chrono-tz and their resolved transitive dependencies). License texts are
copied verbatim under `licenses/rust/<crate>/` from the published crates.

| Crate | Version | License expression | Status | License files |
|---|---|---|---|---|
| `android_system_properties` | 0.1.7 | MIT OR Apache-2.0 | **added** | `licenses/rust/android_system_properties/LICENSE-APACHE`, `licenses/rust/android_system_properties/LICENSE-MIT` |
| `autocfg` | 1.5.2 | Apache-2.0 OR MIT | **added** | `licenses/rust/autocfg/LICENSE-APACHE`, `licenses/rust/autocfg/LICENSE-MIT` |
| `bumpalo` | 3.20.4 | MIT OR Apache-2.0 | **added** | `licenses/rust/bumpalo/LICENSE-APACHE`, `licenses/rust/bumpalo/LICENSE-MIT` |
| `cc` | 1.15.0 | MIT OR Apache-2.0 | **added** | `licenses/rust/cc/LICENSE-APACHE`, `licenses/rust/cc/LICENSE-MIT` |
| `cfg-if` | 1.0.5 | MIT OR Apache-2.0 | **added** | `licenses/rust/cfg-if/LICENSE-APACHE`, `licenses/rust/cfg-if/LICENSE-MIT` |
| `chrono` | 0.4.46 | MIT OR Apache-2.0 | **added** | `licenses/rust/chrono/LICENSE.txt` |
| `chrono-tz` | 0.10.4 | MIT OR Apache-2.0 | **added** | `licenses/rust/chrono-tz/LICENSE` |
| `core-foundation-sys` | 0.8.7 | MIT OR Apache-2.0 | **added** | `licenses/rust/core-foundation-sys/LICENSE-APACHE`, `licenses/rust/core-foundation-sys/LICENSE-MIT` |
| `find-msvc-tools` | 0.1.18 | MIT OR Apache-2.0 | **added** | `licenses/rust/find-msvc-tools/LICENSE-APACHE`, `licenses/rust/find-msvc-tools/LICENSE-MIT` |
| `futures-core` | 0.3.34 | MIT OR Apache-2.0 | **added** | `licenses/rust/futures-core/LICENSE-APACHE`, `licenses/rust/futures-core/LICENSE-MIT` |
| `futures-task` | 0.3.34 | MIT OR Apache-2.0 | **added** | `licenses/rust/futures-task/LICENSE-APACHE`, `licenses/rust/futures-task/LICENSE-MIT` |
| `futures-util` | 0.3.34 | MIT OR Apache-2.0 | **added** | `licenses/rust/futures-util/LICENSE-APACHE`, `licenses/rust/futures-util/LICENSE-MIT` |
| `iana-time-zone` | 0.1.65 | MIT OR Apache-2.0 | **added** | `licenses/rust/iana-time-zone/LICENSE-APACHE`, `licenses/rust/iana-time-zone/LICENSE-MIT` |
| `iana-time-zone-haiku` | 0.1.2 | MIT OR Apache-2.0 | **added** | `licenses/rust/iana-time-zone-haiku/LICENSE-APACHE`, `licenses/rust/iana-time-zone-haiku/LICENSE-MIT` |
| `itoa` | 1.0.19 | MIT OR Apache-2.0 | existing | `licenses/rust/itoa/LICENSE-APACHE`, `licenses/rust/itoa/LICENSE-MIT` |
| `js-sys` | 0.3.107 | MIT OR Apache-2.0 | **added** | `licenses/rust/js-sys/LICENSE-APACHE`, `licenses/rust/js-sys/LICENSE-MIT` |
| `libc` | 0.2.191 | MIT OR Apache-2.0 | **added** | `licenses/rust/libc/LICENSE-APACHE`, `licenses/rust/libc/LICENSE-MIT` |
| `log` | 0.4.35 | MIT OR Apache-2.0 | **added** | `licenses/rust/log/LICENSE-APACHE`, `licenses/rust/log/LICENSE-MIT` |
| `memchr` | 2.8.4 | Unlicense OR MIT | existing | `licenses/rust/memchr/COPYING`, `licenses/rust/memchr/LICENSE-MIT` |
| `num-traits` | 0.2.19 | MIT OR Apache-2.0 | **added** | `licenses/rust/num-traits/LICENSE-APACHE`, `licenses/rust/num-traits/LICENSE-MIT` |
| `phf` | 0.12.1 | MIT | **added** | `licenses/rust/phf/LICENSE` |
| `phf_shared` | 0.12.1 | MIT | **added** | `licenses/rust/phf_shared/LICENSE` |
| `pin-project-lite` | 0.2.19 | Apache-2.0 OR MIT | **added** | `licenses/rust/pin-project-lite/LICENSE-APACHE`, `licenses/rust/pin-project-lite/LICENSE-MIT` |
| `proc-macro2` | 1.0.107 | MIT OR Apache-2.0 | existing | `licenses/rust/proc-macro2/LICENSE-APACHE`, `licenses/rust/proc-macro2/LICENSE-MIT` |
| `quote` | 1.0.47 | MIT OR Apache-2.0 | existing | `licenses/rust/quote/LICENSE-APACHE`, `licenses/rust/quote/LICENSE-MIT` |
| `rustversion` | 1.0.23 | MIT OR Apache-2.0 | **added** | `licenses/rust/rustversion/LICENSE-APACHE`, `licenses/rust/rustversion/LICENSE-MIT` |
| `serde` | 1.0.230 | MIT OR Apache-2.0 | existing | `licenses/rust/serde/LICENSE-APACHE`, `licenses/rust/serde/LICENSE-MIT` |
| `serde_core` | 1.0.230 | MIT OR Apache-2.0 | existing | `licenses/rust/serde_core/LICENSE-APACHE`, `licenses/rust/serde_core/LICENSE-MIT` |
| `serde_derive` | 1.0.230 | MIT OR Apache-2.0 | existing | `licenses/rust/serde_derive/LICENSE-APACHE`, `licenses/rust/serde_derive/LICENSE-MIT` |
| `serde_json` | 1.0.157 | MIT OR Apache-2.0 | existing | `licenses/rust/serde_json/LICENSE-APACHE`, `licenses/rust/serde_json/LICENSE-MIT` |
| `shlex` | 2.0.1 | MIT OR Apache-2.0 | **added** | `licenses/rust/shlex/LICENSE-APACHE`, `licenses/rust/shlex/LICENSE-MIT` |
| `siphasher` | 1.0.5 | MIT OR Apache-2.0 | **added** | `licenses/rust/siphasher/COPYING`, `licenses/rust/siphasher/LICENSE-APACHE`, `licenses/rust/siphasher/LICENSE-MIT` |
| `slab` | 0.4.12 | MIT | **added** | `licenses/rust/slab/LICENSE` |
| `syn` | 3.0.10 | MIT OR Apache-2.0 | existing | `licenses/rust/syn/LICENSE-APACHE`, `licenses/rust/syn/LICENSE-MIT` |
| `unicode-ident` | 1.0.27 | (MIT OR Apache-2.0) AND Unicode-3.0 | existing | `licenses/rust/unicode-ident/LICENSE-APACHE`, `licenses/rust/unicode-ident/LICENSE-MIT`, `licenses/rust/unicode-ident/LICENSE-UNICODE` |
| `wasm-bindgen` | 0.2.130 | MIT OR Apache-2.0 | **added** | `licenses/rust/wasm-bindgen/LICENSE-APACHE`, `licenses/rust/wasm-bindgen/LICENSE-MIT` |
| `wasm-bindgen-macro` | 0.2.130 | MIT OR Apache-2.0 | **added** | `licenses/rust/wasm-bindgen-macro/LICENSE-APACHE`, `licenses/rust/wasm-bindgen-macro/LICENSE-MIT` |
| `wasm-bindgen-macro-support` | 0.2.130 | MIT OR Apache-2.0 | **added** | `licenses/rust/wasm-bindgen-macro-support/LICENSE-APACHE`, `licenses/rust/wasm-bindgen-macro-support/LICENSE-MIT` |
| `wasm-bindgen-shared` | 0.2.130 | MIT OR Apache-2.0 | **added** | `licenses/rust/wasm-bindgen-shared/LICENSE-APACHE`, `licenses/rust/wasm-bindgen-shared/LICENSE-MIT` |
| `windows-core` | 0.62.2 | MIT OR Apache-2.0 | **added** | `licenses/rust/windows-core/license-apache-2.0`, `licenses/rust/windows-core/license-mit` |
| `windows-implement` | 0.60.2 | MIT OR Apache-2.0 | **added** | `licenses/rust/windows-implement/license-apache-2.0`, `licenses/rust/windows-implement/license-mit` |
| `windows-interface` | 0.59.3 | MIT OR Apache-2.0 | **added** | `licenses/rust/windows-interface/license-apache-2.0`, `licenses/rust/windows-interface/license-mit` |
| `windows-link` | 0.2.1 | MIT OR Apache-2.0 | **added** | `licenses/rust/windows-link/license-apache-2.0`, `licenses/rust/windows-link/license-mit` |
| `windows-result` | 0.4.1 | MIT OR Apache-2.0 | **added** | `licenses/rust/windows-result/license-apache-2.0`, `licenses/rust/windows-result/license-mit` |
| `windows-strings` | 0.5.1 | MIT OR Apache-2.0 | **added** | `licenses/rust/windows-strings/license-apache-2.0`, `licenses/rust/windows-strings/license-mit` |
| `zmij` | 1.0.23 | MIT | existing | `licenses/rust/zmij/LICENSE-MIT` |

Total: 46 crate packages (35 added in this change set).

### Notes

- `chrono-tz` embeds IANA time zone database data generated from the public-domain
  IANA tzdb; its `LICENSE` states that the licenses do not apply to files in the `tzdb`
  folder. `chrono` and `chrono-tz` are dual-licensed MIT OR Apache-2.0.
- Platform- and target-specific dependencies (for example `windows-*`, `wasm-bindgen*`,
  `js-sys`, `iana-time-zone-haiku`, `core-foundation-sys`, `android_system_properties`,
  `futures-*`) are resolved in `Cargo.lock` for cross-platform builds of the same
  dependency graph; their license files are included for completeness.
- `unicode-ident` carries `(MIT OR Apache-2.0) AND Unicode-3.0`; all three license files
  are included in `licenses/rust/unicode-ident/`.
- `memchr` and `siphasher` include an additional `COPYING` notice alongside their MIT/Apache
  files; the complete license-file set from each package is copied.
