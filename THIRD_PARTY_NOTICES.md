# Third-Party Notices

**Poyo's Frame Utils** is licensed under the MIT License (see [LICENSE](LICENSE)).

## Bundled Assets

### M PLUS 1p Regular (`assets/fonts/MPLUS1p-Regular.ttf`)

- Copyright 2016 The M+ Project Authors.
- License: SIL Open Font License, Version 1.1 (OFL-1.1)
- Full license text: [assets/fonts/MPLUS1p-OFL.txt](assets/fonts/MPLUS1p-OFL.txt)

## OpenVR Runtime Library (Not Bundled)

This project dynamically loads the OpenVR shared library (`libopenvr_api.so` / `openvr_api.dll`) at runtime and does **not** bundle or redistribute OpenVR binaries in the repository or release archives.
If you build and distribute `libopenvr_api.so` separately from the [OpenVR SDK](https://github.com/ValveSoftware/openvr), comply with Valve's BSD-3-Clause license included in the OpenVR SDK.

## Direct Rust Dependencies

Licenses below reflect the package metadata declared in `Cargo.lock` / crate manifests:

| Crate | Version | License | Repository |
|---|---|---|---|
| `anyhow` | 1.0.105 | MIT OR Apache-2.0 | <https://github.com/dtolnay/anyhow> |
| `clap` | 4.6.10 | MIT OR Apache-2.0 | <https://github.com/clap-rs/clap> |
| `directories` | 6.0.0 | MIT OR Apache-2.0 | <https://github.com/soc/directories-rs> |
| `eframe` | 0.31.1 | MIT OR Apache-2.0 | <https://github.com/emilk/egui/tree/master/crates/eframe> |
| `egui` | 0.31.1 | MIT OR Apache-2.0 | <https://github.com/emilk/egui> |
| `egui_glow` | 0.31.1 | MIT OR Apache-2.0 | <https://github.com/emilk/egui/tree/master/crates/egui_glow> |
| `flate2` | 1.1.11 | MIT OR Apache-2.0 | <https://github.com/rust-lang/flate2-rs> |
| `glow` | 0.16.0 | MIT OR Apache-2.0 OR Zlib | <https://github.com/grovesNL/glow> |
| `glutin` | 0.32.3 | Apache-2.0 | <https://github.com/rust-windowing/glutin> |
| `glutin-winit` | 0.5.0 | MIT | <https://github.com/rust-windowing/glutin> |
| `libloading` | 0.8.9 | ISC | <https://github.com/nagisa/rust_libloading/> |
| `quick-xml` | 0.38.4 | MIT | <https://github.com/tafia/quick-xml> |
| `raw-window-handle` | 0.6.2 | MIT OR Apache-2.0 OR Zlib | <https://github.com/rust-windowing/raw-window-handle> |
| `serde` | 1.0.229 | MIT OR Apache-2.0 | <https://github.com/serde-rs/serde> |
| `serde_json` | 1.0.157 | MIT OR Apache-2.0 | <https://github.com/serde-rs/json> |
| `sha2` | 0.10.9 | MIT OR Apache-2.0 | <https://github.com/RustCrypto/hashes> |
| `tar` | 0.4.46 | MIT OR Apache-2.0 | <https://github.com/composefs/tar-rs> |
| `tempfile` | 3.27.0 | MIT OR Apache-2.0 | <https://github.com/Stebalien/tempfile> |
| `thiserror` | 2.0.21 | MIT OR Apache-2.0 | <https://github.com/dtolnay/thiserror> |
| `time` | 0.3.55 | MIT OR Apache-2.0 | <https://github.com/time-rs/time> |
| `toml` | 0.8.23 | MIT OR Apache-2.0 | <https://github.com/toml-rs/toml> |
| `tracing` | 0.1.44 | MIT | <https://github.com/tokio-rs/tracing> |
| `tracing-subscriber` | 0.3.23 | MIT | <https://github.com/tokio-rs/tracing> |
| `windows-sys` | 0.59.0 | MIT OR Apache-2.0 | <https://github.com/microsoft/windows-rs> |
| `winit` | 0.30.13 | Apache-2.0 | <https://github.com/rust-windowing/winit> |
| `zbus` | 5.19.0 | MIT | <https://github.com/z-galaxy/zbus/> |
