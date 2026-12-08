#![forbid(unsafe_code)]

//! 画面と保存処理の検証に使うバックエンドを提供する。

use fu_core::{
    settings::{SettingKey, SettingValue, ValueType},
    traits::{
        BackendKind, CapValue, Capability, CapabilityId, Clock, FsRoot, LogSource, OverlayBackend,
        OverlayEvent, OverlayFrame, Result, SettingsBackend, SystemBackend, SystemInfo, Telemetry,
    },
};
use std::{
    collections::{HashMap, VecDeque},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
use time::OffsetDateTime;

#[derive(Clone, Default)]
pub struct Counters {
    pub gets: usize,
    pub sets: usize,
    pub removes: usize,
    pub flushes: usize,
    pub frames: usize,
    pub quit_acknowledgements: usize,
    pub writes: usize,
}

pub struct MockSettings {
    pub kind: BackendKind,
    pub values: HashMap<SettingKey, SettingValue>,
    pub counters: Arc<Mutex<Counters>>,
    pub fail_set_at: Option<usize>,
    pub fail_flush: bool,
}
impl Default for MockSettings {
    fn default() -> Self {
        Self {
            kind: BackendKind::Mock,
            values: HashMap::new(),
            counters: Arc::new(Mutex::new(Counters::default())),
            fail_set_at: None,
            fail_flush: false,
        }
    }
}
impl MockSettings {
    pub fn from_fixture(text: &str) -> Result<Self> {
        let document = fu_core::vrsettings::JsonDocument::parse(text)?;
        let mut mock = Self::default();
        if let Some(sections) = document.root.as_object() {
            for (section, values) in sections {
                if let Some(values) = values.as_object() {
                    for (key, value) in values {
                        if let Some(value) = fu_core::schema::setting_value(value) {
                            mock.values.insert(SettingKey::new(section, key), value);
                        }
                    }
                }
            }
        }
        Ok(mock)
    }
}
impl SettingsBackend for MockSettings {
    fn kind(&self) -> BackendKind {
        self.kind
    }
    fn get(&self, key: &SettingKey, _ty: ValueType) -> Result<Option<SettingValue>> {
        self.counters.lock().unwrap().gets += 1;
        Ok(self.values.get(key).cloned())
    }
    fn set(&mut self, key: &SettingKey, value: &SettingValue) -> Result<()> {
        let mut counters = self.counters.lock().unwrap();
        counters.sets += 1;
        if self.fail_set_at == Some(counters.sets) {
            anyhow::bail!("injected set failure");
        }
        self.values.insert(key.clone(), value.clone());
        Ok(())
    }
    fn remove(&mut self, key: &SettingKey) -> Result<()> {
        self.counters.lock().unwrap().removes += 1;
        self.values.remove(key);
        Ok(())
    }
    fn flush(&mut self) -> Result<()> {
        self.counters.lock().unwrap().flushes += 1;
        if self.fail_flush {
            anyhow::bail!("injected flush failure");
        }
        Ok(())
    }
}

pub struct MockOverlay {
    pub visible: bool,
    pub events: VecDeque<OverlayEvent>,
    pub counters: Arc<Mutex<Counters>>,
    pub fail_texture: bool,
}
impl Default for MockOverlay {
    fn default() -> Self {
        Self {
            visible: true,
            events: VecDeque::new(),
            counters: Arc::new(Mutex::new(Counters::default())),
            fail_texture: false,
        }
    }
}
impl OverlayBackend for MockOverlay {
    fn acknowledge_quit(&mut self) -> Result<()> {
        self.counters.lock().unwrap().quit_acknowledgements += 1;
        Ok(())
    }
    fn create_dashboard(&mut self, _key: &str, _name: &str, _size_px: (u32, u32)) -> Result<()> {
        Ok(())
    }
    fn set_thumbnail_rgba(&mut self, _width: u32, _height: u32, _rgba: &[u8]) -> Result<()> {
        Ok(())
    }
    fn submit(&mut self, _frame: OverlayFrame) -> Result<()> {
        if self.fail_texture {
            anyhow::bail!("injected texture failure");
        }
        self.counters.lock().unwrap().frames += 1;
        Ok(())
    }
    fn poll_events(&mut self) -> Vec<OverlayEvent> {
        self.events.drain(..).collect()
    }
    fn is_dashboard_visible(&self) -> bool {
        self.visible
    }
    fn show_keyboard(&mut self, _initial: &str, _max_len: u32) -> Result<()> {
        Ok(())
    }
}

#[derive(Default)]
pub struct MockSystem {
    pub capabilities: Vec<Capability>,
    pub values: HashMap<CapabilityId, CapValue>,
    pub telemetry: Telemetry,
    pub info: SystemInfo,
    pub logs: Vec<LogSource>,
    pub fail_write: bool,
    pub counters: Arc<Mutex<Counters>>,
    /// 読み書きのたびに待つ時間。応答の遅い端末を再現する。
    pub delay: Duration,
}
impl SystemBackend for MockSystem {
    fn capabilities(&self) -> Vec<Capability> {
        self.capabilities.clone()
    }
    fn read(&self, id: &CapabilityId) -> Result<CapValue> {
        std::thread::sleep(self.delay);
        self.values
            .get(id)
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("unknown capability"))
    }
    fn write(&mut self, id: &CapabilityId, value: &CapValue) -> Result<()> {
        std::thread::sleep(self.delay);
        self.counters.lock().unwrap().writes += 1;
        if self.fail_write {
            anyhow::bail!("injected write failure");
        }
        if !self
            .capabilities
            .iter()
            .any(|cap| &cap.id == id && cap.writable)
        {
            anyhow::bail!("read-only capability");
        }
        self.values.insert(id.clone(), value.clone());
        Ok(())
    }
    fn telemetry(&self) -> Telemetry {
        self.telemetry.clone()
    }
    fn system_info(&self) -> SystemInfo {
        self.info.clone()
    }
    fn log_sources(&self) -> Vec<LogSource> {
        self.logs.clone()
    }
}

