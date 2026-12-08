use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

use crate::settings::{ApplyKind, SettingKey, SettingValue, ValueType};
use anyhow::{bail, Result};
use serde_json::Value;

/// コメントと末尾カンマを取り除く。文字列リテラル内の // や /*、カンマはそのまま保持する。
pub fn preprocess_json(input: &str) -> Result<String> {
    let bytes = input.as_bytes();
    let mut output = Vec::with_capacity(bytes.len());
    let mut i = 0;
    let mut in_string = false;
    let mut escaped = false;
    while i < bytes.len() {
        let byte = bytes[i];
        if in_string {
            output.push(byte);
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                in_string = false;
            }
            i += 1;
            continue;
        }
        if byte == b'"' {
            in_string = true;
            output.push(byte);
            i += 1;
            continue;
        }
        if byte == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if byte == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            i += 2;
            let mut closed = false;
            while i + 1 < bytes.len() {
                if bytes[i] == b'*' && bytes[i + 1] == b'/' {
                    i += 2;
                    closed = true;
                    break;
                }
                i += 1;
            }
            if !closed {
                bail!("unterminated block comment");
            }
            output.push(b' ');
            continue;
        }
        if byte == b',' {
            let mut j = i + 1;
            loop {
                while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
                if j + 1 < bytes.len() && bytes[j] == b'/' && bytes[j + 1] == b'/' {
                    j += 2;
                    while j < bytes.len() && bytes[j] != b'\n' {
                        j += 1;
                    }
                } else if j + 1 < bytes.len() && bytes[j] == b'/' && bytes[j + 1] == b'*' {
                    j += 2;
                    let mut closed = false;
                    while j + 1 < bytes.len() {
                        if bytes[j] == b'*' && bytes[j + 1] == b'/' {
                            j += 2;
                            closed = true;
                            break;
                        }
                        j += 1;
                    }
                    if !closed {
                        bail!("unterminated block comment");
                    }
                } else {
                    break;
                }
            }
            if j < bytes.len() && (bytes[j] == b'}' || bytes[j] == b']') {
                i += 1;
                continue;
            }
        }
        output.push(byte);
        i += 1;
    }
    if in_string {
        bail!("unterminated string");
    }
    Ok(String::from_utf8(output)?)
}

pub fn parse_tolerant(input: &str) -> Result<Value> {
    Ok(serde_json::from_str(&preprocess_json(input)?)?)
}

#[derive(Clone, Debug)]
pub struct Limits {
    pub hard: Option<(f64, f64)>,
    pub soft: Option<(f64, f64)>,
    pub hard_exclusive_min: bool,
}
#[derive(Clone, Debug)]
pub struct CuratedMetadata {
    pub key: SettingKey,
    pub value_type: Option<ValueType>,
    pub limits: Limits,
    pub apply: ApplyKind,
    pub risky_visual: bool,
}
#[derive(Clone, Debug)]
pub struct SchemaEntry {
    pub key: SettingKey,
    pub value_type: ValueType,
    pub default: Option<SettingValue>,
    pub source: Option<PathBuf>,
    pub user_defined: bool,
    pub curated: Option<CuratedMetadata>,
    pub metadata_mismatch: bool,
}
#[derive(Clone, Default)]
pub struct Schema {
    pub entries: Vec<SchemaEntry>,
    pub files_scanned: Vec<PathBuf>,
}

#[expect(
    clippy::too_many_arguments,
    reason = "定義表の各列を呼び出し側に明示する"
)]
fn meta(
    section: &str,
    key: &str,
    ty: Option<ValueType>,
    hard: Option<(f64, f64)>,
    soft: Option<(f64, f64)>,
    exclusive: bool,
    apply: ApplyKind,
    risky: bool,
) -> CuratedMetadata {
    CuratedMetadata {
        key: SettingKey::new(section, key),
        value_type: ty,
        limits: Limits {
            hard,
            soft,
            hard_exclusive_min: exclusive,
        },
        apply,
        risky_visual: risky,
    }
}

