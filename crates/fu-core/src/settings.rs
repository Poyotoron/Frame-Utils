use serde::{Deserialize, Serialize};

/// 設定のセクションとキーを組にして識別する。
#[derive(Clone, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
pub struct SettingKey {
    pub section: String,
    pub key: String,
}

impl SettingKey {
    pub fn new(section: impl Into<String>, key: impl Into<String>) -> Self {
        Self {
            section: section.into(),
            key: key.into(),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum ValueType {
    Bool,
    I32,
    F32,
    String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum SettingValue {
    Bool(bool),
    I32(i32),
    F32(f32),
    String(String),
}

/// 数値を文字列のまま保持する設定では、列挙型の自動判別が数値を受け付けないため、JSON 値を経由して読み取る。
impl<'de> Deserialize<'de> for SettingValue {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = serde_json::Value::deserialize(deserializer)?;
        crate::schema::setting_value(&value)
            .ok_or_else(|| serde::de::Error::custom("unsupported setting value"))
    }
}

impl SettingValue {
    pub fn value_type(&self) -> ValueType {
        match self {
            Self::Bool(_) => ValueType::Bool,
            Self::I32(_) => ValueType::I32,
            Self::F32(_) => ValueType::F32,
            Self::String(_) => ValueType::String,
        }
    }
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::I32(v) => Some(*v as f64),
            Self::F32(v) => Some(*v as f64),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum ApplyKind {
    Live,
    RestartSteamVR,
    RestartApp,
    Reboot,
    Unknown,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn numeric_values_round_trip_through_json() {
        for value in [
            SettingValue::Bool(true),
            SettingValue::I32(-3),
            SettingValue::F32(1.8),
            SettingValue::String("text".into()),
        ] {
            let text = serde_json::to_string(&value).unwrap();
            assert_eq!(serde_json::from_str::<SettingValue>(&text).unwrap(), value);
        }
        assert!(serde_json::from_str::<SettingValue>("[1]").is_err());
    }
}
