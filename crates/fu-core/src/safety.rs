use crate::{
    schema::{CuratedMetadata, Limits},
    settings::{SettingKey, SettingValue, ValueType},
    traits::{Clock, SettingsBackend},
};
use anyhow::{bail, Result};

/// 起動ごとに初期化し、保存対象には含めない。
#[derive(Clone, Copy, Debug, Default)]
pub struct SessionFlags {
    pub safety_unlock: SafetyUnlock,
    pub advanced_mode: AdvancedMode,
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct SafetyUnlock(pub bool);
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct AdvancedMode(pub bool);

pub struct SafetyGate;

pub struct RiskyVisualGuard {
    key: SettingKey,
    old: Option<SettingValue>,
    deadline: time::OffsetDateTime,
}
impl RiskyVisualGuard {
    pub fn begin(
        backend: &mut dyn SettingsBackend,
        clock: &dyn Clock,
        key: SettingKey,
        value: SettingValue,
        metadata: Option<&CuratedMetadata>,
        flags: SessionFlags,
        confirmed: bool,
    ) -> Result<Self> {
        SafetyGate::check(&value, value.value_type(), metadata, flags, confirmed)?;
        if backend.kind() != crate::traits::BackendKind::Live {
            bail!("countdown requires a live backend");
        }
        let old = backend.get(&key, value.value_type())?;
        backend.set(&key, &value)?;
        if let Err(error) = backend.flush() {
            match &old {
                Some(value) => backend.set(&key, value)?,
                None => backend.remove(&key)?,
            }
            backend.flush()?;
            return Err(error);
        }
        Ok(Self {
            key,
            old,
            deadline: clock.now_utc() + time::Duration::seconds(15),
        })
    }
    pub fn remaining_seconds(&self, clock: &dyn Clock) -> i64 {
        (self.deadline - clock.now_utc()).whole_seconds().max(0)
    }
    pub fn tick(
        self,
        backend: &mut dyn SettingsBackend,
        clock: &dyn Clock,
    ) -> Result<Option<Self>> {
        if clock.now_utc() >= self.deadline {
            self.revert(backend)?;
            Ok(None)
        } else {
            Ok(Some(self))
        }
    }
    pub fn keep(self) {}
    pub fn revert(self, backend: &mut dyn SettingsBackend) -> Result<()> {
        match self.old {
            Some(value) => backend.set(&self.key, &value)?,
            None => backend.remove(&self.key)?,
        }
        backend.flush()
    }
}

impl SafetyGate {
    pub fn check(
        value: &SettingValue,
        expected: ValueType,
        metadata: Option<&CuratedMetadata>,
        flags: SessionFlags,
        confirmed: bool,
    ) -> Result<()> {
        if value.value_type() != expected {
            bail!("setting type mismatch");
        }
        let Some(metadata) = metadata else {
            if !flags.advanced_mode.0 || !confirmed {
                bail!("advanced mode and confirmation required");
            }
            return Ok(());
        };
        Self::check_limits(value, &metadata.limits, flags, confirmed)
    }

    pub fn check_limits(
        value: &SettingValue,
        limits: &Limits,
        flags: SessionFlags,
        confirmed: bool,
    ) -> Result<()> {
        if let Some(number) = value.as_f64() {
            if !number.is_finite() {
                bail!("non-finite value");
            }
            if let Some((min, max)) = limits.hard {
                if (limits.hard_exclusive_min && number <= min)
                    || (!limits.hard_exclusive_min && number < min)
                    || number > max
                {
                    bail!("hard limit exceeded");
                }
            }
            if let Some((min, max)) = limits.soft {
                if (number < min || number > max) && (!flags.safety_unlock.0 || !confirmed) {
                    bail!("safety unlock and confirmation required");
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::curated_metadata;
    #[test]
    fn uncurated_key_requires_advanced_mode_and_confirmation() {
        let value = SettingValue::I32(3);
        let advanced = SessionFlags {
            safety_unlock: SafetyUnlock(false),
            advanced_mode: AdvancedMode(true),
        };
        assert!(
            SafetyGate::check(&value, ValueType::I32, None, SessionFlags::default(), true).is_err()
        );
        assert!(SafetyGate::check(&value, ValueType::I32, None, advanced, false).is_err());
        assert!(SafetyGate::check(&value, ValueType::I32, None, advanced, true).is_ok());
        assert!(SafetyGate::check(&value, ValueType::Bool, None, advanced, true).is_err());
    }
    #[test]
    fn hard_limit_cannot_be_unlocked() {
        let metadata = curated_metadata();
        let gain = metadata.iter().find(|m| m.key.key == "analogGain").unwrap();
        let flags = SessionFlags {
            safety_unlock: SafetyUnlock(true),
            advanced_mode: AdvancedMode(true),
        };
        assert!(SafetyGate::check(
            &SettingValue::F32(3.0),
            ValueType::F32,
            Some(gain),
            flags,
            true
        )
        .is_err());
        assert!(SafetyGate::check(
            &SettingValue::F32(1.8),
            ValueType::F32,
            Some(gain),
            SessionFlags::default(),
            true
        )
        .is_err());
        assert!(SafetyGate::check(
            &SettingValue::F32(1.8),
            ValueType::F32,
            Some(gain),
            flags,
            true
        )
        .is_ok());
    }
}