pub fn curated_metadata() -> Vec<CuratedMetadata> {
    use ApplyKind::*;
    use ValueType::*;
    vec![
        meta(
            "steamvr",
            "supersampleScale",
            Some(F32),
            Some((0.0, 10.0)),
            Some((0.2, 5.0)),
            true,
            RestartApp,
            true,
        ),
        meta(
            "steamvr",
            "supersampleManualOverride",
            Some(Bool),
            None,
            None,
            false,
            RestartApp,
            true,
        ),
        meta(
            "steamvr",
            "maxRecommendedResolution",
            Some(I32),
            Some((256.0, 16384.0)),
            Some((1024.0, 8192.0)),
            false,
            RestartApp,
            true,
        ),
        meta(
            "steamvr",
            "allowSupersampleFiltering",
            Some(Bool),
            None,
            None,
            false,
            Live,
            false,
        ),
        meta(
            "steamvr",
            "motionSmoothing",
            Some(Bool),
            None,
            None,
            false,
            Live,
            false,
        ),
        meta(
            "steamvr",
            "enableHomeApp",
            Some(Bool),
            None,
            None,
            false,
            RestartSteamVR,
            false,
        ),
        meta(
            "steamvr",
            "analogGain",
            Some(F32),
            Some((0.0, 2.0)),
            Some((0.5, 1.5)),
            true,
            Live,
            true,
        ),
        meta(
            "steamvr",
            "preferredRefreshRate",
            Some(F32),
            Some((60.0, 144.0)),
            Some((72.0, 144.0)),
            false,
            RestartSteamVR,
            true,
        ),
        meta(
            "steam.app.*",
            "preferredRefreshRate",
            Some(F32),
            Some((60.0, 144.0)),
            Some((72.0, 144.0)),
            false,
            RestartApp,
            true,
        ),
        meta(
            "steam.app.*",
            "resolutionOverride",
            Some(I32),
            Some((256.0, 16384.0)),
            Some((1024.0, 8192.0)),
            false,
            RestartApp,
            true,
        ),
        meta(
            "steam.app.*",
            "motionSmoothingOverride",
            Some(I32),
            Some((0.0, 2.0)),
            Some((0.0, 2.0)),
            false,
            RestartApp,
            false,
        ),
        meta(
            "steam.app.*",
            "worldScale",
            Some(F32),
            Some((0.1, 10.0)),
            Some((0.5, 2.0)),
            false,
            Live,
            true,
        ),
        meta(
            "steam.app.*",
            "disableAsync",
            Some(Bool),
            None,
            None,
            false,
            RestartApp,
            false,
        ),
    ]
}

pub fn setting_value(value: &Value) -> Option<SettingValue> {
    match value {
        Value::Bool(v) => Some(SettingValue::Bool(*v)),
        Value::Number(v) if v.is_i64() => i32::try_from(v.as_i64()?).ok().map(SettingValue::I32),
        Value::Number(v) if v.is_u64() => i32::try_from(v.as_u64()?).ok().map(SettingValue::I32),
        Value::Number(v) => Some(SettingValue::F32(v.as_f64()? as f32)),
        Value::String(v) => Some(SettingValue::String(v.clone())),
        _ => None,
    }
}

