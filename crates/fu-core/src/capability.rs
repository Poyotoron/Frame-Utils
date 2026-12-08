//! 端末機能の書き込み対象、値の範囲、選択肢をまとめて扱う。

use crate::{
    safety::{SafetyGate, SessionFlags},
    schema::{CuratedMetadata, Limits},
    settings::{ApplyKind, SettingKey, SettingValue},
    traits::{CapValue, CapabilityId, SystemBackend},
};
use anyhow::{bail, Context, Result};

pub const INTERFACE_PREFIX: &str = "com.steampowered.SteamOSManager1.";

/// 書き込みを許可するインターフェースとプロパティの組。
pub const WRITABLE_PROPERTIES: &[(&str, &str)] = &[
    ("GpuPerformanceLevel1", "GpuPerformanceLevel"),
    ("GpuPerformanceLevel1", "ManualGpuClock"),
    ("PerformanceProfile1", "PerformanceProfile"),
    ("CpuBoost1", "CpuBoostState"),
    ("CpuScaling1", "CpuScalingGovernor"),
    ("CpuScheduler1", "CpuScheduler"),
    ("TdpLimit1", "TdpLimit"),
    ("FanControl1", "FanControlState"),
    ("BatteryChargeLimit1", "MaxChargeLevel"),
];

/// 端末が選択肢を返さないときに使うファンの制御方式。
const FAN_CONTROL_STATES_FALLBACK: &[&str] = &["0", "1"];

/// 充電上限の絶対範囲（パーセント）。
const CHARGE_LEVEL_RANGE: (i64, i64) = (0, 100);

/// 許可リストに載っているインターフェースかどうかを返す。
pub fn is_writable_interface(interface: &str) -> bool {
    interface
        .strip_prefix(INTERFACE_PREFIX)
        .is_some_and(|name| WRITABLE_PROPERTIES.iter().any(|(item, _)| *item == name))
}

/// 許可リストに載っているプロパティかどうかを返す。
pub fn is_writable_property(interface: &str, property: &str) -> bool {
    interface
        .strip_prefix(INTERFACE_PREFIX)
        .is_some_and(|name| {
            WRITABLE_PROPERTIES
                .iter()
                .any(|(item, key)| *item == name && *key == property)
        })
}

/// 詳細モードでのみ変更できる機能かどうかを返す。
pub fn requires_advanced(id: &CapabilityId) -> bool {
    id.0.ends_with(".CpuScalingGovernor") || id.0.ends_with(".CpuScheduler")
}

/// 機能の値を設定値の形に変換する。
pub fn cap_to_setting(value: &CapValue) -> Result<SettingValue> {
    Ok(match value {
        CapValue::Bool(value) => SettingValue::Bool(*value),
        CapValue::Integer(value) => SettingValue::I32(i32::try_from(*value)?),
        CapValue::Text(value) => SettingValue::String(value.clone()),
    })
}

/// 設定値を機能の値の形に変換する。
pub fn setting_to_cap(value: &SettingValue) -> Result<CapValue> {
    Ok(match value {
        SettingValue::Bool(value) => CapValue::Bool(*value),
        SettingValue::I32(value) => CapValue::Integer(i64::from(*value)),
        SettingValue::String(value) => CapValue::Text(value.clone()),
        SettingValue::F32(_) => bail!("unsupported capability type"),
    })
}

/// 端末が報告した、または既定で使う値の制約。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CapabilityConstraints {
    /// 超えられない範囲。
    pub hard: Option<(i64, i64)>,
    /// 外れる場合に安全ロック解除と確認が要る範囲。
    pub soft: Option<(i64, i64)>,
    /// 選べる値の一覧。
    pub choices: Option<Vec<String>>,
}

fn read_integer(system: &dyn SystemBackend, id: String) -> Option<i64> {
    match system.read(&CapabilityId(id)) {
        Ok(CapValue::Integer(value)) => Some(value),
        _ => None,
    }
}

fn read_choices(system: &dyn SystemBackend, id: String) -> Option<Vec<String>> {
    match system.read(&CapabilityId(id)) {
        Ok(CapValue::Text(text)) => {
            let choices: Vec<String> = text
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(str::to_owned)
                .collect();
            (!choices.is_empty()).then_some(choices)
        }
        _ => None,
    }
}

