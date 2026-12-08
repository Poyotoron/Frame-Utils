#![deny(unsafe_code)]

//! 起動モード、環境診断、マニフェスト操作を受け付ける。

mod host_desktop;
#[allow(unsafe_code)]
mod host_overlay;

use clap::{Parser, Subcommand, ValueEnum};
use fu_core::{
    i18n::{AppConfig, Language, ThemeChoice},
    paths::{project_dirs, PathOverrides, ResolvedPaths},
    schema::Schema,
    settings::{SettingKey, SettingValue, ValueType},
    traits::{BackendKind, CapabilityId, SettingsBackend, SystemBackend},
};
use fu_ui::ScreenData;
use serde_json::json;
use std::{
    path::{Path, PathBuf},
    process::ExitCode,
};

#[derive(Clone, Copy, Debug, Default, ValueEnum)]
pub enum Mode {
    #[default]
    Auto,
    Overlay,
    Desktop,
}

/// OpenVR の `VRApplication_Overlay`。
const VR_APPLICATION_OVERLAY: i32 = 2;
/// OpenVR の `VRApplication_Background`。
const VR_APPLICATION_BACKGROUND: i32 = 3;

/// 起動モードごとに、OpenVR へ接続するときのアプリケーション種別を返す。
pub fn application_type_for_mode(mode: Mode) -> i32 {
    match mode {
        Mode::Auto | Mode::Overlay => VR_APPLICATION_OVERLAY,
        Mode::Desktop => VR_APPLICATION_BACKGROUND,
    }
}

/// 診断とマニフェスト操作のコマンドで使うアプリケーション種別を返す。
pub fn application_type_for_command() -> i32 {
    VR_APPLICATION_BACKGROUND
}
#[derive(Clone, Copy, Debug, ValueEnum)]
enum LangArg {
    En,
    Ja,
}
impl From<LangArg> for Language {
    fn from(v: LangArg) -> Self {
        match v {
            LangArg::En => Self::En,
            LangArg::Ja => Self::Ja,
        }
    }
}
#[derive(Clone, Copy, Debug, ValueEnum)]
enum ThemeArg {
    Dark,
    Light,
}
impl From<ThemeArg> for ThemeChoice {
    fn from(v: ThemeArg) -> Self {
        match v {
            ThemeArg::Dark => Self::Dark,
            ThemeArg::Light => Self::Light,
        }
    }
}

#[derive(Parser)]
#[command(version)]
struct Cli {
    #[arg(long, value_enum, default_value_t = Mode::Auto)]
    mode: Mode,
    #[arg(long)]
    mock: bool,
    #[arg(long, value_enum)]
    lang: Option<LangArg>,
    #[arg(long, value_enum)]
    theme: Option<ThemeArg>,
    #[arg(long)]
    openvr_lib: Option<PathBuf>,
    #[arg(long)]
    vrpath: Option<PathBuf>,
    #[arg(long)]
    steamvr_settings: Option<PathBuf>,
    #[arg(long)]
    vrpreferences: Option<PathBuf>,
    #[arg(long)]
    deckard_dir: Option<PathBuf>,
    #[arg(long)]
    steam_logs: Option<PathBuf>,
    #[command(subcommand)]
    command: Option<Command>,
}

struct UnavailableSettings {
    reason: String,
}
impl SettingsBackend for UnavailableSettings {
    fn kind(&self) -> BackendKind {
        BackendKind::File
    }
    fn get(&self, _key: &SettingKey, _ty: ValueType) -> anyhow::Result<Option<SettingValue>> {
        anyhow::bail!("{}", self.reason)
    }
    fn set(&mut self, _key: &SettingKey, _value: &SettingValue) -> anyhow::Result<()> {
        anyhow::bail!("{}", self.reason)
    }
    fn remove(&mut self, _key: &SettingKey) -> anyhow::Result<()> {
        anyhow::bail!("{}", self.reason)
    }
    fn flush(&mut self) -> anyhow::Result<()> {
        anyhow::bail!("{}", self.reason)
    }
}
#[derive(Subcommand)]
enum Command {
    RegisterManifest {
        #[arg(long)]
        autolaunch: bool,
    },
    UnregisterManifest,
    Diagnose {
        #[arg(long)]
        json: bool,
    },
}