impl Schema {
    /// ランタイムとドライバーの定義を重ね、ユーザー設定も照合する。
    pub fn scan(runtime: &Path, user: Option<&Value>) -> Result<Self> {
        let runtime_default = runtime.join("resources/settings/default.vrsettings");
        let mut paths = Vec::new();
        let mut overrides = Vec::new();
        if let Ok(entries) = fs::read_dir(runtime.join("drivers")) {
            for entry in entries.flatten() {
                paths.push(entry.path().join("resources/default.vrsettings"));
                paths.push(entry.path().join("resources/settings/default.vrsettings"));
                if let Ok(resources) = fs::read_dir(entry.path().join("resources")) {
                    overrides.extend(resources.flatten().map(|file| file.path()).filter(|path| {
                        path.extension()
                            .is_some_and(|extension| extension == "vrsettings")
                            && path
                                .file_name()
                                .is_some_and(|name| name != "default.vrsettings")
                    }));
                }
            }
        }
        paths.sort();
        paths.insert(0, runtime_default);
        overrides.sort();
        paths.extend(overrides);
        let mut schema = Self::default();
        let mut positions = HashMap::new();
        for path in paths.into_iter().filter(|p| p.is_file()) {
            let value = match fs::read_to_string(&path)
                .and_then(|text| parse_tolerant(&text).map_err(std::io::Error::other))
            {
                Ok(value) => value,
                Err(error) => {
                    tracing::warn!(path=%path.display(), %error, "設定定義ファイルを読み込めません");
                    continue;
                }
            };
            schema.files_scanned.push(path.clone());
            if let Some(sections) = value.as_object() {
                for (section, values) in sections {
                    if section.starts_with("!!__WARNING__") {
                        continue;
                    }
                    if let Some(values) = values.as_object() {
                        for (key, raw) in values {
                            if let Some(default) = setting_value(raw) {
                                let id = SettingKey::new(section, key);
                                let entry = SchemaEntry {
                                    key: id.clone(),
                                    value_type: default.value_type(),
                                    default: Some(default),
                                    source: Some(path.clone()),
                                    user_defined: false,
                                    curated: None,
                                    metadata_mismatch: false,
                                };
                                if let Some(index) = positions.get(&id).copied() {
                                    schema.entries[index] = entry;
                                } else {
                                    positions.insert(id, schema.entries.len());
                                    schema.entries.push(entry);
                                }
                            }
                        }
                    }
                }
            }
        }
        if let Some(sections) = user.and_then(Value::as_object) {
            for (section, values) in sections {
                if let Some(values) = values.as_object() {
                    for (key, raw) in values {
                        let id = SettingKey::new(section, key);
                        if !positions.contains_key(&id) {
                            if let Some(value) = setting_value(raw) {
                                positions.insert(id.clone(), schema.entries.len());
                                schema.entries.push(SchemaEntry {
                                    key: id,
                                    value_type: value.value_type(),
                                    default: None,
                                    source: None,
                                    user_defined: true,
                                    curated: None,
                                    metadata_mismatch: false,
                                });
                            }
                        }
                    }
                }
            }
        }
        let curated = curated_metadata();
        for entry in &mut schema.entries {
            if let Some(mut meta) = curated
                .iter()
                .find(|m| {
                    m.key.key == entry.key.key
                        && (m.key.section == entry.key.section
                            || (m.key.section == "steam.app.*"
                                && entry.key.section.starts_with("steam.app.")))
                })
                .cloned()
            {
                let numeric = matches!(
                    (meta.value_type, entry.value_type),
                    (
                        Some(ValueType::I32 | ValueType::F32),
                        ValueType::I32 | ValueType::F32
                    )
                );
                if meta.value_type.is_some_and(|ty| ty != entry.value_type) && !numeric {
                    tracing::warn!(section=%entry.key.section, key=%entry.key.key, "メタデータと走査結果の型が一致しません");
                    meta.limits.soft = None;
                    entry.metadata_mismatch = true;
                }
                if numeric {
                    entry.value_type = meta.value_type.unwrap_or(entry.value_type);
                }
                entry.curated = Some(meta);
                entry.user_defined = false;
            }
        }
        let app_sections: Vec<_> = user
            .and_then(Value::as_object)
            .into_iter()
            .flat_map(|sections| sections.keys())
            .filter(|section| section.starts_with("steam.app."))
            .cloned()
            .collect();
        for meta in curated {
            let sections = if meta.key.section == "steam.app.*" {
                app_sections.clone()
            } else {
                vec![meta.key.section.clone()]
            };
            for section in sections {
                let key = SettingKey::new(&section, &meta.key.key);
                if positions.contains_key(&key) {
                    continue;
                }
                let mut meta = meta.clone();
                meta.key = key.clone();
                schema.entries.push(SchemaEntry {
                    key,
                    value_type: meta.value_type.unwrap_or(ValueType::String),
                    default: None,
                    source: None,
                    user_defined: false,
                    curated: Some(meta),
                    metadata_mismatch: false,
                });
            }
        }
        Ok(schema)
    }

