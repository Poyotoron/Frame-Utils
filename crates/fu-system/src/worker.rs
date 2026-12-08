//! 端末機能の読み書きを画面とは別のスレッドで実行する。

use fu_core::{
    capability::{read_constraints, validate_capability_value, CapabilityConstraints},
    safety::SessionFlags,
    traits::{CapValue, CapabilityId, SystemBackend},
};
use std::{
    sync::mpsc::{self, Receiver, Sender},
    time::Duration,
};

/// 画面に表示する 1 件分の機能。
#[derive(Clone, Debug, PartialEq)]
pub struct CapabilityRow {
    pub id: String,
    pub value: Result<CapValue, String>,
    pub writable: bool,
}

/// 書き込みで変わった値。
#[derive(Clone, Debug, PartialEq)]
pub struct HardwareChange {
    pub id: CapabilityId,
    pub old: CapValue,
    pub new: CapValue,
}

/// 以前の値へ戻す要求。現在値が `expected_current` と一致するときだけ書き込む。
#[derive(Clone, Debug, PartialEq)]
pub struct HardwareRevert {
    pub id: CapabilityId,
    pub expected_current: CapValue,
    pub restore: CapValue,
}

#[derive(Clone, Debug)]
pub enum SystemCmd {
    /// 機能を調べ直し、一覧と現在値を返す。
    Probe,
    /// 一覧と現在値を返す。
    ReadAll,
    /// 編集画面に必要な現在値と制約を返す。
    OpenEditor(CapabilityId),
    /// 現在値が `expected_old` と一致するときだけ書き込む。
    Write {
        id: CapabilityId,
        expected_old: CapValue,
        new_value: CapValue,
        note: String,
        flags: SessionFlags,
        confirmed: bool,
    },
    /// 複数の値をまとめて書き込み、途中で失敗したら書き込んだ分を戻す。
    ApplyHardwareEntries {
        request: u64,
        entries: Vec<(CapabilityId, CapValue)>,
        flags: SessionFlags,
        confirmed: bool,
    },
    /// 複数の値を以前の値へ戻し、途中で失敗したら戻した分を元に戻す。
    RevertHardwareEntries {
        request: u64,
        entries: Vec<HardwareRevert>,
        flags: SessionFlags,
        confirmed: bool,
    },
}

#[derive(Clone, Debug)]
pub enum SystemResult {
    Capabilities(Vec<CapabilityRow>),
    Editor {
        id: CapabilityId,
        current: Result<CapValue, String>,
        constraints: CapabilityConstraints,
    },
    Written {
        id: CapabilityId,
        old: CapValue,
        new: CapValue,
        note: String,
        result: Result<(), String>,
    },
    HardwareApplied {
        request: u64,
        result: Result<Vec<HardwareChange>, String>,
    },
    HardwareReverted {
        request: u64,
        result: Result<Vec<HardwareChange>, String>,
    },
}

fn rows(system: &dyn SystemBackend) -> Vec<CapabilityRow> {
    system
        .capabilities()
        .into_iter()
        .map(|capability| CapabilityRow {
            value: system
                .read(&capability.id)
                .map_err(|error| error.to_string()),
            id: capability.id.0,
            writable: capability.writable,
        })
        .collect()
}

fn ensure_writable(system: &dyn SystemBackend, id: &CapabilityId) -> anyhow::Result<()> {
    if !system
        .capabilities()
        .iter()
        .any(|capability| capability.id == *id && capability.writable)
    {
        anyhow::bail!("capability is read-only");
    }
    Ok(())
}

/// 値を検証し、現在値を確かめてから書き込む。
fn checked_write(
    system: &mut dyn SystemBackend,
    id: &CapabilityId,
    expected: &CapValue,
    value: &CapValue,
    flags: SessionFlags,
    confirmed: bool,
) -> anyhow::Result<()> {
    ensure_writable(system, id)?;
    let constraints = read_constraints(system, id);
    validate_capability_value(id, value, &constraints, flags, confirmed)?;
    if system.read(id)? != *expected {
        anyhow::bail!("capability changed outside the app");
    }
    system.write(id, value)
}

/// 書き込みを順に行い、失敗したら書き込んだ分を逆順で戻す。
fn write_all(
    system: &mut dyn SystemBackend,
    changes: Vec<HardwareChange>,
) -> anyhow::Result<Vec<HardwareChange>> {
    for (index, change) in changes.iter().enumerate() {
        if let Err(error) = system.write(&change.id, &change.new) {
            for applied in changes[..index].iter().rev() {
                if let Err(rollback) = system.write(&applied.id, &applied.old) {
                    tracing::warn!(id = %applied.id.0, %rollback, "端末機能を元に戻せません");
                }
            }
            return Err(error);
        }
    }
    Ok(changes)
}

