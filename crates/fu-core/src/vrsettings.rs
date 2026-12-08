use crate::{
    backup::{atomic_write, BackupStore, FileSnapshot},
    schema::{parse_tolerant, setting_value},
    settings::{SettingKey, SettingValue, ValueType},
    traits::{BackendKind, SettingsBackend},
};
use anyhow::{bail, Result};
use serde_json::{Map, Value};
use std::{fs, path::PathBuf};

#[derive(Clone, Debug)]
pub struct JsonDocument {
    pub root: Value,
    pub indent: usize,
    pub trailing_newline: bool,
}

impl JsonDocument {
    pub fn parse(input: &str) -> Result<Self> {
        let root = parse_tolerant(input)?;
        if !root.is_object() {
            bail!("top level JSON object required");
        }
        let indent = input
            .lines()
            .find_map(|line| {
                let len = line.len() - line.trim_start_matches(' ').len();
                (len > 0).then_some(len)
            })
            .unwrap_or(2);
        Ok(Self {
            root,
            indent,
            trailing_newline: input.ends_with('\n'),
        })
    }
    pub fn get(&self, key: &SettingKey) -> Option<SettingValue> {
        self.root
            .get(&key.section)?
            .get(&key.key)
            .and_then(setting_value)
    }
    pub fn set(&mut self, key: &SettingKey, value: SettingValue) -> Result<()> {
        let sections = self
            .root
            .as_object_mut()
            .ok_or_else(|| anyhow::anyhow!("invalid root"))?;
        let section = sections
            .entry(&key.section)
            .or_insert_with(|| Value::Object(Map::new()));
        let values = section
            .as_object_mut()
            .ok_or_else(|| anyhow::anyhow!("invalid section"))?;
        values.insert(key.key.clone(), serde_json::to_value(value)?);
        Ok(())
    }
    pub fn remove(&mut self, key: &SettingKey) {
        if let Some(values) = self
            .root
            .get_mut(&key.section)
            .and_then(Value::as_object_mut)
        {
            values.remove(&key.key);
        }
    }
    pub fn render(&self) -> Result<String> {
        let indent = vec![b' '; self.indent];
        let formatter = serde_json::ser::PrettyFormatter::with_indent(&indent);
        let mut output = Vec::new();
        let mut serializer = serde_json::Serializer::with_formatter(&mut output, formatter);
        serde::Serialize::serialize(&self.root, &mut serializer)?;
        let mut text = String::from_utf8(output)?;
        if self.trailing_newline {
            text.push('\n');
        }
        Ok(text)
    }
}

#[derive(Clone, Debug)]
pub struct PreferencesDocument {
    pub document: JsonDocument,
}
impl PreferencesDocument {
    pub fn parse(input: &str) -> Result<Self> {
        Ok(Self {
            document: JsonDocument::parse(input)?,
        })
    }
    pub fn applications(&self) -> Vec<String> {
        self.document
            .root
            .as_object()
            .map(|apps| apps.keys().cloned().collect())
            .unwrap_or_default()
    }
    pub fn get(&self, app: &str, key: &str) -> Option<SettingValue> {
        self.document
            .root
            .get(app)?
            .get(key)
            .and_then(setting_value)
    }
    pub fn set_existing(&mut self, _app: &str, _key: &str, _value: SettingValue) -> Result<()> {
        bail!("preferences are read-only")
    }
    pub fn set_new(&mut self, _app: &str, _key: &str, _value: SettingValue) -> Result<()> {
        bail!("preferences are read-only")
    }
    pub fn render(&self) -> Result<String> {
        self.document.render()
    }
}