    pub fn search<'a>(
        &'a self,
        query: &str,
        labels: &HashMap<SettingKey, String>,
    ) -> Vec<&'a SchemaEntry> {
        let query = query.to_lowercase();
        self.entries
            .iter()
            .filter(|entry| {
                entry.key.section.to_lowercase().contains(&query)
                    || entry.key.key.to_lowercase().contains(&query)
                    || labels
                        .get(&entry.key)
                        .is_some_and(|label| label.to_lowercase().contains(&query))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn comments_and_commas() {
        let value =
            parse_tolerant("{/* before */\"a\": [1,2,], // after\n \"b\": \"// /* \\\"\",}")
                .unwrap();
        assert_eq!(value["a"][1], 2);
        assert_eq!(value["b"], "// /* \"");
    }
    #[test]
    fn malformed_inputs_fail() {
        for source in ["{/*", "{\"a\":", "{\"a\":1,,}", "{\"x\":\"unterminated}"] {
            assert!(parse_tolerant(source).is_err());
        }
    }
    #[test]
    fn metadata_has_thirteen_entries() {
        let metadata = curated_metadata();
        assert_eq!(metadata.len(), 13);
        assert!(
            metadata
                .iter()
                .find(|m| m.key.key == "analogGain")
                .unwrap()
                .risky_visual
        );
        assert!(
            !metadata
                .iter()
                .find(|m| m.key.key == "allowSupersampleFiltering")
                .unwrap()
                .risky_visual
        );
    }
    #[test]
    fn layered_fixture_overrides_and_excludes_non_settings() {
        let root = Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/runtime"
        ));
        let schema = Schema::scan(root, None).unwrap();
        let motion = schema
            .entries
            .iter()
            .find(|entry| entry.key == SettingKey::new("steamvr", "motionSmoothing"))
            .unwrap();
        assert_eq!(motion.default, Some(SettingValue::Bool(true)));
        let cv = schema
            .entries
            .iter()
            .find(|entry| entry.key == SettingKey::new("driver_cv", "sampleLevel"))
            .unwrap();
        assert_eq!(cv.default, Some(SettingValue::I32(3)));
        assert!(schema
            .entries
            .iter()
            .all(|entry| !entry.key.section.starts_with("!!__WARNING__")
                && entry.key.section != "version"
                && entry.key.section != "jsonid"));
        let refresh = schema
            .entries
            .iter()
            .find(|entry| entry.key == SettingKey::new("steamvr", "preferredRefreshRate"))
            .unwrap();
        assert!(!refresh.metadata_mismatch);
    }
    #[test]
    fn per_app_section_has_every_curated_key() {
        let user =
            parse_tolerant(r#"{"steam.app.100001":{"worldScale":1.2,"custom":true}}"#).unwrap();
        let schema = Schema::scan(Path::new("missing-runtime"), Some(&user)).unwrap();
        for key in [
            "preferredRefreshRate",
            "resolutionOverride",
            "motionSmoothingOverride",
            "worldScale",
            "disableAsync",
        ] {
            let entry = schema
                .entries
                .iter()
                .find(|entry| entry.key == SettingKey::new("steam.app.100001", key))
                .unwrap();
            assert!(!entry.user_defined, "{key}");
            assert_eq!(entry.default, None);
            assert!(entry.curated.is_some());
        }
        assert!(
            schema
                .entries
                .iter()
                .find(|entry| entry.key == SettingKey::new("steam.app.100001", "custom"))
                .unwrap()
                .user_defined
        );
    }
}