impl MockSystem {
    pub fn from_fixture(root: &Path) -> Result<Self> {
        let xml = std::fs::read_to_string(root.join("manager.xml"))?;
        let properties = fu_system::parse_introspection(&xml)?;
        let mut system = Self {
            capabilities: properties
                .iter()
                .map(|property| Capability {
                    id: CapabilityId(format!("{}.{}", property.interface, property.name)),
                    writable: property.writable,
                    signature: property.signature.clone(),
                })
                .collect(),
            ..Self::default()
        };
        for property in properties {
            let value = match property.signature.as_str() {
                "u" => CapValue::Integer(match property.name.as_str() {
                    "TdpLimitMin" => 3,
                    "TdpLimitMax" => 15,
                    "ManualGpuClock" => 1000,
                    "ManualGpuClockMin" => 500,
                    "ManualGpuClockMax" => 1600,
                    "FanControlState" => 1,
                    "MaxChargeLevel" => 80,
                    "SuggestedMinimumLimit" => 50,
                    "WifiPowerManagementState" => 0,
                    _ => 12,
                }),
                "b" => CapValue::Bool(false),
                "au" => CapValue::Text("0\n1".into()),
                "as" => CapValue::Text("sample\nalternate".into()),
                _ => CapValue::Text("sample".into()),
            };
            system.values.insert(
                CapabilityId(format!("{}.{}", property.interface, property.name)),
                value,
            );
        }
        system.telemetry = fu_system::read_sysfs(root);
        let (version, mesavars) = fu_system::deckard_info(&root.join("deckard"));
        if let Some(version) = version {
            system.info.values.push(("deckard version".into(), version));
        }
        if let Some(mesavars) = mesavars {
            system.info.values.push(("mesavars.sh".into(), mesavars));
        }
        system.logs = fu_system::log_sources(&root.join("logs"));
        Ok(system)
    }
}