/// ファイルを書き込む前に競合検出とバックアップを実行する。
pub struct FileSettings {
    pub path: PathBuf,
    pub document: JsonDocument,
    pub snapshot: FileSnapshot,
    pub store: BackupStore,
    pub write_count: usize,
}
impl FileSettings {
    pub fn open(path: PathBuf, data_dir: &std::path::Path) -> Result<Self> {
        let text = fs::read_to_string(&path)?;
        Ok(Self {
            document: JsonDocument::parse(&text)?,
            snapshot: FileSnapshot::read(&path)?,
            store: BackupStore::new(data_dir),
            path,
            write_count: 0,
        })
    }
}
impl SettingsBackend for FileSettings {
    fn kind(&self) -> BackendKind {
        BackendKind::File
    }
    fn get(&self, key: &SettingKey, _ty: ValueType) -> Result<Option<SettingValue>> {
        Ok(self.document.get(key))
    }
    fn set(&mut self, key: &SettingKey, value: &SettingValue) -> Result<()> {
        self.document.set(key, value.clone())
    }
    fn remove(&mut self, key: &SettingKey) -> Result<()> {
        self.document.remove(key);
        Ok(())
    }
    fn flush(&mut self) -> Result<()> {
        let result = atomic_write(
            &self.path,
            self.document.render()?.as_bytes(),
            &self.snapshot,
            &self.store,
            "settings-change",
        );
        if let Err(error) = result {
            let current = fs::read_to_string(&self.path)?;
            self.document = JsonDocument::parse(&current)?;
            self.snapshot = FileSnapshot::read(&self.path)?;
            return Err(error);
        }
        self.snapshot = FileSnapshot::read(&self.path)?;
        self.write_count += 1;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserves_unknown_keys_and_order() {
        let mut doc = JsonDocument::parse("{\n    \"steamvr\": {\n        \"unknown\": 2,\n        \"motionSmoothing\": false\n    }\n}\n").unwrap();
        doc.set(
            &SettingKey::new("steamvr", "motionSmoothing"),
            SettingValue::Bool(true),
        )
        .unwrap();
        let text = doc.render().unwrap();
        assert!(text.find("unknown").unwrap() < text.find("motionSmoothing").unwrap());
        assert!(text.ends_with('\n'));
        assert_eq!(
            JsonDocument::parse(&text)
                .unwrap()
                .get(&SettingKey::new("steamvr", "unknown")),
            Some(SettingValue::I32(2))
        );
    }
    #[test]
    fn untouched_seventeen_digit_float_keeps_its_decimal_text() {
        let original = "{\n  \"steam.app.100001\": {\n    \"preferredRefreshRate\": 120.00000762939453,\n    \"worldScale\": 1.0000001192092896\n  }\n}\n";
        let mut document = JsonDocument::parse(original).unwrap();
        document
            .set(
                &SettingKey::new("steam.app.100001", "disableAsync"),
                SettingValue::Bool(false),
            )
            .unwrap();
        let rendered = document.render().unwrap();
        assert!(rendered.contains("120.00000762939453"));
        assert!(rendered.contains("1.0000001192092896"));
    }

    #[test]
    fn editing_existing_key_changes_only_its_line() {
        let original = "{\n  \"steamvr\": {\n    \"unknownBefore\": 0.12345678901234567,\n    \"analogGain\": 1.0,\n    \"customFlag\": true,\n    \"unknownAfter\": 0.98765432109876543\n  },\n  \"driver_custom\": {\n    \"precise\": 0.11111111111111111,\n    \"name\": \"kept\"\n  }\n}\n";
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("steamvr.vrsettings");
        fs::write(&path, original).unwrap();
        let mut backend = FileSettings::open(path.clone(), temp.path()).unwrap();
        backend
            .set(
                &SettingKey::new("steamvr", "analogGain"),
                &SettingValue::F32(1.2),
            )
            .unwrap();
        backend.flush().unwrap();
        let written = fs::read_to_string(&path).unwrap();
        let before: Vec<_> = original.lines().collect();
        let after: Vec<_> = written.lines().collect();
        assert_eq!(before.len(), after.len());
        let changed: Vec<_> = before
            .iter()
            .zip(after.iter())
            .enumerate()
            .filter(|(_, (old, new))| old != new)
            .map(|(index, _)| index)
            .collect();
        assert_eq!(changed, vec![3]);
        assert_eq!(after[3], "    \"analogGain\": 1.2,");
        for line in [
            "    \"unknownBefore\": 0.12345678901234567,",
            "    \"unknownAfter\": 0.98765432109876543",
            "    \"precise\": 0.11111111111111111,",
        ] {
            assert!(after.contains(&line), "{line}");
        }
        assert!(written.ends_with('\n'));
    }

    #[test]
    fn preferences_are_read_only() {
        let text = r#"{"steam_frame":{"preferResolution":2048},"other_hmd":{"unknown":true}}"#;
        let mut doc = PreferencesDocument::parse(text).unwrap();
        assert_eq!(
            doc.get("steam_frame", "preferResolution"),
            Some(SettingValue::I32(2048))
        );
        assert!(doc
            .set_existing("steam_frame", "preferResolution", SettingValue::I32(3072))
            .is_err());
        assert!(doc
            .set_new("steam_frame", "another", SettingValue::Bool(true))
            .is_err());
        assert_eq!(
            doc.get("steam_frame", "preferResolution"),
            Some(SettingValue::I32(2048))
        );
    }
    #[test]
    fn file_backend_discards_unwritten_change_after_conflict() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("steamvr.vrsettings");
        fs::write(&path, r#"{"steamvr":{"motionSmoothing":false}}"#).unwrap();
        let mut backend = FileSettings::open(path.clone(), temp.path()).unwrap();
        let key = SettingKey::new("steamvr", "motionSmoothing");
        backend.set(&key, &SettingValue::Bool(true)).unwrap();
        fs::write(
            &path,
            r#"{"steamvr":{"motionSmoothing":false,"external":1}}"#,
        )
        .unwrap();
        assert!(backend.flush().is_err());
        assert_eq!(
            backend.get(&key, ValueType::Bool).unwrap(),
            Some(SettingValue::Bool(false))
        );
        assert_eq!(
            backend
                .document
                .get(&SettingKey::new("steamvr", "external")),
            Some(SettingValue::I32(1))
        );
    }
}