/// 1 件の命令を処理する。スレッドを使わない検証にも使う。
pub fn handle(system: &mut dyn SystemBackend, command: SystemCmd) -> SystemResult {
    match command {
        SystemCmd::Probe => {
            system.probe();
            SystemResult::Capabilities(rows(system))
        }
        SystemCmd::ReadAll => SystemResult::Capabilities(rows(system)),
        SystemCmd::OpenEditor(id) => SystemResult::Editor {
            current: system.read(&id).map_err(|error| error.to_string()),
            constraints: read_constraints(system, &id),
            id,
        },
        SystemCmd::Write {
            id,
            expected_old,
            new_value,
            note,
            flags,
            confirmed,
        } => SystemResult::Written {
            result: checked_write(system, &id, &expected_old, &new_value, flags, confirmed)
                .map_err(|error| error.to_string()),
            id,
            old: expected_old,
            new: new_value,
            note,
        },
        SystemCmd::ApplyHardwareEntries {
            request,
            entries,
            flags,
            confirmed,
        } => {
            let result = (|| {
                let mut changes = Vec::new();
                for (id, value) in entries {
                    ensure_writable(system, &id)?;
                    let constraints = read_constraints(system, &id);
                    validate_capability_value(&id, &value, &constraints, flags, confirmed)?;
                    let old = system.read(&id)?;
                    changes.push(HardwareChange {
                        id,
                        old,
                        new: value,
                    });
                }
                write_all(system, changes)
            })();
            SystemResult::HardwareApplied {
                request,
                result: result.map_err(|error| error.to_string()),
            }
        }
        SystemCmd::RevertHardwareEntries {
            request,
            entries,
            flags,
            confirmed,
        } => {
            let result = (|| {
                let mut changes = Vec::new();
                for entry in entries {
                    ensure_writable(system, &entry.id)?;
                    let constraints = read_constraints(system, &entry.id);
                    validate_capability_value(
                        &entry.id,
                        &entry.restore,
                        &constraints,
                        flags,
                        confirmed,
                    )?;
                    if system.read(&entry.id)? != entry.expected_current {
                        anyhow::bail!("capability changed outside the app");
                    }
                    changes.push(HardwareChange {
                        id: entry.id,
                        old: entry.expected_current,
                        new: entry.restore,
                    });
                }
                write_all(system, changes)
            })();
            SystemResult::HardwareReverted {
                request,
                result: result.map_err(|error| error.to_string()),
            }
        }
    }
}

