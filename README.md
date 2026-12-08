# Poyo's Frame Utils

[日本語版 README (README.ja.md)](README.ja.md)

A lightweight native Rust configuration utility for **Steam Frame** (`aarch64-unknown-linux-gnu`, SteamOS ARM64). It provides an OpenVR dashboard overlay operable from inside VR (both in standalone play and during PCVR streaming) as well as a desktop/Gamescope fallback window.

## Key Features

- **In-VR Dashboard Overlay & Desktop Fallback**: Renders via `egui` into an OpenVR dashboard overlay (`poyo.frameutils`) starting on a curated **Home** quick-settings page (VR brightness, resolution scale, refresh rate, motion smoothing, and available device performance presets), and automatically falls back to a native `eframe` (`glow`) window when OpenVR is unavailable.
- **SteamVR Settings Management**:
  - Scans `default.vrsettings` and driver override files (such as `driver_cv` and `frame_hmd/resources/frame_hmd_additional.vrsettings`) across the SteamVR runtime to discover keys dynamically alongside curated metadata.
  - Uses `IVRSettings` (`Sync`) when OpenVR is active without modifying `steamvr.vrsettings` directly, and atomic file writes with automatic backups when offline.
  - Indicates whether each setting applies live or requires restarting an app, SteamVR, or the device (indicator-only; the app never forces restarts).
  - Edits per-app SteamVR overrides (`steam.app.<appid>` sections in `steamvr.vrsettings`) and displays app-provided `vrpreferences.json` files read-only when explicitly specified.
- **SteamOS / Hardware Controls (Linux)**:
  - Dynamically introspects `steamos-manager` on the D-Bus **session bus** (`com.steampowered.SteamOSManager1`), exposing typed controls for allow-listed interfaces (`GpuPerformanceLevel1`, `PerformanceProfile1`, `CpuBoost1`, plus `CpuScaling1` and `CpuScheduler1` in Advanced mode) and read-only views for other properties without invoking D-Bus methods.
  - Displays read-only `sysfs` telemetry (`hwmon`, `power_supply`, `backlight`, `leds/*backlight*`) and guides users to `steamvr.analogGain` for VR brightness adjustment.
  - Displays device info (`/usr/share/deckard/version`, `mesavars.sh`, OS/kernel info, `DeviceModel`) and exports redacted log archives (`.tar.gz`).
- **Safety, Backups & Presets**:
  - Hard limits cannot be bypassed; out-of-soft-range edits require a per-session Safety Unlock and confirmation; non-curated keys require a per-session Advanced mode.
  - Live visual-risk changes prompt a 15-second confirmation countdown and auto-revert on timeout, dashboard close, or exit.
  - Creates timestamped backups (retaining the `original` snapshot forever) and records a live change journal for undo/revert.
  - Supports preset saving, loading, and transactional one-tap application with rollback on failure.
- **Theme & Language**:
  - Crimson (`#dc143c`) accent theme with live-switchable **Dark Mode** (default) and **Light Mode**, keeping warning, error, and destructive actions visually distinct.
  - Live-switchable **English** (`en`) and **Japanese** (`ja`) UI with an embedded OFL-1.1 Japanese font (`M PLUS 1p Regular`).

## CLI Usage & Modes

```text
poyo-frame-utils [--mode auto|overlay|desktop] [--mock] [--lang ja|en] [--theme dark|light]
                 [--openvr-lib <path>] [--vrpath <file>] [--steamvr-settings <file>]
                 [--vrpreferences <file>] [--deckard-dir <dir>] [--steam-logs <dir>]
poyo-frame-utils register-manifest [--autolaunch]
poyo-frame-utils unregister-manifest
poyo-frame-utils diagnose [--json]
```

- `--mode auto` (default): Attempts OpenVR overlay initialization and falls back to a desktop window with a diagnostic banner if OpenVR or OpenGL setup fails.
- `--mode overlay`: Exits with a non-zero exit code if overlay initialization fails instead of falling back.
- `--mode desktop`: Starts directly in desktop/Gamescope window mode.
- `--mock`: Runs with synthetic fixture backends for local development and UI testing (for example on Windows).
- `register-manifest` / `unregister-manifest`: Generates and registers (or removes) `poyo-frame-utils.vrmanifest` with OpenVR.
- `diagnose [--json]`: Probes OpenVR, Steam/SteamVR paths, schema scanning, manifest status, `steamos-manager`, `sysfs`, and `deckard` info.

### Path Overrides & Configuration

Precedence order: **CLI flags > environment variables > `config.toml` `[paths]` > probed defaults**.

Supported environment variables:

- `FRAME_UTILS_OPENVR_LIB`
- `FRAME_UTILS_VRPATH`
- `FRAME_UTILS_STEAMVR_SETTINGS`
- `FRAME_UTILS_VRPREFERENCES`
- `FRAME_UTILS_DECKARD_DIR`
- `FRAME_UTILS_STEAM_LOGS`

UI preferences (`[ui] lang` and `[ui] theme`) are stored in `config.toml` under the platform configuration directory (`$XDG_CONFIG_HOME/poyo-frame-utils/config.toml` on Linux, `%APPDATA%\poyo-frame-utils\config\config.toml` on Windows). CLI precedence: `--lang` > `config.toml` > OS locale > `en`; `--theme` > `config.toml` > `dark`.

## If OpenVR Library Is Not Found

`poyo-frame-utils` does **not** bundle `libopenvr_api.so` or `openvr_api.dll`. On Steam Frame (SteamOS ARM64), `/usr/lib/libopenvr_api.so` (linked to `/opt/steamvr/bin/linuxarm64/libopenvr_api.so`) is included in the OS by default and loads automatically. At runtime, the app searches in the following order:

1. `--openvr-lib` / `FRAME_UTILS_OPENVR_LIB` / `config.toml` `[paths]` (`openvr_lib`)
2. `<vrpath.runtime[*]>/bin/linuxarm64/libopenvr_api.so` (on Linux)
3. Executable directory (`libopenvr_api.so` on Linux, `openvr_api.dll` on Windows)
4. Platform default shared library search path

If `libopenvr_api.so` for `aarch64-linux-gnu` is missing on another ARM64 Linux setup or you want to replace it, see [docs/building-openvr-api-aarch64.md](docs/building-openvr-api-aarch64.md) (Japanese).

## Build, Test & Device Deployment

### Local Build & Test

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features
cargo run -p poyo-frame-utils -- --mode desktop --mock
cargo run -p poyo-frame-utils -- diagnose --json
```

Cross-checking the Linux ARM64 target from Windows:

```powershell
rustup target add aarch64-unknown-linux-gnu
cargo check --workspace --all-targets --target aarch64-unknown-linux-gnu
cargo clippy --workspace --all-targets --target aarch64-unknown-linux-gnu -- -D warnings
```

### Flatpak Bundle & Device Verification on Steam Frame

Single-file `.flatpak` bundles (`io.github.poyotoron.FrameUtils`) can be installed on SteamOS / Linux ARM64 via `flatpak install --user poyo-frame-utils-<version>-aarch64.flatpak`, or built from a release binary with `packaging/flatpak/build-bundle.sh`.

See [docs/install.md](docs/install.md) and [docs/device-verification.md](docs/device-verification.md) (Japanese) for Flatpak installation, transferring the standalone ARM64 binary (`aarch64-unknown-linux-gnu`), running `diagnose --json`, registering the `.vrmanifest`, and verifying overlay operation on a real Steam Frame.

## License

Licensed under the [MIT License](LICENSE).
See [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) for bundled font and dependency license notices.