fn manifest_path(data_dir: &Path) -> PathBuf {
    data_dir.join("manifest/poyo-frame-utils.vrmanifest")
}
fn manifest_data_dir(default_data_dir: &Path) -> PathBuf {
    if cfg!(target_os = "linux") && std::env::var_os("FLATPAK_ID").is_some() {
        if let Some(home) = std::env::var_os("HOME") {
            let home = PathBuf::from(home);
            if home.is_dir() {
                return home.join(".local/share/poyo-frame-utils");
            }
        }
    }
    default_data_dir.to_path_buf()
}
fn fixture_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../fixtures")
}
#[cfg(windows)]
#[allow(unsafe_code)]
fn windows_locale() -> Option<String> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        #[link_name = "GetUserDefaultLocaleName"]
        fn get_user_default_locale_name(locale_name: *mut u16, length: i32) -> i32;
    }
    let mut name = [0u16; 85];
    // SAFETY: name は書き込み可能な 85 要素の配列であり、API に同じ長さを渡す。
    let length = unsafe { get_user_default_locale_name(name.as_mut_ptr(), name.len() as i32) };
    if length <= 1 || length as usize > name.len() {
        None
    } else {
        Some(String::from_utf16_lossy(&name[..length as usize - 1]))
    }
}
#[cfg(not(windows))]
fn windows_locale() -> Option<String> {
    None
}
fn manifest_status_path(data_dir: &Path) -> PathBuf {
    data_dir.join("manifest/status.json")
}
fn write_manifest_status(
    data_dir: &Path,
    registered: bool,
    error: Option<&str>,
) -> anyhow::Result<()> {
    std::fs::create_dir_all(data_dir.join("manifest"))?;
    std::fs::write(
        manifest_status_path(data_dir),
        serde_json::to_vec_pretty(&json!({"registered":registered,"error":error}))?,
    )?;
    Ok(())
}
fn build_manifest_json(executable: &Path, flatpak_id: Option<&str>) -> serde_json::Value {
    let binary_key = if cfg!(windows) {
        "binary_path_windows"
    } else {
        "binary_path_linux"
    };
    let mut application = json!({
        "app_key":"poyo.frameutils",
        "is_dashboard_overlay":true,"launch_type":"binary",
        "strings":{"en_us":{"name":"Poyo's Frame Utils"},"ja_jp":{"name":"Poyo's Frame Utils"}}
    });
    let path = executable.to_string_lossy();
    let path = if let Some(rest) = path.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else {
        path.strip_prefix(r"\\?\").unwrap_or(&path).to_owned()
    };
    if let Some(id) = flatpak_id {
        application["binary_path_linux"] = json!("/usr/bin/flatpak");
        application["binary_path_linux_arm"] = json!("/usr/bin/flatpak");
        application["arguments"] = json!(format!("run {id}"));
        application["arguments_linux_arm"] = json!(format!("run {id}"));
    } else {
        application[binary_key] = json!(path);
        if cfg!(target_os = "linux") {
            application["binary_path_linux_arm"] = json!(path);
        }
    }
    json!({"source":"builtin","applications":[application]})
}
fn write_manifest(path: &Path) -> anyhow::Result<()> {
    std::fs::create_dir_all(
        path.parent()
            .ok_or_else(|| anyhow::anyhow!("invalid manifest path"))?,
    )?;
    std::fs::write(
        path,
        serde_json::to_vec_pretty(&build_manifest_json(
            &std::env::current_exe()?,
            std::env::var("FLATPAK_ID").ok().as_deref(),
        ))?,
    )?;
    Ok(())
}

/// プロパティが属するインターフェース名を、最初に現れた順に重複なく並べる。
fn unique_interfaces(properties: &[fu_system::PropertyInfo]) -> Vec<String> {
    let mut interfaces: Vec<String> = Vec::new();
    for property in properties {
        if !interfaces.contains(&property.interface) {
            interfaces.push(property.interface.clone());
        }
    }
    interfaces
}

fn diagnose_report(paths: &ResolvedPaths, data_dir: &Path) -> serde_json::Value {
    let (hwmon, power_supply, backlight) = fu_system::sysfs_counts(Path::new("/"));
    let leds = fu_system::led_backlight_count(Path::new("/"));
    let deckard = paths
        .deckard_dir
        .resolved
        .as_deref()
        .and_then(|dir| fu_system::deckard_info(dir).0);
    let schema = paths
        .runtime
        .resolved
        .as_deref()
        .and_then(|runtime| Schema::scan(runtime, None).ok())
        .unwrap_or_default();
    let manifest = manifest_path(&manifest_data_dir(data_dir));
    let manifest_status: serde_json::Value = std::fs::read(manifest_status_path(data_dir))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_else(|| json!({"registered":false,"error":"registration status unavailable"}));
    let library = fu_openvr::OpenVr::open_with_runtimes(
        paths.openvr_lib.resolved.as_deref(),
        &paths.runtime.candidates_checked,
        application_type_for_command(),
    );
    let (lib_path, init_error, interfaces) = match library {
        Ok(runtime) => (
            Some(runtime.path.to_string_lossy().into_owned()),
            None,
            runtime
                .interface_status()
                .into_iter()
                .collect::<std::collections::BTreeMap<_, _>>(),
        ),
        Err(error) => (
            None,
            Some(error.to_string()),
            fu_openvr::versions::ALL
                .iter()
                .map(|(name, _)| (*name, false))
                .collect(),
        ),
    };
    let searched_paths: Vec<_> = fu_openvr::OpenVr::candidate_paths_with_runtime(
        paths.openvr_lib.resolved.as_deref(),
        paths.runtime.resolved.as_deref(),
    )
    .iter()
    .map(|path| path.to_string_lossy().into_owned())
    .collect();
    let mut system = fu_system::System::new(
        paths.deckard_dir.resolved.clone().unwrap_or_default(),
        paths.steam_logs.resolved.clone().unwrap_or_default(),
    );
    system.probe_manager();
    let device_model = system
        .read(&CapabilityId(
            "com.steampowered.SteamOSManager1.Manager2.DeviceModel".into(),
        ))
        .ok()
        .map(|value| match value {
            fu_core::traits::CapValue::Text(value) => value,
            value => format!("{value:?}"),
        });
    let manager_interfaces = unique_interfaces(&system.properties);
    let report = json!({
        "openvr":{"searched_paths":searched_paths,"lib_path":lib_path,"init_error":init_error,"interfaces":interfaces,"help":"--openvr-lib / FRAME_UTILS_OPENVR_LIB / docs/building-openvr-api-aarch64.md"},
        "paths":paths,
        "schema":{"files_scanned":schema.files_scanned,"key_count":schema.entries.len()},
        "manifest":{"path":manifest,"registered":manifest_status["registered"],"error":manifest_status["error"]},
        "steamos_manager":{"bus":system.bus,"interfaces":manager_interfaces,"device_model":device_model},
        "sysfs":{"hwmon":hwmon,"power_supply":power_supply,"backlight":backlight,"leds":leds},
        "deckard":{"version":deckard},
    });
    report
}
fn diagnose(paths: &ResolvedPaths, data_dir: &Path, json_output: bool) {
    let report = diagnose_report(paths, data_dir);
    if json_output {
        println!(
            "{}",
            serde_json::to_string_pretty(&report).unwrap_or_default()
        );
    } else {
        println!("{report:#}");
    }
}

/// 起動時に一度だけ調べた端末機能から画面の初期データを作る。機能の現在値は画面側が別スレッドで読み込む。
fn screen_data(
    mock: bool,
    paths: &ResolvedPaths,
    data_dir: &Path,
    config_dir: &Path,
    openvr_path: Option<&Path>,
    system: &dyn SystemBackend,
) -> ScreenData {
    let mut data = ScreenData::default();
    if !mock {
        for (name, resolution) in paths.as_map() {
            let missing = match name {
                "openvr_lib" => openvr_path.is_none(),
                "vrpreferences" => resolution
                    .resolved
                    .as_ref()
                    .is_some_and(|path| !path.exists()),
                _ => resolution
                    .resolved
                    .as_ref()
                    .is_none_or(|path| !path.exists()),
            };
            if missing {
                let checked_paths =
                    if name == "openvr_lib" && resolution.candidates_checked.is_empty() {
                        fu_openvr::OpenVr::candidate_paths_with_runtimes(
                            resolution.resolved.as_deref(),
                            &paths.runtime.candidates_checked,
                        )
                    } else {
                        resolution.candidates_checked.clone()
                    };
                data.missing_paths.push(format!(
                    "{name}: not found; checked: {}; override with --{} or FRAME_UTILS_{}",
                    checked_paths
                        .iter()
                        .map(|path| path.display().to_string())
                        .collect::<Vec<_>>()
                        .join(", "),
                    name.replace('_', "-"),
                    name.to_ascii_uppercase()
                ));
            }
        }
    }
    data.preferences_path = if mock {
        None
    } else {
        paths.vrpreferences.resolved.clone()
    };
    data.data_dir = Some(data_dir.to_path_buf());
    let preferences = if mock {
        Some(include_str!("../../fixtures/vrpreferences.json").to_owned())
    } else {
        paths
            .vrpreferences
            .resolved
            .as_deref()
            .and_then(|path| std::fs::read_to_string(path).ok())
    };
    data.preferences_text = preferences.clone();
    if let Some(text) = preferences {
        if let Ok(document) = fu_core::vrsettings::PreferencesDocument::parse(&text) {
            for app in document.applications() {
                for key in [
                    "preferResolution",
                    "preferMinRefreshRate",
                    "preferMotionSmoothingMode",
                ] {
                    if let Some(value) = document.get(&app, key) {
                        data.preferences.push((app.clone(), key.into(), value));
                    }
                }
            }
        }
    }
    data.capabilities = system
        .capabilities()
        .into_iter()
        .map(|cap| (cap.id.0, String::new(), cap.writable))
        .collect();
    data.telemetry = system.telemetry().values;
    data.system = system.system_info().values;
    for source in system.log_sources() {
        if let Ok(text) = fu_system::tail_log(&source.path, None) {
            data.logs.push((source.name.clone(), text));
        }
        data.log_sources.push(source);
    }
    let preset_dir = if mock {
        fixture_root().join("presets")
    } else {
        config_dir.join("presets")
    };
    data.preset_dir = Some(preset_dir.clone());
    data.preset_writable = !mock;
    if let Ok(entries) = std::fs::read_dir(preset_dir) {
        data.presets = entries
            .flatten()
            .filter_map(|entry| entry.file_name().to_str().map(str::to_owned))
            .collect();
    }
    if let Some(target) = paths.steamvr_settings.resolved.as_deref().filter(|_| !mock) {
        data.settings_path = Some(target.to_path_buf());
        if let Ok(entries) = fu_core::backup::BackupStore::new(data_dir).entries(target) {
            data.backups = entries
                .iter()
                .map(|entry| format!("{}: {}", entry.file, entry.reason))
                .collect();
            data.backup_entries = entries;
        }
    }
    data.system.push((
        "SteamVR runtime".into(),
        paths
            .runtime
            .resolved
            .as_ref()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| "not found".into()),
    ));
    data.system.push((
        "OpenVR".into(),
        if mock {
            "mock".into()
        } else if let Some(path) = openvr_path {
            if path.is_absolute() {
                path.display().to_string()
            } else {
                format!("OS loader: {}", path.display())
            }
        } else if let Some(path) = paths.openvr_lib.resolved.as_ref() {
            path.display().to_string()
        } else {
            "default loader search".into()
        },
    ));
    data
}

