use std::path::{Path, PathBuf};
use time::OffsetDateTime;

use crate::settings::{SettingKey, SettingValue, ValueType};

pub type Result<T> = anyhow::Result<T>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BackendKind {
    Live,
    File,
    Mock,
}

pub trait SettingsBackend: Send {
    fn kind(&self) -> BackendKind;
    fn get(&self, key: &SettingKey, ty: ValueType) -> Result<Option<SettingValue>>;
    fn set(&mut self, key: &SettingKey, value: &SettingValue) -> Result<()>;
    fn remove(&mut self, key: &SettingKey) -> Result<()>;
    fn flush(&mut self) -> Result<()>;
}

#[derive(Clone, Debug, PartialEq)]
pub enum OverlayFrame {
    GlTexture {
        id: u32,
        width: u32,
        height: u32,
    },
    Rgba {
        width: u32,
        height: u32,
        pixels: Vec<u8>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum OverlayEvent {
    MouseMove {
        x: f32,
        y: f32,
    },
    /// 主ボタンの押下。座標は押した位置で、OpenVR のマウス座標（左下が原点）で表す。
    ButtonDown {
        x: f32,
        y: f32,
    },
    /// 主ボタンの解放。座標は `ButtonDown` と同じ形式で表す。
    ButtonUp {
        x: f32,
        y: f32,
    },
    Scroll {
        x: f32,
        y: f32,
    },
    KeyboardCharInput(String),
    KeyboardDone,
    KeyboardClosed,
    Visibility(bool),
    Quit,
}

pub trait OverlayBackend {
    fn create_dashboard(&mut self, key: &str, name: &str, size_px: (u32, u32)) -> Result<()>;
    fn set_thumbnail_rgba(&mut self, width: u32, height: u32, rgba: &[u8]) -> Result<()>;
    fn submit(&mut self, frame: OverlayFrame) -> Result<()>;
    fn poll_events(&mut self) -> Vec<OverlayEvent>;
    fn is_dashboard_visible(&self) -> bool;
    fn show_keyboard(&mut self, initial: &str, max_len: u32) -> Result<()>;
    fn acknowledge_quit(&mut self) -> Result<()> {
        Ok(())
    }
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct CapabilityId(pub String);
#[derive(Clone, Debug)]
pub struct Capability {
    pub id: CapabilityId,
    pub writable: bool,
    pub signature: String,
}
#[derive(Clone, Debug, PartialEq)]
pub enum CapValue {
    Bool(bool),
    Integer(i64),
    Text(String),
}
#[derive(Clone, Debug, Default)]
pub struct Telemetry {
    pub values: Vec<(String, String)>,
}
#[derive(Clone, Debug, Default)]
pub struct SystemInfo {
    pub values: Vec<(String, String)>,
}
#[derive(Clone, Debug)]
pub struct LogSource {
    pub name: String,
    pub path: PathBuf,
}

pub trait SystemBackend: Send {
    /// 利用できる機能を調べ直す。検出の仕組みを持たない実装では何もしない。
    fn probe(&mut self) {}
    fn capabilities(&self) -> Vec<Capability>;
    fn read(&self, id: &CapabilityId) -> Result<CapValue>;
    fn write(&mut self, id: &CapabilityId, value: &CapValue) -> Result<()>;
    fn telemetry(&self) -> Telemetry;
    fn system_info(&self) -> SystemInfo;
    fn log_sources(&self) -> Vec<LogSource>;
}

pub trait FsRoot {
    fn resolve(&self, path: &Path) -> PathBuf;
}
pub trait Clock {
    fn now_utc(&self) -> OffsetDateTime;
}