/// 端末機能を所有するスレッドと、その送受信口。
pub struct SystemWorker {
    tx: Sender<SystemCmd>,
    rx: Receiver<SystemResult>,
    next_request: u64,
}
impl SystemWorker {
    pub fn spawn(mut system: Box<dyn SystemBackend>) -> Self {
        let (tx, command_rx) = mpsc::channel::<SystemCmd>();
        let (result_tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("system-worker".into())
            .spawn(move || {
                for command in command_rx {
                    if result_tx.send(handle(system.as_mut(), command)).is_err() {
                        break;
                    }
                }
            })
            .expect("system worker thread could not be started");
        Self {
            tx,
            rx,
            next_request: 0,
        }
    }
    pub fn send(&self, command: SystemCmd) -> anyhow::Result<()> {
        self.tx
            .send(command)
            .map_err(|_| anyhow::anyhow!("system worker stopped"))
    }
    pub fn try_recv(&self) -> Option<SystemResult> {
        self.rx.try_recv().ok()
    }
    pub fn recv_timeout(&self, timeout: Duration) -> Option<SystemResult> {
        self.rx.recv_timeout(timeout).ok()
    }
    pub fn next_request(&mut self) -> u64 {
        self.next_request += 1;
        self.next_request
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fu_core::traits::{Capability, LogSource, SystemInfo, Telemetry};
    use std::collections::HashMap;

    const TDP: &str = "com.steampowered.SteamOSManager1.TdpLimit1.TdpLimit";
    const CHARGE: &str = "com.steampowered.SteamOSManager1.BatteryChargeLimit1.MaxChargeLevel";

    #[derive(Default)]
    struct Fake {
        capabilities: Vec<Capability>,
        values: HashMap<String, CapValue>,
        fail_write_for: Option<String>,
    }
    impl SystemBackend for Fake {
        fn capabilities(&self) -> Vec<Capability> {
            self.capabilities.clone()
        }
        fn read(&self, id: &CapabilityId) -> anyhow::Result<CapValue> {
            self.values
                .get(&id.0)
                .cloned()
                .ok_or_else(|| anyhow::anyhow!("unknown capability"))
        }
        fn write(&mut self, id: &CapabilityId, value: &CapValue) -> anyhow::Result<()> {
            if self.fail_write_for.as_deref() == Some(id.0.as_str()) {
                anyhow::bail!("injected write failure");
            }
            self.values.insert(id.0.clone(), value.clone());
            Ok(())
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
    fn fake() -> Fake {
        let mut fake = Fake::default();
        for (name, writable, value) in [
            (TDP, true, 12),
            (
                "com.steampowered.SteamOSManager1.TdpLimit1.TdpLimitMin",
                false,
                3,
            ),
            (
                "com.steampowered.SteamOSManager1.TdpLimit1.TdpLimitMax",
                false,
                15,
            ),
            (CHARGE, true, 80),
        ] {
            fake.capabilities.push(Capability {
                id: CapabilityId(name.into()),
                writable,
                signature: "u".into(),
            });
            fake.values.insert(name.into(), CapValue::Integer(value));
        }
        fake
    }
    fn id(name: &str) -> CapabilityId {
        CapabilityId(name.into())
    }

    #[test]
    fn write_checks_expected_value_and_bounds() {
        let mut system = fake();
        let write = |system: &mut Fake, expected: i64, value: i64| match handle(
            system,
            SystemCmd::Write {
                id: id(TDP),
                expected_old: CapValue::Integer(expected),
                new_value: CapValue::Integer(value),
                note: "edit".into(),
                flags: SessionFlags::default(),
                confirmed: true,
            },
        ) {
            SystemResult::Written { result, .. } => result,
            _ => unreachable!(),
        };
        assert!(write(&mut system, 12, 20).is_err());
        assert!(write(&mut system, 11, 14).is_err());
        assert_eq!(system.values[TDP], CapValue::Integer(12));
        assert!(write(&mut system, 12, 14).is_ok());
        assert_eq!(system.values[TDP], CapValue::Integer(14));
    }

    #[test]
    fn apply_rolls_back_when_a_later_write_fails() {
        let mut system = fake();
        system.fail_write_for = Some(CHARGE.into());
        let result = handle(
            &mut system,
            SystemCmd::ApplyHardwareEntries {
                request: 1,
                entries: vec![
                    (id(TDP), CapValue::Integer(14)),
                    (id(CHARGE), CapValue::Integer(90)),
                ],
                flags: SessionFlags::default(),
                confirmed: true,
            },
        );
        assert!(matches!(
            result,
            SystemResult::HardwareApplied {
                request: 1,
                result: Err(_)
            }
        ));
        assert_eq!(system.values[TDP], CapValue::Integer(12));
    }

    #[test]
    fn revert_requires_matching_current_value() {
        let mut system = fake();
        let revert = |system: &mut Fake, expected: i64| match handle(
            system,
            SystemCmd::RevertHardwareEntries {
                request: 2,
                entries: vec![HardwareRevert {
                    id: id(TDP),
                    expected_current: CapValue::Integer(expected),
                    restore: CapValue::Integer(10),
                }],
                flags: SessionFlags::default(),
                confirmed: true,
            },
        ) {
            SystemResult::HardwareReverted { result, .. } => result,
            _ => unreachable!(),
        };
        assert!(revert(&mut system, 13).is_err());
        assert_eq!(system.values[TDP], CapValue::Integer(12));
        assert!(revert(&mut system, 12).is_ok());
        assert_eq!(system.values[TDP], CapValue::Integer(10));
    }

    #[test]
    fn editor_returns_current_value_and_constraints() {
        let mut system = fake();
        match handle(&mut system, SystemCmd::OpenEditor(id(CHARGE))) {
            SystemResult::Editor {
                current,
                constraints,
                ..
            } => {
                assert_eq!(current, Ok(CapValue::Integer(80)));
                assert_eq!(constraints.hard, Some((0, 100)));
            }
            _ => unreachable!(),
        }
    }

    #[test]
    fn empty_backend_reports_no_capabilities() {
        let worker = SystemWorker::spawn(Box::new(Fake::default()));
        worker.send(SystemCmd::Probe).unwrap();
        match worker.recv_timeout(Duration::from_secs(5)) {
            Some(SystemResult::Capabilities(rows)) => assert!(rows.is_empty()),
            _ => panic!("unexpected worker result"),
        }
    }
}