/// 端末機能のバックエンドを作り、実機では steamos-manager を一度だけ調べる。
fn system_backend(mock: bool, paths: &ResolvedPaths) -> Box<dyn SystemBackend> {
    if mock {
        Box::new(fu_mock::MockSystem::from_fixture(&fixture_root()).unwrap_or_default())
    } else {
        let mut system = fu_system::System::new(
            paths.deckard_dir.resolved.clone().unwrap_or_default(),
            paths.steam_logs.resolved.clone().unwrap_or_default(),
        );
        system.probe_manager();
        Box::new(system)
    }
}

fn settings_backend(
    mock: bool,
    runtime: Option<fu_openvr::SharedOpenVr>,
    path: Option<PathBuf>,
    data_dir: &Path,
) -> anyhow::Result<(Box<dyn SettingsBackend>, Option<String>)> {
    if mock {
        return Ok((
            Box::new(fu_mock::MockSettings::from_fixture(include_str!(
                "../../fixtures/steamvr.vrsettings"
            ))?),
            None,
        ));
    }
    if let Some(runtime) = runtime {
        return Ok((Box::new(runtime), None));
    }
    if let Some(path) = path {
        return Ok(
            match fu_core::vrsettings::FileSettings::open(path, data_dir) {
                Ok(file) => (Box::new(file), None),
                Err(error) => {
                    let reason =
                        format!("steamvr.vrsettings could not be opened or parsed: {error}");
                    (
                        Box::new(UnavailableSettings {
                            reason: reason.clone(),
                        }),
                        Some(reason),
                    )
                }
            },
        );
    }
    let reason = "steamvr.vrsettings not found".to_owned();
    Ok((
        Box::new(UnavailableSettings {
            reason: reason.clone(),
        }),
        Some(reason),
    ))
}

