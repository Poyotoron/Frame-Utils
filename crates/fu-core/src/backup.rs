use crate::{
    safety::{SafetyGate, SessionFlags},
    schema::Schema,
    settings::{SettingKey, SettingValue},
    traits::SettingsBackend,
    vrsettings::JsonDocument,
};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    time::SystemTime,
};
use time::{format_description::well_known::Rfc3339, OffsetDateTime};

pub fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

#[derive(Clone, Debug)]
pub struct FileSnapshot {
    pub hash: String,
    pub modified: SystemTime,
}
impl FileSnapshot {
    pub fn read(path: &Path) -> Result<Self> {
        let metadata = fs::metadata(path)?;
        Ok(Self {
            hash: sha256(&fs::read(path)?),
            modified: metadata.modified()?,
        })
    }
    pub fn matches(&self, path: &Path) -> Result<bool> {
        let current = Self::read(path)?;
        Ok(self.hash == current.hash && self.modified == current.modified)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BackupEntry {
    pub file: String,
    pub target_path: PathBuf,
    pub sha256: String,
    pub size: u64,
    pub reason: String,
    pub app_version: String,
    pub original: bool,
}

pub struct BackupStore {
    pub root: PathBuf,
    pub retention: usize,
}
impl BackupStore {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            root: data_dir.join("backups"),
            retention: 30,
        }
    }
    fn target_dir(&self, target: &Path) -> PathBuf {
        self.root.join(sha256(target.to_string_lossy().as_bytes()))
    }
    pub fn entries(&self, target: &Path) -> Result<Vec<BackupEntry>> {
        let path = self.target_dir(target).join("index.json");
        if !path.exists() {
            return Ok(Vec::new());
        }
        Ok(serde_json::from_slice(&fs::read(path)?)?)
    }
    pub fn create(&self, target: &Path, reason: &str) -> Result<BackupEntry> {
        let bytes = fs::read(target)?;
        let dir = self.target_dir(target);
        fs::create_dir_all(&dir)?;
        let mut entries = self.entries(target)?;
        let original = entries.is_empty();
        let stamp = OffsetDateTime::now_utc().format(&time::macros::format_description!(
            "[year][month][day]T[hour][minute][second]Z"
        ))?;
        let safe_reason: String = reason
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let mut sequence = 0_u32;
        let file = loop {
            let file = format!("{stamp}-{safe_reason}-{sequence}.json");
            let path = dir.join(&file);
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(mut output) => {
                    output.write_all(&bytes)?;
                    output.sync_all()?;
                    break file;
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => sequence += 1,
                Err(error) => return Err(error.into()),
            }
        };
        let entry = BackupEntry {
            file,
            target_path: target.to_path_buf(),
            sha256: sha256(&bytes),
            size: bytes.len() as u64,
            reason: reason.into(),
            app_version: env!("CARGO_PKG_VERSION").into(),
            original,
        };
        entries.push(entry.clone());
        let mut remaining = entries.iter().filter(|item| !item.original).count();
        while remaining > self.retention {
            if let Some(index) = entries.iter().position(|item| !item.original) {
                let old = entries.remove(index);
                fs::remove_file(dir.join(old.file))?;
                remaining -= 1;
            }
        }
        let index_bytes = serde_json::to_vec_pretty(&entries)?;
        let mut index = tempfile::NamedTempFile::new_in(&dir)?;
        index.write_all(&index_bytes)?;
        index.as_file().sync_all()?;
        index.persist(dir.join("index.json"))?;
        Ok(entry)
    }
    pub fn verified_bytes(&self, target: &Path, entry: &BackupEntry) -> Result<Vec<u8>> {
        if entry.target_path != target {
            bail!("backup target mismatch");
        }
        let bytes = fs::read(self.target_dir(target).join(&entry.file))?;
        if sha256(&bytes) != entry.sha256 || bytes.len() as u64 != entry.size {
            bail!("backup checksum mismatch");
        }
        Ok(bytes)
    }
    pub fn restore(
        &self,
        target: &Path,
        entry: &BackupEntry,
        snapshot: &FileSnapshot,
    ) -> Result<()> {
        let bytes = self.verified_bytes(target, entry)?;
        atomic_write(target, &bytes, snapshot, self, "before-restore")
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WriteStage {
    BeforeTempWrite,
    BeforeRename,
    AfterRename,
}

pub fn atomic_write(
    target: &Path,
    bytes: &[u8],
    snapshot: &FileSnapshot,
    store: &BackupStore,
    reason: &str,
) -> Result<()> {
    atomic_write_with_hook(target, bytes, snapshot, store, reason, |_| Ok(()))
}

pub fn atomic_write_with_hook<F: Fn(WriteStage) -> Result<()>>(
    target: &Path,
    bytes: &[u8],
    snapshot: &FileSnapshot,
    store: &BackupStore,
    reason: &str,
    hook: F,
) -> Result<()> {
    if !snapshot.matches(target)? {
        bail!("external file change detected");
    }
    JsonDocument::parse(std::str::from_utf8(bytes)?)?;
    let backup = store.create(target, reason)?;
    let parent = target.parent().context("target has no parent")?;
    hook(WriteStage::BeforeTempWrite)?;
    let mut temp = tempfile::Builder::new()
        .prefix(&format!(
            "{}.tmp-{}-",
            target.file_name().unwrap_or_default().to_string_lossy(),
            std::process::id()
        ))
        .tempfile_in(parent)?;
    temp.write_all(bytes)?;
    temp.as_file()
        .set_permissions(fs::metadata(target)?.permissions())?;
    temp.as_file().sync_all()?;
    hook(WriteStage::BeforeRename)?;
    temp.persist(target)?;
    #[cfg(target_os = "linux")]
    fs::File::open(parent)?.sync_all()?;
    let verification = (|| {
        hook(WriteStage::AfterRename)?;
        JsonDocument::parse(&fs::read_to_string(target)?)?;
        Ok::<(), anyhow::Error>(())
    })();
    if let Err(error) = verification {
        let original = store.verified_bytes(target, &backup)?;
        let mut rollback = tempfile::NamedTempFile::new_in(parent)?;
        rollback.write_all(&original)?;
        rollback
            .as_file()
            .set_permissions(fs::metadata(target)?.permissions())?;
        rollback.as_file().sync_all()?;
        rollback.persist(target)?;
        return Err(error);
    }
    Ok(())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Change {
    pub time: String,
    pub target: String,
    pub key: SettingKey,
    pub old: Option<SettingValue>,
    pub new: Option<SettingValue>,
}
pub struct ChangeJournal {
    pub path: PathBuf,
}
impl ChangeJournal {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            path: data_dir.join("journal.jsonl"),
        }
    }
    pub fn append(&self, change: &Change) -> Result<()> {
        fs::create_dir_all(self.path.parent().context("journal has no parent")?)?;
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)?;
        serde_json::to_writer(&mut file, change)?;
        file.write_all(b"\n")?;
        file.sync_all()?;
        Ok(())
    }
    pub fn read(&self) -> Result<Vec<Change>> {
        if !self.path.exists() {
            return Ok(Vec::new());
        }
        fs::read_to_string(&self.path)?
            .lines()
            .map(|line| Ok(serde_json::from_str(line)?))
            .collect()
    }
    pub fn record(
        &self,
        target: &str,
        key: SettingKey,
        old: Option<SettingValue>,
        new: Option<SettingValue>,
    ) -> Result<()> {
        self.append(&Change {
            time: OffsetDateTime::now_utc().format(&Rfc3339)?,
            target: target.into(),
            key,
            old,
            new,
        })
    }
    pub fn undo_last(
        &self,
        backend: &mut dyn SettingsBackend,
        schema: &Schema,
        flags: SessionFlags,
        confirmed: bool,
    ) -> Result<()> {
        let changes = self.read()?;
        let change = changes.last().context("journal is empty")?;
        let entry = schema
            .entries
            .iter()
            .find(|item| item.key == change.key)
            .context("unknown key")?;
        if let Some(value) = &change.old {
            SafetyGate::check(
                value,
                entry.value_type,
                entry.curated.as_ref(),
                flags,
                confirmed,
            )?;
            backend.set(&change.key, value)?;
        } else {
            backend.remove(&change.key)?;
        }
        backend.flush()
    }
}

