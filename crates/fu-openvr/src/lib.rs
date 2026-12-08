//! OpenVR の動的ロードと C 関数テーブルの安全な境界を扱う。

use fu_core::{
    settings::{SettingKey, SettingValue, ValueType},
    traits::{BackendKind, OverlayBackend, OverlayEvent, OverlayFrame, Result, SettingsBackend},
};
use libloading::Library;
use std::{
    ffi::{c_char, c_void, CStr, CString},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

/// OpenVR SDK 1.2.10 の関数テーブル版をまとめる。
pub mod versions {
    pub const SYSTEM: &str = "IVRSystem_019";
    pub const SETTINGS: &str = "IVRSettings_002";
    pub const OVERLAY: &str = "IVROverlay_019";
    pub const APPLICATIONS: &str = "IVRApplications_006";
    pub const ALL: [(&str, &str); 4] = [
        ("IVRSystem", SYSTEM),
        ("IVRSettings", SETTINGS),
        ("IVROverlay", OVERLAY),
        ("IVRApplications", APPLICATIONS),
    ];
}

/// `VROverlayFlags_SendVRSmoothScrollEvents`。`SetOverlayFlag` にはビット値ではなく列挙値を渡す。
/// 段階スクロール（列挙値 6）はスティック操作のたびにコントローラーが振動するため有効にしない。
const FLAG_SEND_VR_SMOOTH_SCROLL_EVENTS: i32 = 17;
/// ダッシュボード上のパネル幅。既定の 1 m では文字が小さいため 2.5 m に広げる。
const DASHBOARD_WIDTH_METERS: f32 = 2.5;

type Init = unsafe extern "system" fn(*mut i32, i32, *const c_char) -> u32;
type Shutdown = unsafe extern "system" fn();
type VersionValid = unsafe extern "system" fn(*const c_char) -> bool;
type GetInterface = unsafe extern "system" fn(*const c_char, *mut i32) -> *mut c_void;
type ErrorDescription = unsafe extern "system" fn(i32) -> *const c_char;
type RuntimeInstalled = unsafe extern "system" fn() -> bool;

#[repr(C)]
pub(crate) struct SettingsFnTable {
    error_name: unsafe extern "system" fn(i32) -> *const c_char,
    sync: unsafe extern "system" fn(bool, *mut i32) -> bool,
    set_bool: unsafe extern "system" fn(*const c_char, *const c_char, bool, *mut i32),
    set_i32: unsafe extern "system" fn(*const c_char, *const c_char, i32, *mut i32),
    set_f32: unsafe extern "system" fn(*const c_char, *const c_char, f32, *mut i32),
    set_string: unsafe extern "system" fn(*const c_char, *const c_char, *const c_char, *mut i32),
    get_bool: unsafe extern "system" fn(*const c_char, *const c_char, *mut i32) -> bool,
    get_i32: unsafe extern "system" fn(*const c_char, *const c_char, *mut i32) -> i32,
    get_f32: unsafe extern "system" fn(*const c_char, *const c_char, *mut i32) -> f32,
    get_string: unsafe extern "system" fn(*const c_char, *const c_char, *mut c_char, u32, *mut i32),
    remove_section: unsafe extern "system" fn(*const c_char, *mut i32),
    remove_key: unsafe extern "system" fn(*const c_char, *const c_char, *mut i32),
}

#[repr(C)]
pub(crate) struct SystemFnTable {
    _before_poll_event: [usize; 30],
    poll_next_event: unsafe extern "system" fn(*mut VrEvent, u32) -> bool,
    _before_acknowledge_quit: [usize; 14],
    acknowledge_quit_exiting: unsafe extern "system" fn(),
}

#[repr(C)]
pub(crate) struct ApplicationsFnTable {
    add_manifest: unsafe extern "system" fn(*const c_char, bool) -> i32,
    remove_manifest: unsafe extern "system" fn(*const c_char) -> i32,
    _through_property: [usize; 15],
    set_autolaunch: unsafe extern "system" fn(*const c_char, bool) -> i32,
}

#[repr(C)]
pub(crate) struct Texture {
    pub handle: *mut c_void,
    pub texture_type: i32,
    pub color_space: i32,
}
#[repr(C)]
pub(crate) struct TextureBounds {
    pub u_min: f32,
    pub v_min: f32,
    pub u_max: f32,
    pub v_max: f32,
}
impl TextureBounds {
    /// OpenGL テクスチャをそのままの向きで表示する範囲。コンポジターが GL の向きを補正するため、上下は反転しない。
    pub const NORMAL: Self = Self {
        u_min: 0.0,
        v_min: 0.0,
        u_max: 1.0,
        v_max: 1.0,
    };
}

#[repr(C)]
pub(crate) struct OverlayFnTable {
    _before_flag: [usize; 12],
    set_flag: unsafe extern "system" fn(u64, i32, bool) -> i32,
    _before_width: [usize; 9],
    set_width_in_meters: unsafe extern "system" fn(u64, f32) -> i32,
    _before_bounds: [usize; 5],
    set_bounds: unsafe extern "system" fn(u64, *const TextureBounds) -> i32,
    _before_visibility: [usize; 14],
    is_overlay_visible: unsafe extern "system" fn(u64) -> bool,
    _before_poll: [usize; 1],
    poll_event: unsafe extern "system" fn(u64, *mut VrEvent, u32) -> bool,
    _get_input: usize,
    set_input: unsafe extern "system" fn(u64, i32) -> i32,
    _get_mouse: usize,
    set_mouse: unsafe extern "system" fn(u64, *const [f32; 2]) -> i32,
    _before_texture: [usize; 8],
    set_texture: unsafe extern "system" fn(u64, *const Texture) -> i32,
    _clear_texture: usize,
    set_raw: unsafe extern "system" fn(u64, *const c_void, u32, u32, u32) -> i32,
    _through_texture_size: [usize; 4],
    create_dashboard:
        unsafe extern "system" fn(*const c_char, *const c_char, *mut u64, *mut u64) -> i32,
    is_dashboard_visible: unsafe extern "system" fn() -> bool,
    is_active_dashboard_overlay: unsafe extern "system" fn(u64) -> bool,
    _through_show_keyboard: [usize; 5],
    show_keyboard_for_overlay: unsafe extern "system" fn(
        u64,
        i32,
        i32,
        *const c_char,
        u32,
        *const c_char,
        bool,
        u64,
    ) -> i32,
}

#[cfg_attr(target_os = "linux", repr(C, packed(4)))]
#[cfg_attr(not(target_os = "linux"), repr(C))]
pub struct VrEvent {
    event_type: u32,
    device: u32,
    age: f32,
    data: [u64; 6],
}
impl Default for VrEvent {
    fn default() -> Self {
        Self {
            event_type: 0,
            device: 0,
            age: 0.0,
            data: [0; 6],
        }
    }
}
impl VrEvent {
    fn fields(&self) -> (f32, f32, u32) {
        // SAFETY: Linux 版 VrEvent は packed(4) のため self.data が 8 バイト境界に揃わない場合がある。addr_of! と read_unaligned で非整列な参照を作らずに読み込む。
        let data = unsafe { std::ptr::addr_of!(self.data).read_unaligned() };
        (
            f32::from_bits(data[0] as u32),
            f32::from_bits((data[0] >> 32) as u32),
            data[1] as u32,
        )
    }
    fn keyboard(&self) -> String {
        // SAFETY: Linux 版 VrEvent は packed(4) のため self.data が 8 バイト境界に揃わない場合がある。addr_of! と read_unaligned で非整列な参照を作らずに読み込む。
        let bytes = unsafe { std::ptr::addr_of!(self.data).read_unaligned()[0] }.to_ne_bytes();
        let length = bytes
            .iter()
            .position(|byte| *byte == 0)
            .unwrap_or(bytes.len());
        String::from_utf8_lossy(&bytes[..length]).into_owned()
    }
}

pub struct OpenVr {
    _library: Library,
    shutdown: Shutdown,
    get_interface: GetInterface,
    version_valid: VersionValid,
    settings: Option<usize>,
    system: Option<usize>,
    applications: Option<usize>,
    overlay: Option<usize>,
    overlay_handle: Option<u64>,
    thumbnail_handle: Option<u64>,
    pub path: PathBuf,
}

impl OpenVr {
    pub fn candidate_paths(override_path: Option<&Path>) -> Vec<PathBuf> {
        Self::candidate_paths_with_runtime(override_path, None)
    }
    /// 指定されたランタイム内の ARM64 版も探索候補に加える。
    pub fn candidate_paths_with_runtime(
        override_path: Option<&Path>,
        runtime: Option<&Path>,
    ) -> Vec<PathBuf> {
        let runtimes: Vec<PathBuf> = runtime.into_iter().map(Path::to_path_buf).collect();
        Self::candidate_paths_with_runtimes(override_path, &runtimes)
    }
    /// ランタイム候補ごとに ARM64 版 OpenVR ライブラリを探索する。
    pub fn candidate_paths_with_runtimes(
        override_path: Option<&Path>,
        runtimes: &[PathBuf],
    ) -> Vec<PathBuf> {
        let filename = if cfg!(windows) {
            "openvr_api.dll"
        } else {
            "libopenvr_api.so"
        };
        let mut candidates = Vec::new();
        if let Some(path) = override_path {
            candidates.push(path.to_path_buf());
            return candidates;
        }
        if cfg!(target_os = "linux") {
            for runtime in runtimes {
                candidates.push(runtime.join("bin/linuxarm64/libopenvr_api.so"));
            }
        }
        if let Some(parent) = std::env::current_exe()
            .ok()
            .and_then(|path| path.parent().map(Path::to_path_buf))
        {
            candidates.push(parent.join(filename));
        }
        candidates.push(PathBuf::from(filename));
        candidates
    }
    pub fn open(override_path: Option<&Path>) -> Result<Self> {
        Self::open_with_type(override_path, 3)
    }
    /// 指定したアプリケーション種別で OpenVR を初期化する。
    pub fn open_with_type(override_path: Option<&Path>, application_type: i32) -> Result<Self> {
        Self::open_with_runtime(override_path, None, application_type)
    }
    /// 指定されたランタイムを含む候補から OpenVR を初期化する。
    pub fn open_with_runtime(
        override_path: Option<&Path>,
        runtime: Option<&Path>,
        application_type: i32,
    ) -> Result<Self> {
        let runtimes: Vec<PathBuf> = runtime.into_iter().map(Path::to_path_buf).collect();
        Self::open_with_runtimes(override_path, &runtimes, application_type)
    }
    /// 複数のランタイム候補から指定したアプリケーション種別で OpenVR を初期化する。
    pub fn open_with_runtimes(
        override_path: Option<&Path>,
        runtimes: &[PathBuf],
        application_type: i32,
    ) -> Result<Self> {
        let candidates = Self::candidate_paths_with_runtimes(override_path, runtimes);
        let mut failures = Vec::new();
        for path in candidates {
            // SAFETY: Library はこの構造体が保持し、シンボルの使用中は解放されない。
            let library = match unsafe { Library::new(&path) } {
                Ok(library) => library,
                Err(error) => {
                    failures.push(format!("{}: {error}", path.display()));
                    continue;
                }
            };
            let loaded_path = path.canonicalize().unwrap_or(path);
            return Self::from_library(library, loaded_path, application_type);
        }
        anyhow::bail!("OpenVR library not found: {}; use --openvr-lib or FRAME_UTILS_OPENVR_LIB; see docs/building-openvr-api-aarch64.md", failures.join("; "))
    }
    fn from_library(library: Library, path: PathBuf, application_type: i32) -> Result<Self> {
        // SAFETY: 各シンボル名と関数型は OpenVR の C ABI に対応する。
        unsafe {
            let init: Init = *library.get(b"VR_InitInternal2\0")?;
            let shutdown: Shutdown = *library.get(b"VR_ShutdownInternal\0")?;
            let version_valid: VersionValid = *library.get(b"VR_IsInterfaceVersionValid\0")?;
            let get_interface: GetInterface = *library.get(b"VR_GetGenericInterface\0")?;
            let error_description: ErrorDescription =
                *library.get(b"VR_GetVRInitErrorAsEnglishDescription\0")?;
            let runtime_installed: RuntimeInstalled = *library.get(b"VR_IsRuntimeInstalled\0")?;
            if !runtime_installed() {
                anyhow::bail!("OpenVR runtime is not installed");
            }
            let mut error = 0;
            // オーバーレイ表示だけ種別 2 を使い、診断や登録では不要な SteamVR 起動を避けるため種別 3 を使う。
            init(&mut error, application_type, std::ptr::null());
            if error != 0 {
                let description = error_description(error);
                let message = if description.is_null() {
                    format!("error {error}")
                } else {
                    CStr::from_ptr(description).to_string_lossy().into_owned()
                };
                anyhow::bail!("OpenVR initialization failed: {message}");
            }
            let mut client = Self {
                _library: library,
                shutdown,
                get_interface,
                version_valid,
                settings: None,
                system: None,
                applications: None,
                overlay: None,
                overlay_handle: None,
                thumbnail_handle: None,
                path,
            };
            if client.interface(versions::SYSTEM).is_none() {
                anyhow::bail!("IVRSystem version mismatch");
            }
            client.system = client.interface(versions::SYSTEM).map(|ptr| ptr as usize);
            client.settings = client.interface(versions::SETTINGS).map(|ptr| ptr as usize);
            client.applications = client
                .interface(versions::APPLICATIONS)
                .map(|ptr| ptr as usize);
            client.overlay = client.interface(versions::OVERLAY).map(|ptr| ptr as usize);
            Ok(client)
        }
    }
    fn interface(&self, version: &str) -> Option<*mut c_void> {
        let version = CString::new(version).ok()?;
        // SAFETY: 関数ポインタはロード済みの Library に属し、C 文字列は呼び出し中有効。
        unsafe {
            if !(self.version_valid)(version.as_ptr()) {
                return None;
            }
            let name = CString::new(format!("FnTable:{}", version.to_string_lossy())).ok()?;
            let mut error = 0;
            let table = (self.get_interface)(name.as_ptr(), &mut error);
            (error == 0 && !table.is_null()).then_some(table)
        }
    }
    fn settings(&self) -> Result<&SettingsFnTable> {
        let pointer = self
            .settings
            .ok_or_else(|| anyhow::anyhow!("IVRSettings unavailable"))?;
        // SAFETY: ポインタは有効な FnTable を指し、Library は self が保持する。
        Ok(unsafe { &*(pointer as *const SettingsFnTable) })
    }
    fn system(&self) -> Result<&SystemFnTable> {
        let pointer = self
            .system
            .ok_or_else(|| anyhow::anyhow!("IVRSystem unavailable"))?;
        // SAFETY: pointer は初期化時に検証済みの FnTable を指し、self._library の生存期間中は有効である。
        Ok(unsafe { &*(pointer as *const SystemFnTable) })
    }
    pub fn acknowledge_quit(&self) -> Result<()> {
        let table = self.system()?;
        // SAFETY: table は有効な SystemFnTable であり、呼び出し中は self._library が生存している。
        unsafe {
            (table.acknowledge_quit_exiting)();
        }
        Ok(())
    }
    fn applications(&self) -> Result<&ApplicationsFnTable> {
        let pointer = self
            .applications
            .ok_or_else(|| anyhow::anyhow!("IVRApplications unavailable"))?;
        // SAFETY: ポインタは有効な FnTable を指し、Library は self が保持する。
        Ok(unsafe { &*(pointer as *const ApplicationsFnTable) })
    }
    fn overlay(&self) -> Result<&OverlayFnTable> {
        let pointer = self
            .overlay
            .ok_or_else(|| anyhow::anyhow!("IVROverlay unavailable"))?;
        // SAFETY: ポインタは有効な FnTable を指し、Library は self が保持する。
        Ok(unsafe { &*(pointer as *const OverlayFnTable) })
    }
    pub fn interface_status(&self) -> Vec<(&'static str, bool)> {
        versions::ALL
            .iter()
            .map(|(name, version)| (*name, self.interface(version).is_some()))
            .collect()
    }
    pub fn add_manifest(&self, path: &Path, autolaunch: bool) -> Result<()> {
        let table = self.applications()?;
        let path = CString::new(path.to_string_lossy().as_bytes())?;
        // SAFETY: 引数は呼び出し中有効な C 文字列で、関数テーブルはロード済み。
        let error = unsafe { (table.add_manifest)(path.as_ptr(), false) };
        if error != 0 {
            anyhow::bail!("AddApplicationManifest error {error}");
        }
        if autolaunch {
            let key = CString::new("poyo.frameutils")?;
            // SAFETY: 引数は呼び出し中有効な C 文字列で、関数テーブルはロード済み。
            let error = unsafe { (table.set_autolaunch)(key.as_ptr(), true) };
            if error != 0 {
                anyhow::bail!("SetApplicationAutoLaunch error {error}");
            }
        }
        Ok(())
    }
    pub fn remove_manifest(&self, path: &Path) -> Result<()> {
        let path = CString::new(path.to_string_lossy().as_bytes())?;
        // SAFETY: 引数は呼び出し中有効な C 文字列で、関数テーブルはロード済み。
        let error = unsafe { (self.applications()?.remove_manifest)(path.as_ptr()) };
        if error != 0 {
            anyhow::bail!("RemoveApplicationManifest error {error}");
        }
        Ok(())
    }
}

impl Drop for OpenVr {
    fn drop(&mut self) {
        // SAFETY: 初期化に成功した OpenVR インスタンスの終了関数を呼ぶ。
        unsafe {
            (self.shutdown)();
        }
    }
}

impl SettingsBackend for OpenVr {
    fn kind(&self) -> BackendKind {
        BackendKind::Live
    }
    fn get(&self, key: &SettingKey, ty: ValueType) -> Result<Option<SettingValue>> {
        let table = self.settings()?;
        let section = CString::new(key.section.as_str())?;
        let name = CString::new(key.key.as_str())?;
        let mut error = 0;
        // SAFETY: 文字列と出力バッファは呼び出し中有効で、型は関数テーブルと一致する。
        let value = unsafe {
            match ty {
                ValueType::Bool => SettingValue::Bool((table.get_bool)(
                    section.as_ptr(),
                    name.as_ptr(),
                    &mut error,
                )),
                ValueType::I32 => {
                    SettingValue::I32((table.get_i32)(section.as_ptr(), name.as_ptr(), &mut error))
                }
                ValueType::F32 => {
                    SettingValue::F32((table.get_f32)(section.as_ptr(), name.as_ptr(), &mut error))
                }
                ValueType::String => {
                    let mut buffer = vec![0 as c_char; 32768];
                    (table.get_string)(
                        section.as_ptr(),
                        name.as_ptr(),
                        buffer.as_mut_ptr(),
                        buffer.len() as u32,
                        &mut error,
                    );
                    SettingValue::String(
                        CStr::from_ptr(buffer.as_ptr())
                            .to_string_lossy()
                            .into_owned(),
                    )
                }
            }
        };
        if error == 5 {
            return Ok(None);
        }
        if error != 0 {
            anyhow::bail!("IVRSettings get error {error}");
        }
        Ok(Some(value))
    }
    fn set(&mut self, key: &SettingKey, value: &SettingValue) -> Result<()> {
        let table = self.settings()?;
        let section = CString::new(key.section.as_str())?;
        let name = CString::new(key.key.as_str())?;
        let mut error = 0;
        // SAFETY: 文字列は呼び出し中有効で、値の型は対応する関数と一致する。
        unsafe {
            match value {
                SettingValue::Bool(v) => {
                    (table.set_bool)(section.as_ptr(), name.as_ptr(), *v, &mut error)
                }
                SettingValue::I32(v) => {
                    (table.set_i32)(section.as_ptr(), name.as_ptr(), *v, &mut error)
                }
                SettingValue::F32(v) => {
                    (table.set_f32)(section.as_ptr(), name.as_ptr(), *v, &mut error)
                }
                SettingValue::String(v) => (table.set_string)(
                    section.as_ptr(),
                    name.as_ptr(),
                    CString::new(v.as_str())?.as_ptr(),
                    &mut error,
                ),
            }
        }
        if error != 0 {
            anyhow::bail!("IVRSettings set error {error}");
        }
        Ok(())
    }
    fn remove(&mut self, key: &SettingKey) -> Result<()> {
        let section = CString::new(key.section.as_str())?;
        let name = CString::new(key.key.as_str())?;
        let mut error = 0;
        // SAFETY: 文字列とエラー出力は呼び出し中有効。
        unsafe {
            (self.settings()?.remove_key)(section.as_ptr(), name.as_ptr(), &mut error);
        }
        if error != 0 {
            anyhow::bail!("IVRSettings remove error {error}");
        }
        Ok(())
    }
    fn flush(&mut self) -> Result<()> {
        let mut error = 0;
        // SAFETY: エラー出力は呼び出し中有効。
        unsafe {
            (self.settings()?.sync)(true, &mut error);
        }
        if error != 0 {
            anyhow::bail!("IVRSettings sync error {error}");
        }
        Ok(())
    }
}

impl OverlayBackend for OpenVr {
    fn acknowledge_quit(&mut self) -> Result<()> {
        OpenVr::acknowledge_quit(self)
    }
    fn create_dashboard(&mut self, key: &str, name: &str, size_px: (u32, u32)) -> Result<()> {
        let table = self.overlay()?;
        let key = CString::new(key)?;
        let name = CString::new(name)?;
        let mut handle = 0;
        let mut thumbnail = 0;
        // SAFETY: 関数テーブルと C 文字列は呼び出し中有効で、ハンドル出力先も有効。
        let error = unsafe {
            (table.create_dashboard)(key.as_ptr(), name.as_ptr(), &mut handle, &mut thumbnail)
        };
        if error != 0 {
            anyhow::bail!("CreateDashboardOverlay error {error}");
        }
        let scale = [size_px.0 as f32, size_px.1 as f32];
        // SAFETY: 関数テーブルは呼び出し中有効で、handle は CreateDashboardOverlay で取得済み。
        let input_error = unsafe { (table.set_input)(handle, 1) };
        // SAFETY: 関数テーブルは呼び出し中有効で、handle は CreateDashboardOverlay で取得済み。
        let smooth_error =
            unsafe { (table.set_flag)(handle, FLAG_SEND_VR_SMOOTH_SCROLL_EVENTS, true) };
        // SAFETY: 関数テーブルと scale は呼び出し中有効。
        let scale_error = unsafe { (table.set_mouse)(handle, &scale) };
        // SAFETY: 関数テーブルは呼び出し中有効で、handle は CreateDashboardOverlay で取得済み。
        let width_error = unsafe { (table.set_width_in_meters)(handle, DASHBOARD_WIDTH_METERS) };
        if input_error != 0 || scale_error != 0 || smooth_error != 0 || width_error != 0 {
            anyhow::bail!(
                "overlay setup failed: {input_error}, {scale_error}, {smooth_error}, {width_error}"
            );
        }
        self.overlay_handle = Some(handle);
        self.thumbnail_handle = Some(thumbnail);
        Ok(())
    }
    fn set_thumbnail_rgba(&mut self, width: u32, height: u32, rgba: &[u8]) -> Result<()> {
        if rgba.len()
            != (width as usize)
                .saturating_mul(height as usize)
                .saturating_mul(4)
        {
            anyhow::bail!("invalid thumbnail length");
        }
        let handle = self
            .thumbnail_handle
            .ok_or_else(|| anyhow::anyhow!("thumbnail unavailable"))?;
        // SAFETY: RGBA バッファは呼び出し中有効で、サイズを事前検証している。
        let error =
            unsafe { (self.overlay()?.set_raw)(handle, rgba.as_ptr().cast(), width, height, 4) };
        if error != 0 {
            anyhow::bail!("SetOverlayRaw thumbnail error {error}");
        }
        Ok(())
    }
    fn submit(&mut self, frame: OverlayFrame) -> Result<()> {
        let handle = self
            .overlay_handle
            .ok_or_else(|| anyhow::anyhow!("overlay unavailable"))?;
        let table = self.overlay()?;
        let error = match frame {
            OverlayFrame::GlTexture { id, .. } => {
                let texture = Texture {
                    handle: id as usize as *mut c_void,
                    texture_type: 1,
                    color_space: 1,
                };
                // SAFETY: テクスチャ構造体は呼び出し中有効で、GL コンテキスト内の id を渡す。
                let error = unsafe { (table.set_texture)(handle, &texture) };
                if error == 0 {
                    // SAFETY: テクスチャ範囲の構造体は呼び出し中有効。
                    let bounds_error =
                        unsafe { (table.set_bounds)(handle, &TextureBounds::NORMAL) };
                    if bounds_error != 0 {
                        anyhow::bail!("SetOverlayTextureBounds error {bounds_error}");
                    }
                }
                error
            }
            OverlayFrame::Rgba {
                width,
                height,
                pixels,
            } => {
                if pixels.len()
                    != (width as usize)
                        .saturating_mul(height as usize)
                        .saturating_mul(4)
                {
                    anyhow::bail!("invalid RGBA length");
                }
                // SAFETY: RGBA バッファは呼び出し中有効で、長さを検証済み。
                unsafe { (table.set_raw)(handle, pixels.as_ptr().cast(), width, height, 4) }
            }
        };
        if error != 0 {
            anyhow::bail!("overlay submit error {error}");
        }
        Ok(())
    }
    fn poll_events(&mut self) -> Vec<OverlayEvent> {
        let mut events = Vec::new();
        if let (Some(handle), Ok(table)) = (self.overlay_handle, self.overlay()) {
            for _ in 0..256 {
                let mut event = VrEvent::default();
                // SAFETY: イベント出力先は有効で、構造体サイズを正しく渡す。
                if !unsafe {
                    (table.poll_event)(handle, &mut event, std::mem::size_of::<VrEvent>() as u32)
                } {
                    break;
                }
                if let Some(mapped) = map_overlay_event(&event) {
                    events.push(mapped);
                }
            }
        }
        // ダッシュボードのバーから終了したときの Quit などは、オーバーレイではなく IVRSystem 側のキューに届く。
        if let Ok(table) = self.system() {
            for _ in 0..256 {
                let mut event = VrEvent::default();
                // SAFETY: イベント出力先は有効で、構造体サイズを正しく渡す。
                if !unsafe {
                    (table.poll_next_event)(&mut event, std::mem::size_of::<VrEvent>() as u32)
                } {
                    break;
                }
                if is_quit_event(event.event_type) {
                    events.push(OverlayEvent::Quit);
                }
            }
        }
        events
    }
    fn is_dashboard_visible(&self) -> bool {
        self.overlay_handle.is_some_and(|handle| {
            self.overlay().is_ok_and(|table| {
                // SAFETY: 関数テーブルは OpenVr が保持する Library に属する。
                unsafe {
                    (table.is_dashboard_visible)()
                        && (table.is_active_dashboard_overlay)(handle)
                        && (table.is_overlay_visible)(handle)
                }
            })
        })
    }
    fn show_keyboard(&mut self, initial: &str, max_len: u32) -> Result<()> {
        let handle = self
            .overlay_handle
            .ok_or_else(|| anyhow::anyhow!("overlay unavailable"))?;
        let initial = CString::new(initial)?;
        let description = CString::new("Poyo's Frame Utils")?;
        // SAFETY: 文字列は呼び出し中有効で、関数テーブルはロード済み。
        let error = unsafe {
            (self.overlay()?.show_keyboard_for_overlay)(
                handle,
                0,
                0,
                description.as_ptr(),
                max_len,
                initial.as_ptr(),
                false,
                0,
            )
        };
        if error != 0 {
            anyhow::bail!("ShowKeyboardForOverlay error {error}");
        }
        Ok(())
    }
}

/// `VREvent_Quit`（700）、`VREvent_ProcessQuit`（701）、`VREvent_DriverRequestedQuit`（704）を終了要求とみなす。
fn is_quit_event(event_type: u32) -> bool {
    matches!(event_type, 700 | 701 | 704)
}

/// `EVRMouseButton` の左ボタン（ビット 0）と、値なしの旧形式（0）を主ボタンとして受け付ける。
fn is_primary_button(button: u32) -> bool {
    button == 0 || (button & 1) != 0
}

/// オーバーレイのイベントキューから届いたイベントをアプリのイベントに変換する。
fn map_overlay_event(event: &VrEvent) -> Option<OverlayEvent> {
    match event.event_type {
        300 => {
            let (x, y, _) = event.fields();
            Some(OverlayEvent::MouseMove { x, y })
        }
        // VREvent_MouseButtonDown / Up も VREvent_Mouse_t { x, y, button } を持つ。
        // 直前の移動イベントを待たずに押した位置で判定できるよう、座標を渡す。
        // button は EVRMouseButton（左 = 1）。0 は左として扱い、右や中央は無視する。
        301 | 302 => {
            let (x, y, button) = event.fields();
            if !is_primary_button(button) {
                return None;
            }
            Some(if event.event_type == 301 {
                OverlayEvent::ButtonDown { x, y }
            } else {
                OverlayEvent::ButtonUp { x, y }
            })
        }
        305 | 309 => {
            let (x, y, _) = event.fields();
            Some(OverlayEvent::Scroll { x, y })
        }
        500 | 502 => Some(OverlayEvent::Visibility(true)),
        501 => Some(OverlayEvent::Visibility(false)),
        kind if is_quit_event(kind) => Some(OverlayEvent::Quit),
        1201 => Some(OverlayEvent::KeyboardCharInput(event.keyboard())),
        1200 => Some(OverlayEvent::KeyboardClosed),
        1202 => Some(OverlayEvent::KeyboardDone),
        _ => None,
    }
}

#[derive(Clone)]
pub struct SharedOpenVr(pub Arc<Mutex<OpenVr>>);
impl SharedOpenVr {
    pub fn new(runtime: OpenVr) -> Self {
        Self(Arc::new(Mutex::new(runtime)))
    }
    pub fn acknowledge_quit(&self) -> Result<()> {
        self.0
            .lock()
            .map_err(|_| anyhow::anyhow!("OpenVR lock poisoned"))?
            .acknowledge_quit()
    }
}
impl SettingsBackend for SharedOpenVr {
    fn kind(&self) -> BackendKind {
        BackendKind::Live
    }
    fn get(&self, key: &SettingKey, ty: ValueType) -> Result<Option<SettingValue>> {
        self.0
            .lock()
            .map_err(|_| anyhow::anyhow!("OpenVR lock poisoned"))?
            .get(key, ty)
    }
    fn set(&mut self, key: &SettingKey, value: &SettingValue) -> Result<()> {
        self.0
            .lock()
            .map_err(|_| anyhow::anyhow!("OpenVR lock poisoned"))?
            .set(key, value)
    }
    fn remove(&mut self, key: &SettingKey) -> Result<()> {
        self.0
            .lock()
            .map_err(|_| anyhow::anyhow!("OpenVR lock poisoned"))?
            .remove(key)
    }
    fn flush(&mut self) -> Result<()> {
        self.0
            .lock()
            .map_err(|_| anyhow::anyhow!("OpenVR lock poisoned"))?
            .flush()
    }
}
impl OverlayBackend for SharedOpenVr {
    fn acknowledge_quit(&mut self) -> Result<()> {
        SharedOpenVr::acknowledge_quit(self)
    }
    fn create_dashboard(&mut self, key: &str, name: &str, size_px: (u32, u32)) -> Result<()> {
        self.0
            .lock()
            .map_err(|_| anyhow::anyhow!("OpenVR lock poisoned"))?
            .create_dashboard(key, name, size_px)
    }
    fn set_thumbnail_rgba(&mut self, width: u32, height: u32, rgba: &[u8]) -> Result<()> {
        self.0
            .lock()
            .map_err(|_| anyhow::anyhow!("OpenVR lock poisoned"))?
            .set_thumbnail_rgba(width, height, rgba)
    }
    fn submit(&mut self, frame: OverlayFrame) -> Result<()> {
        self.0
            .lock()
            .map_err(|_| anyhow::anyhow!("OpenVR lock poisoned"))?
            .submit(frame)
    }
    fn poll_events(&mut self) -> Vec<OverlayEvent> {
        self.0
            .lock()
            .map(|mut runtime| runtime.poll_events())
            .unwrap_or_default()
    }
    fn is_dashboard_visible(&self) -> bool {
        self.0
            .lock()
            .is_ok_and(|runtime| runtime.is_dashboard_visible())
    }
    fn show_keyboard(&mut self, initial: &str, max_len: u32) -> Result<()> {
        self.0
            .lock()
            .map_err(|_| anyhow::anyhow!("OpenVR lock poisoned"))?
            .show_keyboard(initial, max_len)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn explicit_library_path_takes_precedence_and_all_arm_runtimes_are_candidates() {
        let runtimes = [PathBuf::from("/runtime-one"), PathBuf::from("/runtime-two")];
        let explicit = Path::new("/chosen/libopenvr_api.so");
        assert_eq!(
            OpenVr::candidate_paths_with_runtimes(Some(explicit), &runtimes),
            vec![explicit.to_path_buf()]
        );
        if cfg!(target_os = "linux") {
            let candidates = OpenVr::candidate_paths_with_runtimes(None, &runtimes);
            assert!(candidates.contains(&runtimes[0].join("bin/linuxarm64/libopenvr_api.so")));
            assert!(candidates.contains(&runtimes[1].join("bin/linuxarm64/libopenvr_api.so")));
        }
    }
    #[test]
    fn ffi_layout() {
        #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
        {
            assert_eq!(std::mem::size_of::<SettingsFnTable>(), 12 * 8);
            assert_eq!(
                std::mem::offset_of!(SystemFnTable, acknowledge_quit_exiting),
                45 * 8
            );
            assert_eq!(std::mem::align_of::<SettingsFnTable>(), 8);
            assert_eq!(std::mem::size_of::<ApplicationsFnTable>(), 18 * 8);
            assert_eq!(std::mem::align_of::<ApplicationsFnTable>(), 8);
            assert_eq!(std::mem::size_of::<Texture>(), 16);
            assert_eq!(std::mem::align_of::<Texture>(), 8);
            assert_eq!(std::mem::size_of::<TextureBounds>(), 16);
            assert_eq!(std::mem::align_of::<TextureBounds>(), 4);
            assert_eq!(std::mem::align_of::<OverlayFnTable>(), 8);
            #[cfg(target_os = "linux")]
            {
                assert_eq!(std::mem::size_of::<VrEvent>(), 60);
                assert_eq!(std::mem::align_of::<VrEvent>(), 4);
            }
            #[cfg(not(target_os = "linux"))]
            {
                assert_eq!(std::mem::size_of::<VrEvent>(), 64);
                assert_eq!(std::mem::align_of::<VrEvent>(), 8);
            }
        }
    }
    #[test]
    fn gl_texture_bounds_are_not_flipped() {
        let bounds = TextureBounds::NORMAL;
        assert_eq!(
            (bounds.u_min, bounds.v_min, bounds.u_max, bounds.v_max),
            (0.0, 0.0, 1.0, 1.0)
        );
    }
    #[test]
    fn quit_events_from_both_queues_map_to_quit() {
        for event_type in [700, 701, 704] {
            assert!(is_quit_event(event_type));
            let event = VrEvent {
                event_type,
                ..VrEvent::default()
            };
            assert!(matches!(
                map_overlay_event(&event),
                Some(OverlayEvent::Quit)
            ));
        }
        for event_type in [0, 300, 501, 702, 703, 705] {
            assert!(!is_quit_event(event_type));
        }
    }
    #[test]
    fn mouse_button_events_keep_coordinates_and_ignore_secondary_buttons() {
        let mouse = |event_type: u32, x: f32, y: f32, button: u64| VrEvent {
            event_type,
            data: [
                u64::from(x.to_bits()) | (u64::from(y.to_bits()) << 32),
                button,
                0,
                0,
                0,
                0,
            ],
            ..VrEvent::default()
        };
        assert_eq!(
            map_overlay_event(&mouse(301, 120.5, 640.0, 1)),
            Some(OverlayEvent::ButtonDown { x: 120.5, y: 640.0 })
        );
        assert_eq!(
            map_overlay_event(&mouse(302, 121.0, 639.0, 1)),
            Some(OverlayEvent::ButtonUp { x: 121.0, y: 639.0 })
        );
        assert_eq!(
            map_overlay_event(&mouse(301, 120.5, 640.0, 1 | 2)),
            Some(OverlayEvent::ButtonDown { x: 120.5, y: 640.0 })
        );
        // 値のない既定のイベントは左ボタンの原点として扱う。
        assert_eq!(
            map_overlay_event(&VrEvent {
                event_type: 301,
                ..VrEvent::default()
            }),
            Some(OverlayEvent::ButtonDown { x: 0.0, y: 0.0 })
        );
        for button in [2, 4] {
            assert_eq!(map_overlay_event(&mouse(301, 1.0, 1.0, button)), None);
            assert_eq!(map_overlay_event(&mouse(302, 1.0, 1.0, button)), None);
        }
        assert_eq!(
            map_overlay_event(&mouse(300, 10.0, 20.0, 0)),
            Some(OverlayEvent::MouseMove { x: 10.0, y: 20.0 })
        );
    }
    /// 関数テーブル内のフィールド位置を、ポインタ何個目かのスロット番号に直す。
    macro_rules! slot {
        ($table:ty, $field:ident) => {
            std::mem::offset_of!($table, $field) / std::mem::size_of::<usize>()
        };
    }
    #[test]
    fn fn_table_slots_match_openvr_sdk_1_2_10() {
        // 期待値は OpenVR SDK 1.2.10 の openvr_capi.h にある各 FnTable の宣言順。
        assert_eq!(slot!(OverlayFnTable, set_flag), 12);
        assert_eq!(slot!(OverlayFnTable, set_width_in_meters), 22);
        assert_eq!(slot!(OverlayFnTable, set_bounds), 28);
        assert_eq!(slot!(OverlayFnTable, is_overlay_visible), 43);
        assert_eq!(slot!(OverlayFnTable, poll_event), 45);
        assert_eq!(slot!(OverlayFnTable, set_input), 47);
        assert_eq!(slot!(OverlayFnTable, set_mouse), 49);
        assert_eq!(slot!(OverlayFnTable, set_texture), 58);
        assert_eq!(slot!(OverlayFnTable, _clear_texture), 59);
        assert_eq!(slot!(OverlayFnTable, set_raw), 60);
        assert_eq!(slot!(OverlayFnTable, create_dashboard), 65);
        assert_eq!(slot!(OverlayFnTable, is_dashboard_visible), 66);
        assert_eq!(slot!(OverlayFnTable, is_active_dashboard_overlay), 67);
        assert_eq!(slot!(OverlayFnTable, show_keyboard_for_overlay), 73);

        assert_eq!(slot!(SystemFnTable, poll_next_event), 30);
        assert_eq!(slot!(SystemFnTable, acknowledge_quit_exiting), 45);

        assert_eq!(slot!(ApplicationsFnTable, add_manifest), 0);
        assert_eq!(slot!(ApplicationsFnTable, remove_manifest), 1);
        assert_eq!(slot!(ApplicationsFnTable, set_autolaunch), 17);

        assert_eq!(slot!(SettingsFnTable, error_name), 0);
        assert_eq!(slot!(SettingsFnTable, sync), 1);
        assert_eq!(slot!(SettingsFnTable, set_bool), 2);
        assert_eq!(slot!(SettingsFnTable, get_bool), 6);
        assert_eq!(slot!(SettingsFnTable, remove_key), 11);
    }
}