pub struct MockClock {
    pub now: Arc<Mutex<OffsetDateTime>>,
}
impl Clock for MockClock {
    fn now_utc(&self) -> OffsetDateTime {
        *self.now.lock().unwrap()
    }
}
pub struct MockFsRoot {
    pub root: PathBuf,
}
impl FsRoot for MockFsRoot {
    fn resolve(&self, path: &Path) -> PathBuf {
        let relative = path.strip_prefix("/").unwrap_or(path);
        self.root.join(relative)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fu_core::{
        preset::{Preset, PresetEntry, PresetTarget},
        safety::{RiskyVisualGuard, SessionFlags},
        schema::{curated_metadata, Schema},
    };
    #[test]
    fn preset_rolls_back_injected_failure() {
        let temp = tempfile::tempdir().unwrap();
        let runtime = temp.path();
        let path = runtime.join("resources/settings/default.vrsettings");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            path,
            r#"{"steamvr":{"motionSmoothing":false,"enableHomeApp":false}}"#,
        )
        .unwrap();
        let schema = Schema::scan(runtime, None).unwrap();
        let mut backend = MockSettings::from_fixture(
            r#"{"steamvr":{"motionSmoothing":false,"enableHomeApp":false}}"#,
        )
        .unwrap();
        backend.fail_set_at = Some(2);
        let initial = backend.values.clone();
        let preset = Preset {
            name: "test".into(),
            entries: ["motionSmoothing", "enableHomeApp"]
                .into_iter()
                .map(|key| PresetEntry {
                    target: PresetTarget::SteamVR,
                    key: SettingKey::new("steamvr", key),
                    value: SettingValue::Bool(true),
                })
                .collect(),
        };
        assert!(preset
            .apply(&mut backend, &schema, SessionFlags::default(), true)
            .is_err());
        assert_eq!(backend.values, initial);
    }
    #[test]
    fn mixed_preset_rolls_back_manager_when_steamvr_write_fails() {
        let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures"));
        let schema = Schema::scan(&root.join("runtime"), None).unwrap();
        let mut backend =
            MockSettings::from_fixture(include_str!("../../../fixtures/steamvr.vrsettings"))
                .unwrap();
        backend.fail_set_at = Some(1);
        let mut system = MockSystem::from_fixture(root).unwrap();
        let name = "com.steampowered.SteamOSManager1.TdpLimit1.TdpLimit";
        let id = CapabilityId(name.into());
        let old = system.read(&id).unwrap();
        assert_eq!(old, CapValue::Integer(12));
        let preset = Preset {
            name: "mixed".into(),
            entries: vec![
                PresetEntry {
                    target: PresetTarget::SteamOSManager(name.into()),
                    key: SettingKey::new("steamos-manager", name),
                    value: SettingValue::I32(14),
                },
                PresetEntry {
                    target: PresetTarget::SteamVR,
                    key: SettingKey::new("steamvr", "motionSmoothing"),
                    value: SettingValue::Bool(true),
                },
            ],
        };
        assert!(preset
            .apply_with_system(
                &mut backend,
                Some(&mut system),
                &schema,
                SessionFlags::default(),
                true
            )
            .is_err());
        assert_eq!(system.read(&id).unwrap(), old);
        assert_eq!(system.counters.lock().unwrap().writes, 2);
    }
    #[test]
    fn fixture_manager_values_satisfy_property_constraints() {
        let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures"));
        let system = MockSystem::from_fixture(root).unwrap();
        let flags = SessionFlags::default();
        for capability in system.capabilities.iter().filter(|cap| cap.writable) {
            let constraints = fu_core::capability::read_constraints(&system, &capability.id);
            let value = system.read(&capability.id).unwrap();
            let advanced = SessionFlags {
                advanced_mode: fu_core::safety::AdvancedMode(true),
                ..flags
            };
            assert!(
                fu_core::capability::validate_capability_value(
                    &capability.id,
                    &value,
                    &constraints,
                    advanced,
                    true
                )
                .is_ok(),
                "{}",
                capability.id.0
            );
        }
        let fan =
            CapabilityId("com.steampowered.SteamOSManager1.FanControl1.FanControlState".into());
        assert_eq!(
            fu_core::capability::read_constraints(&system, &fan).choices,
            Some(vec!["0".into(), "1".into()])
        );
    }
    #[test]
    fn risky_visual_reverts_after_fifteen_seconds() {
        let key = SettingKey::new("steamvr", "analogGain");
        let mut backend = MockSettings {
            kind: BackendKind::Live,
            ..MockSettings::default()
        };
        backend.values.insert(key.clone(), SettingValue::F32(1.0));
        let clock = MockClock {
            now: Arc::new(Mutex::new(OffsetDateTime::UNIX_EPOCH)),
        };
        let metadata = curated_metadata();
        let gain = metadata.iter().find(|entry| entry.key == key).unwrap();
        let guard = RiskyVisualGuard::begin(
            &mut backend,
            &clock,
            key.clone(),
            SettingValue::F32(1.2),
            Some(gain),
            SessionFlags::default(),
            true,
        )
        .unwrap();
        assert_eq!(guard.remaining_seconds(&clock), 15);
        *clock.now.lock().unwrap() += time::Duration::seconds(15);
        assert!(guard.tick(&mut backend, &clock).unwrap().is_none());
        assert_eq!(backend.values.get(&key), Some(&SettingValue::F32(1.0)));
    }
    #[test]
    fn kept_risky_visual_change_survives_mock_clock_expiry() {
        let key = SettingKey::new("steamvr", "analogGain");
        let mut backend = MockSettings {
            kind: BackendKind::Live,
            ..MockSettings::default()
        };
        backend.values.insert(key.clone(), SettingValue::F32(1.0));
        let clock = MockClock {
            now: Arc::new(Mutex::new(OffsetDateTime::UNIX_EPOCH)),
        };
        let metadata = curated_metadata();
        let gain = metadata.iter().find(|entry| entry.key == key).unwrap();
        let guard = RiskyVisualGuard::begin(
            &mut backend,
            &clock,
            key.clone(),
            SettingValue::F32(1.2),
            Some(gain),
            SessionFlags::default(),
            true,
        )
        .unwrap();
        guard.keep();
        *clock.now.lock().unwrap() += time::Duration::seconds(16);
        assert_eq!(backend.values.get(&key), Some(&SettingValue::F32(1.2)));
    }
    #[test]
    fn fixture_manager_exposes_unknown_as_read_only() {
        let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures"));
        let mut system = MockSystem::from_fixture(root).unwrap();
        assert_eq!(system.capabilities.len(), 23);
        for (suffix, value) in [
            ("TdpLimit1.TdpLimit", CapValue::Integer(12)),
            ("FanControl1.FanControlState", CapValue::Integer(1)),
            ("BatteryChargeLimit1.MaxChargeLevel", CapValue::Integer(80)),
            (
                "WifiPowerManagement1.WifiPowerManagementState",
                CapValue::Integer(0),
            ),
        ] {
            let id = CapabilityId(format!("com.steampowered.SteamOSManager1.{suffix}"));
            assert_eq!(system.read(&id).unwrap(), value, "{suffix}");
        }
        let unknown = system
            .capabilities
            .iter()
            .find(|cap| cap.id.0.contains("Unknown1"))
            .unwrap()
            .id
            .clone();
        assert!(system
            .write(&unknown, &CapValue::Text("changed".into()))
            .is_err());
        for suffix in [
            "WifiPowerManagement1.WifiPowerManagementState",
            "WifiBackend1.Backend",
            "Manager2.DeviceModel",
        ] {
            let id = CapabilityId(format!("com.steampowered.SteamOSManager1.{suffix}"));
            assert!(system
                .write(&id, &CapValue::Text("changed".into()))
                .is_err());
            assert!(system.write(&id, &CapValue::Integer(1)).is_err());
        }
        assert!(!system.telemetry.values.is_empty());
    }
}