/// 現在のファイルとバックアップを比較し、安全に扱える値の変更を列挙する。
pub fn live_restore_plan(
    current: &JsonDocument,
    backup: &JsonDocument,
) -> Vec<(SettingKey, Option<SettingValue>)> {
    let mut plan = Vec::new();
    if let Some(sections) = backup.root.as_object() {
        for (section, values) in sections {
            if let Some(values) = values.as_object() {
                for (key, value) in values {
                    let id = SettingKey::new(section, key);
                    if current.root.get(section).and_then(|s| s.get(key)) != Some(value) {
                        if let Some(value) = crate::schema::setting_value(value) {
                            plan.push((id, Some(value)));
                        }
                    }
                }
            }
        }
    }
    if let Some(sections) = current.root.as_object() {
        for (section, values) in sections {
            if let Some(values) = values.as_object() {
                for key in values.keys() {
                    if backup.root.get(section).and_then(|s| s.get(key)).is_none()
                        && current
                            .root
                            .get(section)
                            .and_then(|s| s.get(key))
                            .and_then(crate::schema::setting_value)
                            .is_some()
                    {
                        plan.push((SettingKey::new(section, key), None));
                    }
                }
            }
        }
    }
    plan
}

/// 安全確認後、列挙済みの変更をライブ設定に適用する。
pub fn apply_live_restore_plan(
    backend: &mut dyn SettingsBackend,
    plan: &[(SettingKey, Option<SettingValue>)],
    schema: &Schema,
    flags: SessionFlags,
    confirmed: bool,
) -> Result<()> {
    let mut previous = Vec::new();
    for (key, new) in plan {
        let entry = schema.entries.iter().find(|entry| entry.key == *key);
        let expected = entry
            .map(|entry| entry.value_type)
            .or_else(|| new.as_ref().map(SettingValue::value_type))
            .context("restore key has no type")?;
        let old = backend.get(key, expected)?;
        if let Some(value) = new.as_ref().or(old.as_ref()) {
            SafetyGate::check(
                value,
                expected,
                entry.and_then(|entry| entry.curated.as_ref()),
                flags,
                confirmed,
            )?;
        }
        previous.push(old);
    }
    let mut applied = 0;
    let result = (|| {
        for (key, new) in plan {
            match new {
                Some(value) => backend.set(key, value)?,
                None => backend.remove(key)?,
            }
            applied += 1;
        }
        backend.flush()
    })();
    if let Err(error) = result {
        for ((key, _), old) in plan[..applied].iter().zip(previous[..applied].iter()).rev() {
            match old {
                Some(value) => backend.set(key, value)?,
                None => backend.remove(key)?,
            }
        }
        backend.flush()?;
        return Err(error);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn write_conflict_and_failure_preserve_original() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("settings.json");
        let original = b"{\"a\":1}\n";
        fs::write(&path, original).unwrap();
        let snapshot = FileSnapshot::read(&path).unwrap();
        let store = BackupStore::new(temp.path());
        for stage in [
            WriteStage::BeforeTempWrite,
            WriteStage::BeforeRename,
            WriteStage::AfterRename,
        ] {
            let result = atomic_write_with_hook(
                &path,
                b"{\"a\":2}\n",
                &snapshot,
                &store,
                "test",
                |current| {
                    if current == stage {
                        bail!("injected failure");
                    }
                    Ok(())
                },
            );
            assert!(result.is_err());
            assert_eq!(fs::read(&path).unwrap(), original);
        }
        fs::write(&path, b"{\"a\":3}\n").unwrap();
        assert!(atomic_write(&path, b"{\"a\":2}\n", &snapshot, &store, "test").is_err());
        assert_eq!(fs::read(&path).unwrap(), b"{\"a\":3}\n");
    }
    #[test]
    fn original_survives_retention_and_corruption_is_rejected() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("settings.json");
        fs::write(&path, b"{}\n").unwrap();
        let mut store = BackupStore::new(temp.path());
        store.retention = 2;
        let original = store.create(&path, "original").unwrap();
        for _ in 0..5 {
            store.create(&path, "change").unwrap();
        }
        let entries = store.entries(&path).unwrap();
        assert_eq!(entries.len(), 3);
        assert!(entries
            .iter()
            .any(|entry| entry.original && entry.file == original.file));
        let original_path = store.target_dir(&path).join(&original.file);
        fs::write(original_path, b"corrupt").unwrap();
        assert!(store.verified_bytes(&path, &original).is_err());
    }
    #[test]
    fn live_plan_updates_and_removes_keys() {
        let current = JsonDocument::parse(r#"{"steamvr":{"a":1,"b":2}}"#).unwrap();
        let backup = JsonDocument::parse(r#"{"steamvr":{"a":3}}"#).unwrap();
        let plan = live_restore_plan(&current, &backup);
        assert_eq!(
            plan,
            vec![
                (SettingKey::new("steamvr", "a"), Some(SettingValue::I32(3))),
                (SettingKey::new("steamvr", "b"), None)
            ]
        );
    }
    use crate::{
        safety::{AdvancedMode, SafetyUnlock},
        settings::ValueType,
        traits::BackendKind,
    };
    use std::collections::HashMap;

    #[derive(Default)]
    struct Memory {
        values: HashMap<SettingKey, SettingValue>,
        fail_flush: bool,
        flushes: usize,
    }
    impl SettingsBackend for Memory {
        fn kind(&self) -> BackendKind {
            BackendKind::Live
        }
        fn get(&self, key: &SettingKey, _ty: ValueType) -> Result<Option<SettingValue>> {
            Ok(self.values.get(key).cloned())
        }
        fn set(&mut self, key: &SettingKey, value: &SettingValue) -> Result<()> {
            self.values.insert(key.clone(), value.clone());
            Ok(())
        }
        fn remove(&mut self, key: &SettingKey) -> Result<()> {
            self.values.remove(key);
            Ok(())
        }
        fn flush(&mut self) -> Result<()> {
            self.flushes += 1;
            if self.fail_flush && self.flushes == 1 {
                bail!("injected flush failure");
            }
            Ok(())
        }
    }
    fn curated_schema() -> Schema {
        let user = crate::schema::parse_tolerant(
            r#"{"steamvr":{"analogGain":1.0,"motionSmoothing":false}}"#,
        )
        .unwrap();
        Schema::scan(Path::new("missing-runtime"), Some(&user)).unwrap()
    }

    #[test]
    fn restore_creates_pre_restore_backup_and_restores_bytes() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("steamvr.vrsettings");
        let original = b"{\"steamvr\":{\"analogGain\":1.0}}\n";
        fs::write(&path, original).unwrap();
        let store = BackupStore::new(temp.path());
        let entry = store.create(&path, "original").unwrap();
        fs::write(&path, b"{\"steamvr\":{\"analogGain\":1.4}}\n").unwrap();
        let snapshot = FileSnapshot::read(&path).unwrap();
        store.restore(&path, &entry, &snapshot).unwrap();
        assert_eq!(fs::read(&path).unwrap(), original);
        let entries = store.entries(&path).unwrap();
        let before = entries
            .iter()
            .find(|item| item.reason == "before-restore")
            .unwrap();
        assert_eq!(
            store.verified_bytes(&path, before).unwrap(),
            b"{\"steamvr\":{\"analogGain\":1.4}}\n"
        );
    }

    #[test]
    fn live_restore_plan_applies_and_rolls_back_on_flush_failure() {
        let schema = curated_schema();
        let gain = SettingKey::new("steamvr", "analogGain");
        let motion = SettingKey::new("steamvr", "motionSmoothing");
        let plan = vec![
            (gain.clone(), Some(SettingValue::F32(1.0))),
            (motion.clone(), None),
        ];
        let mut backend = Memory::default();
        backend.values.insert(gain.clone(), SettingValue::F32(1.3));
        backend
            .values
            .insert(motion.clone(), SettingValue::Bool(true));
        let initial = backend.values.clone();
        backend.fail_flush = true;
        assert!(apply_live_restore_plan(
            &mut backend,
            &plan,
            &schema,
            SessionFlags::default(),
            true
        )
        .is_err());
        assert_eq!(backend.values, initial);
        backend.flushes = 0;
        backend.fail_flush = false;
        apply_live_restore_plan(&mut backend, &plan, &schema, SessionFlags::default(), true)
            .unwrap();
        assert_eq!(backend.values.get(&gain), Some(&SettingValue::F32(1.0)));
        assert_eq!(backend.values.get(&motion), None);
    }

    #[test]
    fn live_restore_and_undo_enforce_safety_gate() {
        let schema = curated_schema();
        let custom = SettingKey::new("driver_custom", "level");
        let mut backend = Memory::default();
        backend.values.insert(custom.clone(), SettingValue::I32(1));
        let plan = vec![(custom.clone(), Some(SettingValue::I32(5)))];
        assert!(apply_live_restore_plan(
            &mut backend,
            &plan,
            &schema,
            SessionFlags::default(),
            true
        )
        .is_err());
        assert_eq!(backend.values.get(&custom), Some(&SettingValue::I32(1)));
        let advanced = SessionFlags {
            safety_unlock: SafetyUnlock(false),
            advanced_mode: AdvancedMode(true),
        };
        apply_live_restore_plan(&mut backend, &plan, &schema, advanced, true).unwrap();
        assert_eq!(backend.values.get(&custom), Some(&SettingValue::I32(5)));

        let temp = tempfile::tempdir().unwrap();
        let journal = ChangeJournal::new(temp.path());
        let gain = SettingKey::new("steamvr", "analogGain");
        journal
            .record(
                "steamvr",
                gain.clone(),
                Some(SettingValue::F32(1.8)),
                Some(SettingValue::F32(1.0)),
            )
            .unwrap();
        backend.values.insert(gain.clone(), SettingValue::F32(1.0));
        assert!(journal
            .undo_last(&mut backend, &schema, SessionFlags::default(), true)
            .is_err());
        assert_eq!(backend.values.get(&gain), Some(&SettingValue::F32(1.0)));
        let unlocked = SessionFlags {
            safety_unlock: SafetyUnlock(true),
            advanced_mode: AdvancedMode(false),
        };
        journal
            .undo_last(&mut backend, &schema, unlocked, true)
            .unwrap();
        assert_eq!(backend.values.get(&gain), Some(&SettingValue::F32(1.8)));
    }

    #[test]
    fn live_plan_never_deletes_unsupported_values() {
        let current = JsonDocument::parse(
            r#"{"steamvr":{"array":[1],"object":{"a":1},"nil":null,"large":2147483648,"safe":2}}"#,
        )
        .unwrap();
        let backup = JsonDocument::parse(
            r#"{"steamvr":{"array":[2],"object":{"b":2},"nil":null,"large":2147483649}}"#,
        )
        .unwrap();
        let plan = live_restore_plan(&current, &backup);
        assert_eq!(plan, vec![(SettingKey::new("steamvr", "safe"), None)]);
    }
}