fn run() -> anyhow::Result<()> {
    let cli = Cli::parse();
    if cli.mock && !fixture_root().is_dir() {
        anyhow::bail!("mock fixtures not found at {}", fixture_root().display());
    }
    let dirs = project_dirs().ok_or_else(|| anyhow::anyhow!("user directories unavailable"))?;
    let config_path = dirs.config_dir().join("config.toml");
    let config = AppConfig::load(&config_path);
    let overrides = PathOverrides {
        openvr_lib: cli.openvr_lib,
        vrpath: cli.vrpath,
        steamvr_settings: cli.steamvr_settings,
        vrpreferences: cli.vrpreferences,
        deckard_dir: cli.deckard_dir,
        steam_logs: cli.steam_logs,
    };
    let paths = ResolvedPaths::resolve(&overrides, &config);
    let data_dir = dirs.data_dir();
    match cli.command {
        Some(Command::Diagnose { json }) => {
            diagnose(&paths, data_dir, json);
            return Ok(());
        }
        Some(Command::RegisterManifest { autolaunch }) => {
            let path = manifest_path(&manifest_data_dir(data_dir));
            write_manifest(&path)?;
            let result = fu_openvr::OpenVr::open_with_runtimes(
                paths.openvr_lib.resolved.as_deref(),
                &paths.runtime.candidates_checked,
                application_type_for_command(),
            )
            .and_then(|runtime| runtime.add_manifest(&path, autolaunch));
            write_manifest_status(
                data_dir,
                result.is_ok(),
                result
                    .as_ref()
                    .err()
                    .map(|error| error.to_string())
                    .as_deref(),
            )?;
            result?;
            println!("registered: {}", path.display());
            return Ok(());
        }
        Some(Command::UnregisterManifest) => {
            let path = manifest_path(&manifest_data_dir(data_dir));
            let result = fu_openvr::OpenVr::open_with_runtimes(
                paths.openvr_lib.resolved.as_deref(),
                &paths.runtime.candidates_checked,
                application_type_for_command(),
            )
            .and_then(|runtime| runtime.remove_manifest(&path));
            write_manifest_status(
                data_dir,
                false,
                result
                    .as_ref()
                    .err()
                    .map(|error| error.to_string())
                    .as_deref(),
            )?;
            result?;
            println!("unregistered: {}", path.display());
            return Ok(());
        }
        None => {}
    }
    let os_locale = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .find_map(|name| std::env::var(name).ok().filter(|value| !value.is_empty()))
        .or_else(windows_locale);
    let lang = Language::choose(
        cli.lang.map(Into::into),
        config.ui.lang,
        os_locale.as_deref(),
    );
    let theme: fu_ui::ThemeMode =
        ThemeChoice::choose(cli.theme.map(Into::into), config.ui.theme).into();
    let runtime = if cli.mock {
        None
    } else {
        // オーバーレイを表示するモードは種別 2（Overlay）で接続する。
        // デスクトップ表示と管理コマンドは種別 3（Background）で接続し、SteamVR が起動していなければ起動させずに失敗させる。
        // デスクトップ表示で接続できたときは OpenVR 経由で設定を変え、SteamVR の実行中に steamvr.vrsettings を直接上書きしない。
        Some(fu_openvr::OpenVr::open_with_runtimes(
            paths.openvr_lib.resolved.as_deref(),
            &paths.runtime.candidates_checked,
            application_type_for_mode(cli.mode),
        ))
    };
    let openvr_error = runtime
        .as_ref()
        .and_then(|result| result.as_ref().err().map(ToString::to_string))
        .map(|error| {
            if matches!(cli.mode, Mode::Desktop) {
                format!("OpenVR unavailable, editing steamvr.vrsettings directly: {error}")
            } else {
                error
            }
        });
    let shared_runtime = runtime
        .and_then(Result::ok)
        .map(fu_openvr::SharedOpenVr::new);
    let (backend, mut settings_error) = settings_backend(
        cli.mock,
        shared_runtime.clone(),
        paths.steamvr_settings.resolved.clone(),
        data_dir,
    )?;
    let user_settings = if cli.mock {
        None
    } else if let Some(path) = paths.steamvr_settings.resolved.as_deref() {
        match std::fs::read_to_string(path)
            .map_err(anyhow::Error::from)
            .and_then(|text| fu_core::schema::parse_tolerant(&text))
        {
            Ok(value) => Some(value),
            Err(error) => {
                let reason = format!("steamvr.vrsettings could not be opened or parsed: {error}");
                if settings_error.is_none() {
                    settings_error = Some(reason);
                }
                None
            }
        }
    } else {
        None
    };
    let schema = if cli.mock {
        let user =
            fu_core::schema::parse_tolerant(include_str!("../../fixtures/steamvr.vrsettings"))?;
        Schema::scan(&fixture_root().join("runtime"), Some(&user))?
    } else {
        paths
            .runtime
            .resolved
            .as_deref()
            .and_then(|path| Schema::scan(path, user_settings.as_ref()).ok())
            .unwrap_or_default()
    };
    let mut banner = openvr_error.map(|error| {
        if error.contains("--openvr-lib") {
            error
        } else {
            format!("{error}; --openvr-lib / FRAME_UTILS_OPENVR_LIB; docs/building-openvr-api-aarch64.md")
        }
    });
    if let Some(error) = settings_error {
        banner = Some(match banner {
            Some(existing) => format!("{existing}; {error}"),
            None => error,
        });
    }
    let loaded_path = shared_runtime
        .as_ref()
        .and_then(|runtime| runtime.0.lock().ok().map(|openvr| openvr.path.clone()));
    if matches!(cli.mode, Mode::Overlay) && banner.is_some() {
        anyhow::bail!("{}", banner.unwrap_or_default());
    }
    let mut system = Some(system_backend(cli.mock, &paths));
    let data = screen_data(
        cli.mock,
        &paths,
        data_dir,
        dirs.config_dir(),
        loaded_path.as_deref(),
        system.as_deref().expect("system backend was just created"),
    );
    if !cli.mock && !matches!(cli.mode, Mode::Desktop) {
        if let Some(runtime) = shared_runtime {
            match host_overlay::run(
                runtime,
                schema.clone(),
                config_path.clone(),
                config.clone(),
                lang,
                theme,
                data.clone(),
                &mut system,
            ) {
                Ok(()) => return Ok(()),
                Err(error) if matches!(cli.mode, Mode::Overlay) => return Err(error),
                Err(error) => {
                    banner = Some(format!("GL overlay unavailable: {error}; desktop fallback"))
                }
            }
        }
    }
    host_desktop::run(
        backend,
        schema,
        config_path,
        config,
        lang,
        theme,
        banner,
        data,
        system.unwrap_or_else(|| system_backend(cli.mock, &paths)),
    )
}