/// `<Name>Min`・`<Name>Max`・`Available<Name>s` と、プロパティごとの既定値から制約を求める。
pub fn read_constraints(system: &dyn SystemBackend, id: &CapabilityId) -> CapabilityConstraints {
    let Some((interface, property)) = id.0.rsplit_once('.') else {
        return CapabilityConstraints::default();
    };
    let hard = match (
        read_integer(system, format!("{interface}.{property}Min")),
        read_integer(system, format!("{interface}.{property}Max")),
    ) {
        (Some(min), Some(max)) if min <= max => Some((min, max)),
        _ => None,
    };
    let mut constraints = CapabilityConstraints {
        hard,
        soft: None,
        choices: read_choices(system, format!("{interface}.Available{property}s")),
    };
    match (interface.rsplit('.').next().unwrap_or_default(), property) {
        ("BatteryChargeLimit1", "MaxChargeLevel") => {
            constraints.hard = Some(CHARGE_LEVEL_RANGE);
            constraints.soft = read_integer(system, format!("{interface}.SuggestedMinimumLimit"))
                .filter(|minimum| (CHARGE_LEVEL_RANGE.0..=CHARGE_LEVEL_RANGE.1).contains(minimum))
                .map(|minimum| (minimum, CHARGE_LEVEL_RANGE.1));
        }
        ("FanControl1", "FanControlState") if constraints.choices.is_none() => {
            constraints.choices = Some(
                FAN_CONTROL_STATES_FALLBACK
                    .iter()
                    .map(|choice| (*choice).to_owned())
                    .collect(),
            );
        }
        _ => {}
    }
    constraints
}

