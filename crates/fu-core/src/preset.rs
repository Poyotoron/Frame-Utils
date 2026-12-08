use crate::{
    capability::{read_constraints, setting_to_cap, validate_capability_value},
    safety::{SafetyGate, SessionFlags},
    schema::Schema,
    settings::{SettingKey, SettingValue},
    traits::{CapValue, CapabilityId, SettingsBackend, SystemBackend},
};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{fs, path::Path};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum PresetTarget {
    SteamVR,
    SteamOSManager(String),
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PresetEntry {
    pub target: PresetTarget,
    pub key: SettingKey,
    pub value: SettingValue,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Preset {
    pub name: String,
    pub entries: Vec<PresetEntry>,
}

impl Preset {
    pub fn import(path: &Path) -> Result<Self> {
        Ok(serde_json::from_slice(&fs::read(path)?)?)
    }
    pub fn export(&self, path: &Path) -> Result<()> {
        fs::write(path, serde_json::to_vec_pretty(self)?)?;
        Ok(())
    }
    pub fn risky_visual(&self, schema: &Schema) -> bool {
        self.entries.iter().any(|entry| {
            schema
                .entries
                .iter()
                .find(|item| item.key == entry.key)
                .and_then(|item| item.curated.as_ref())
                .is_some_and(|m| m.risky_visual)
        })
    }
    pub fn apply(
        &self,
        backend: &mut dyn SettingsBackend,
        schema: &Schema,
        flags: SessionFlags,
        confirmed: bool,
    ) -> Result<()> {
        self.apply_with_system(backend, None, schema, flags, confirmed)
    }
    /// SteamVR と許可された端末設定を検証し、失敗時は適用済みの変更を戻す。
    pub fn apply_with_system(
        &self,
        backend: &mut dyn SettingsBackend,
        mut system: Option<&mut (dyn SystemBackend + '_)>,
        schema: &Schema,
        flags: SessionFlags,
        confirmed: bool,
    ) -> Result<()> {
        enum Previous {
            SteamVr(Option<SettingValue>),
            Manager(CapValue),
        }
        let mut old = Vec::new();
        for entry in &self.entries {
            match &entry.target {
                PresetTarget::SteamVR => {
                    let item = schema
                        .entries
                        .iter()
                        .find(|item| item.key == entry.key)
                        .with_context(|| format!("unknown key: {}", entry.key.key))?;
                    SafetyGate::check(
                        &entry.value,
                        item.value_type,
                        item.curated.as_ref(),
                        flags,
                        confirmed,
                    )?;
                    old.push(Previous::SteamVr(backend.get(&entry.key, item.value_type)?));
                }
                PresetTarget::SteamOSManager(name) => {
                    let manager = system.as_deref().context("system backend unavailable")?;
                    if entry.key.section != "steamos-manager" || entry.key.key != *name {
                        anyhow::bail!("capability key mismatch");
                    }
                    if !manager
                        .capabilities()
                        .iter()
                        .any(|capability| capability.id.0 == *name && capability.writable)
                    {
                        anyhow::bail!("capability is read-only");
                    }
                    let id = CapabilityId(name.clone());
                    let value = setting_to_cap(&entry.value)?;
                    let constraints = read_constraints(manager, &id);
                    validate_capability_value(&id, &value, &constraints, flags, confirmed)?;
                    old.push(Previous::Manager(manager.read(&id)?));
                }
            }
        }
        let mut applied = 0;
        let result = (|| {
            for entry in &self.entries {
                match &entry.target {
                    PresetTarget::SteamVR => backend.set(&entry.key, &entry.value)?,
                    PresetTarget::SteamOSManager(name) => system
                        .as_deref_mut()
                        .context("system backend unavailable")?
                        .write(&CapabilityId(name.clone()), &setting_to_cap(&entry.value)?)?,
                }
                applied += 1;
            }
            backend.flush()
        })();
        if let Err(error) = result {
            for (entry, previous) in self.entries[..applied]
                .iter()
                .zip(old[..applied].iter())
                .rev()
            {
                match previous {
                    Previous::SteamVr(Some(value)) => backend.set(&entry.key, value)?,
                    Previous::SteamVr(None) => backend.remove(&entry.key)?,
                    Previous::Manager(value) => {
                        if let PresetTarget::SteamOSManager(name) = &entry.target {
                            system
                                .as_deref_mut()
                                .context("system backend unavailable")?
                                .write(&CapabilityId(name.clone()), value)?;
                        }
                    }
                }
            }
            backend.flush()?;
            return Err(error);
        }
        Ok(())
    }
}