fn main() -> ExitCode {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "warn".into()),
        )
        .try_init();
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error:#}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn manifest_has_absolute_binary_path() {
        let executable = std::env::current_exe().unwrap();
        let value = build_manifest_json(&executable, None);
        let key = if cfg!(windows) {
            "binary_path_windows"
        } else {
            "binary_path_linux"
        };
        assert_eq!(value["applications"][0][key].as_str(), executable.to_str());
        if cfg!(target_os = "linux") {
            assert_eq!(
                value["applications"][0]["binary_path_linux_arm"].as_str(),
                executable.to_str()
            );
        }
    }
    #[test]
    fn flatpak_manifest_launches_host_command() {
        let application = &build_manifest_json(
            Path::new("/app/bin/poyo-frame-utils"),
            Some("io.github.poyotoron.FrameUtils"),
        )["applications"][0];
        assert_eq!(application["binary_path_linux"], "/usr/bin/flatpak");
        assert_eq!(application["binary_path_linux_arm"], "/usr/bin/flatpak");
        assert_eq!(
            application["arguments"],
            "run io.github.poyotoron.FrameUtils"
        );
        assert_eq!(
            application["arguments_linux_arm"],
            "run io.github.poyotoron.FrameUtils"
        );
    }
    #[test]
    fn manifest_strips_windows_verbatim_prefix() {
        let value = build_manifest_json(Path::new(r"\\?\C:\frame-utils.exe"), None);
        assert_eq!(
            value["applications"][0][if cfg!(windows) {
                "binary_path_windows"
            } else {
                "binary_path_linux"
            }],
            r"C:\frame-utils.exe"
        );
        let unc = build_manifest_json(Path::new(r"\\?\UNC\server\share\frame-utils.exe"), None);
        assert_eq!(
            unc["applications"][0][if cfg!(windows) {
                "binary_path_windows"
            } else {
                "binary_path_linux"
            }],
            r"\\server\share\frame-utils.exe"
        );
    }
    #[test]
    fn application_type_matches_mode() {
        assert_eq!(application_type_for_mode(Mode::Auto), 2);
        assert_eq!(application_type_for_mode(Mode::Overlay), 2);
        assert_eq!(application_type_for_mode(Mode::Desktop), 3);
        assert_eq!(application_type_for_command(), 3);
    }
    #[test]
    fn diagnose_interfaces_are_unique_and_ordered() {
        let properties =
            fu_system::parse_introspection(include_str!("../../fixtures/manager.xml")).unwrap();
        let interfaces = unique_interfaces(&properties);
        assert_eq!(interfaces.len(), 12);
        assert_eq!(
            interfaces.first().map(String::as_str),
            Some("com.steampowered.SteamOSManager1.GpuPerformanceLevel1")
        );
        let mut sorted = interfaces.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), interfaces.len());
    }
    #[test]
    fn mock_screen_data_lists_capabilities_without_reading_values() {
        let temp = tempfile::tempdir().unwrap();
        let mut system = fu_mock::MockSystem::from_fixture(&fixture_root()).unwrap();
        system.delay = std::time::Duration::from_secs(5);
        let start = std::time::Instant::now();
        let data = screen_data(
            true,
            &ResolvedPaths::default(),
            temp.path(),
            temp.path(),
            None,
            &system,
        );
        assert!(start.elapsed() < std::time::Duration::from_secs(1));
        assert_eq!(data.capabilities.len(), 23);
        assert!(data.capabilities.iter().all(|row| row.1.is_empty()));
    }
    #[test]
    fn screen_data_reports_openvr_only_when_library_was_not_loaded() {
        let temp = tempfile::tempdir().unwrap();
        let mut paths = ResolvedPaths::default();
        paths.runtime.candidates_checked = vec![temp.path().join("runtime")];
        let system = fu_mock::MockSystem::default();

        let loaded = screen_data(
            false,
            &paths,
            temp.path(),
            temp.path(),
            Some(Path::new("libopenvr_api.so")),
            &system,
        );
        assert!(!loaded
            .missing_paths
            .iter()
            .any(|warning| warning.starts_with("openvr_lib:")));

        let missing = screen_data(false, &paths, temp.path(), temp.path(), None, &system);
        let warning = missing
            .missing_paths
            .iter()
            .find(|warning| warning.starts_with("openvr_lib: not found"))
            .unwrap();
        let candidates = fu_openvr::OpenVr::candidate_paths_with_runtimes(
            None,
            &paths.runtime.candidates_checked,
        );
        let checked = candidates
            .iter()
            .map(|path| path.display().to_string())
            .collect::<Vec<_>>()
            .join(", ");
        assert!(!checked.is_empty());
        assert!(warning.contains(&format!("checked: {checked};")));
    }
    #[test]
    fn screen_data_reports_only_configured_missing_preferences() {
        let temp = tempfile::tempdir().unwrap();
        let mut paths = ResolvedPaths::default();
        let system = fu_mock::MockSystem::default();

        let unspecified = screen_data(false, &paths, temp.path(), temp.path(), None, &system);
        assert!(unspecified.preferences_path.is_none());
        assert!(!unspecified
            .missing_paths
            .iter()
            .any(|warning| warning.starts_with("vrpreferences:")));

        let missing_path = temp.path().join("missing-vrpreferences.json");
        paths.vrpreferences.resolved = Some(missing_path.clone());
        let configured = screen_data(false, &paths, temp.path(), temp.path(), None, &system);
        assert_eq!(
            configured.preferences_path.as_deref(),
            Some(missing_path.as_path())
        );
        assert!(configured
            .missing_paths
            .iter()
            .any(|warning| warning.starts_with("vrpreferences: not found")));
    }
    #[test]
    fn diagnose_json_has_object_interfaces_and_required_fields() {
        let temp = tempfile::tempdir().unwrap();
        let paths = ResolvedPaths::default();
        let report = diagnose_report(&paths, temp.path());
        for name in ["IVRSystem", "IVRSettings", "IVROverlay", "IVRApplications"] {
            assert!(report["openvr"]["interfaces"][name].is_boolean());
        }
        for field in [
            "paths",
            "schema",
            "manifest",
            "steamos_manager",
            "sysfs",
            "deckard",
        ] {
            assert!(report.get(field).is_some());
        }
    }
    #[test]
    fn mock_overlay_mode_never_writes_the_file_backend() {
        let _overlay = fu_mock::MockOverlay::default();
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("steamvr.vrsettings");
        let original = br#"{"steamvr":{"analogGain":1.0}}"#;
        std::fs::write(&path, original).unwrap();
        let (mut backend, error) =
            settings_backend(true, None, Some(path.clone()), temp.path()).unwrap();
        assert!(error.is_none());
        assert_eq!(backend.kind(), BackendKind::Mock);
        backend
            .set(
                &SettingKey::new("steamvr", "analogGain"),
                &SettingValue::F32(1.5),
            )
            .unwrap();
        backend.flush().unwrap();
        assert_eq!(std::fs::read(path).unwrap(), original);
    }
    #[test]
    fn malformed_settings_file_is_reported_without_mock_fallback() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("steamvr.vrsettings");
        std::fs::write(&path, "{").unwrap();
        let (mut backend, error) = settings_backend(false, None, Some(path), temp.path()).unwrap();
        assert_eq!(backend.kind(), BackendKind::File);
        assert!(error.unwrap().contains("could not be opened or parsed"));
        assert!(backend
            .set(
                &SettingKey::new("steamvr", "analogGain"),
                &SettingValue::F32(1.0)
            )
            .is_err());
    }
}