/// 値が制約と安全確認を満たすか確かめ、設定値の形で返す。
pub fn validate_capability_value(
    id: &CapabilityId,
    value: &CapValue,
    constraints: &CapabilityConstraints,
    flags: SessionFlags,
    confirmed: bool,
) -> Result<SettingValue> {
    if requires_advanced(id) && !flags.advanced_mode.0 {
        bail!("Advanced mode required");
    }
    match value {
        CapValue::Bool(_) => {}
        CapValue::Integer(number) => {
            if let Some(choices) = &constraints.choices {
                if !choices
                    .iter()
                    .any(|choice| choice.parse::<i64>().ok() == Some(*number))
                {
                    bail!("value is not a device choice");
                }
            } else {
                let (min, max) = constraints.hard.context("device bounds unavailable")?;
                if !(min..=max).contains(number) {
                    bail!("value is outside device bounds");
                }
            }
        }
        CapValue::Text(text) => {
            let choices = constraints
                .choices
                .as_ref()
                .context("device choices unavailable")?;
            if !choices.iter().any(|choice| choice == text) {
                bail!("value is not a device choice");
            }
        }
    }
    let setting = cap_to_setting(value)?;
    let metadata = CuratedMetadata {
        key: SettingKey::new("steamos-manager", &id.0),
        value_type: Some(setting.value_type()),
        limits: Limits {
            hard: constraints.hard.map(|(min, max)| (min as f64, max as f64)),
            soft: constraints.soft.map(|(min, max)| (min as f64, max as f64)),
            hard_exclusive_min: false,
        },
        apply: ApplyKind::Live,
        risky_visual: false,
    };
    SafetyGate::check(
        &setting,
        setting.value_type(),
        Some(&metadata),
        flags,
        confirmed,
    )?;
    Ok(setting)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        safety::{AdvancedMode, SafetyUnlock},
        traits::{Capability, LogSource, SystemInfo, Telemetry},
    };
    use std::collections::HashMap;

    struct Values(HashMap<String, CapValue>);
    impl SystemBackend for Values {
        fn capabilities(&self) -> Vec<Capability> {
            Vec::new()
        }
        fn read(&self, id: &CapabilityId) -> Result<CapValue> {
            self.0.get(&id.0).cloned().context("unknown capability")
        }
        fn write(&mut self, _id: &CapabilityId, _value: &CapValue) -> Result<()> {
            bail!("read-only")
        }
        fn telemetry(&self) -> Telemetry {
            Telemetry::default()
        }
        fn system_info(&self) -> SystemInfo {
            SystemInfo::default()
        }
        fn log_sources(&self) -> Vec<LogSource> {
            Vec::new()
        }
    }
    fn id(name: &str) -> CapabilityId {
        CapabilityId(format!("{INTERFACE_PREFIX}{name}"))
    }
    fn system(values: &[(&str, CapValue)]) -> Values {
        Values(
            values
                .iter()
                .map(|(name, value)| (format!("{INTERFACE_PREFIX}{name}"), value.clone()))
                .collect(),
        )
    }

    #[test]
    fn allowlist_matches_known_properties_only() {
        let tdp = format!("{INTERFACE_PREFIX}TdpLimit1");
        assert!(is_writable_property(&tdp, "TdpLimit"));
        assert!(!is_writable_property(&tdp, "TdpLimitMin"));
        assert!(!is_writable_property("other.TdpLimit1", "TdpLimit"));
        assert!(is_writable_interface(&tdp));
        assert!(!is_writable_interface(&format!(
            "{INTERFACE_PREFIX}WifiPowerManagement1"
        )));
    }

    #[test]
    fn tdp_limit_uses_reported_bounds() {
        let system = system(&[
            ("TdpLimit1.TdpLimitMin", CapValue::Integer(3)),
            ("TdpLimit1.TdpLimitMax", CapValue::Integer(15)),
        ]);
        let target = id("TdpLimit1.TdpLimit");
        let constraints = read_constraints(&system, &target);
        assert_eq!(constraints.hard, Some((3, 15)));
        let flags = SessionFlags::default();
        assert!(validate_capability_value(
            &target,
            &CapValue::Integer(14),
            &constraints,
            flags,
            true
        )
        .is_ok());
        assert!(validate_capability_value(
            &target,
            &CapValue::Integer(16),
            &constraints,
            flags,
            true
        )
        .is_err());
    }

    #[test]
    fn integer_without_bounds_or_choices_is_rejected() {
        let system = system(&[]);
        let target = id("TdpLimit1.TdpLimit");
        let constraints = read_constraints(&system, &target);
        assert_eq!(constraints, CapabilityConstraints::default());
        assert!(validate_capability_value(
            &target,
            &CapValue::Integer(10),
            &constraints,
            SessionFlags::default(),
            true
        )
        .is_err());
    }

    #[test]
    fn fan_control_state_uses_reported_or_fallback_choices() {
        let target = id("FanControl1.FanControlState");
        let reported = read_constraints(
            &system(&[(
                "FanControl1.AvailableFanControlStates",
                CapValue::Text("0\n1\n2".into()),
            )]),
            &target,
        );
        assert_eq!(
            reported.choices,
            Some(vec!["0".into(), "1".into(), "2".into()])
        );
        let fallback = read_constraints(&system(&[]), &target);
        assert_eq!(fallback.choices, Some(vec!["0".into(), "1".into()]));
        let flags = SessionFlags::default();
        assert!(
            validate_capability_value(&target, &CapValue::Integer(1), &fallback, flags, true)
                .is_ok()
        );
        assert!(
            validate_capability_value(&target, &CapValue::Integer(2), &fallback, flags, true)
                .is_err()
        );
    }

    #[test]
    fn max_charge_level_soft_minimum_needs_unlock() {
        let target = id("BatteryChargeLimit1.MaxChargeLevel");
        let constraints = read_constraints(
            &system(&[(
                "BatteryChargeLimit1.SuggestedMinimumLimit",
                CapValue::Integer(50),
            )]),
            &target,
        );
        assert_eq!(constraints.hard, Some((0, 100)));
        assert_eq!(constraints.soft, Some((50, 100)));
        let locked = SessionFlags::default();
        let unlocked = SessionFlags {
            safety_unlock: SafetyUnlock(true),
            advanced_mode: AdvancedMode(false),
        };
        let check = |value: i64, flags: SessionFlags, confirmed: bool| {
            validate_capability_value(
                &target,
                &CapValue::Integer(value),
                &constraints,
                flags,
                confirmed,
            )
        };
        assert!(check(80, locked, true).is_ok());
        assert!(check(30, locked, true).is_err());
        assert!(check(30, unlocked, false).is_err());
        assert!(check(30, unlocked, true).is_ok());
        assert!(check(0, unlocked, true).is_ok());
        assert!(check(-1, unlocked, true).is_err());
        assert!(check(101, unlocked, true).is_err());
        let without_hint = read_constraints(&system(&[]), &target);
        assert_eq!(without_hint.hard, Some((0, 100)));
        assert_eq!(without_hint.soft, None);
    }

    #[test]
    fn text_outside_available_choices_is_rejected() {
        let target = id("CpuScaling1.CpuScalingGovernor");
        let constraints = read_constraints(
            &system(&[(
                "CpuScaling1.AvailableCpuScalingGovernors",
                CapValue::Text("powersave\nschedutil".into()),
            )]),
            &target,
        );
        let advanced = SessionFlags {
            safety_unlock: SafetyUnlock(false),
            advanced_mode: AdvancedMode(true),
        };
        let value = CapValue::Text("schedutil".into());
        assert!(validate_capability_value(&target, &value, &constraints, advanced, true).is_ok());
        assert!(validate_capability_value(
            &target,
            &value,
            &constraints,
            SessionFlags::default(),
            true
        )
        .is_err());
        assert!(validate_capability_value(
            &target,
            &CapValue::Text("performance".into()),
            &constraints,
            advanced,
            true
        )
        .is_err());
        let missing = read_constraints(&system(&[]), &target);
        assert!(validate_capability_value(&target, &value, &missing, advanced, true).is_err());
    }
}
