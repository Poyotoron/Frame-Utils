use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, io::Write, path::Path};

const EN: &str = include_str!("../../../assets/i18n/en.toml");
const JA: &str = include_str!("../../../assets/i18n/ja.toml");

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    #[default]
    En,
    Ja,
}
impl Language {
    pub fn choose(cli: Option<Self>, saved: Option<Self>, os_locale: Option<&str>) -> Self {
        cli.or(saved).unwrap_or_else(|| {
            if os_locale.is_some_and(|locale| locale.to_ascii_lowercase().starts_with("ja")) {
                Self::Ja
            } else {
                Self::En
            }
        })
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeChoice {
    #[default]
    Dark,
    Light,
}
impl ThemeChoice {
    pub fn choose(cli: Option<Self>, saved: Option<Self>) -> Self {
        cli.or(saved).unwrap_or_default()
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct UiConfig {
    pub lang: Option<Language>,
    pub theme: Option<ThemeChoice>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(default)]
    pub ui: UiConfig,
    #[serde(default)]
    pub paths: BTreeMap<String, String>,
}
impl AppConfig {
    pub fn load(path: &Path) -> Self {
        fs::read_to_string(path)
            .ok()
            .and_then(|text| {
                let value: toml::Value = toml::from_str(&text).ok()?;
                let ui = value
                    .get("ui")
                    .cloned()
                    .and_then(|ui| ui.try_into().ok())
                    .unwrap_or_default();
                let paths = value
                    .get("paths")
                    .cloned()
                    .and_then(|paths| paths.try_into().ok())
                    .unwrap_or_default();
                Some(Self { ui, paths })
            })
            .unwrap_or_default()
    }
    /// 設定を同じディレクトリの一時ファイル経由で保存する。
    pub fn save(&self, path: &Path) -> Result<()> {
        let parent = path
            .parent()
            .ok_or_else(|| anyhow::anyhow!("config path has no parent"))?;
        fs::create_dir_all(parent)?;
        let mut config = self.clone();
        if path.exists() {
            let source = fs::read_to_string(path)?;
            let value: toml::Value = toml::from_str(&source)?;
            if let Some(paths) = value.get("paths") {
                let original: BTreeMap<String, String> = paths
                    .clone()
                    .try_into()
                    .map_err(|_| anyhow::anyhow!("invalid paths section"))?;
                for (key, value) in original {
                    config.paths.entry(key).or_insert(value);
                }
            }
        }
        let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
        temporary.write_all(toml::to_string_pretty(&config)?.as_bytes())?;
        temporary.as_file().sync_all()?;
        temporary.persist(path)?;
        Ok(())
    }
}

pub struct Catalog {
    en: BTreeMap<String, String>,
    ja: BTreeMap<String, String>,
}
/// 設定値の意味と増減時の影響を表す。
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SettingHelp {
    pub summary: String,
    pub higher: String,
    pub lower: String,
    pub caution: Option<String>,
}
impl Default for Catalog {
    fn default() -> Self {
        Self::new().expect("embedded catalog is valid")
    }
}
impl Catalog {
    pub fn new() -> Result<Self> {
        Ok(Self {
            en: toml::from_str(EN)?,
            ja: toml::from_str(JA)?,
        })
    }
    pub fn text<'a>(&'a self, language: Language, key: &str) -> &'a str {
        (if language == Language::Ja {
            self.ja.get(key)
        } else {
            None
        })
        .or_else(|| self.en.get(key))
        .map(String::as_str)
        .unwrap_or("?")
    }
    /// 設定キーまたはハードウェア能力に対応する解説を返す。
    pub fn setting_help(
        &self,
        language: Language,
        section: &str,
        key: &str,
    ) -> Option<SettingHelp> {
        let group = if section.starts_with("steam.app.") {
            "app"
        } else if section == "steamos-manager" {
            "manager"
        } else {
            section
        };
        let key = if group == "manager" {
            key.rsplit('.').next().unwrap_or(key)
        } else {
            key
        };
        let prefix = format!("help_{group}_{key}_");
        let lookup = |part: &str| -> Option<String> {
            let name = format!("{prefix}{part}");
            let value = self.text(language, &name);
            (value != "?" && !value.trim().is_empty()).then(|| value.to_owned())
        };
        Some(SettingHelp {
            summary: lookup("summary")?,
            higher: lookup("higher")?,
            lower: lookup("lower")?,
            caution: lookup("caution"),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn catalogs_have_matching_keys() {
        let catalog = Catalog::new().unwrap();
        assert_eq!(
            catalog.en.keys().collect::<Vec<_>>(),
            catalog.ja.keys().collect::<Vec<_>>()
        );
    }
    #[test]
    fn every_writable_parameter_has_bilingual_help() {
        let catalog = Catalog::new().unwrap();
        let manager: Vec<String> = crate::capability::WRITABLE_PROPERTIES
            .iter()
            .map(|(interface, property)| {
                format!(
                    "{}{interface}.{property}",
                    crate::capability::INTERFACE_PREFIX
                )
            })
            .collect();
        for key in ["TdpLimit", "FanControlState", "MaxChargeLevel"] {
            assert!(manager.iter().any(|id| id.ends_with(&format!(".{key}"))));
        }
        for language in [Language::Ja, Language::En] {
            for meta in crate::schema::curated_metadata() {
                let help = catalog
                    .setting_help(language, &meta.key.section, &meta.key.key)
                    .unwrap();
                assert!(
                    !help.summary.is_empty() && !help.higher.is_empty() && !help.lower.is_empty()
                );
            }
            for key in &manager {
                let help = catalog
                    .setting_help(language, "steamos-manager", key)
                    .unwrap_or_else(|| panic!("missing help for {key}"));
                assert!(
                    !help.summary.is_empty() && !help.higher.is_empty() && !help.lower.is_empty()
                );
                if ["TdpLimit", "FanControlState", "MaxChargeLevel"]
                    .iter()
                    .any(|name| key.ends_with(&format!(".{name}")))
                {
                    assert!(help.caution.is_some(), "missing caution for {key}");
                }
            }
        }
    }
    #[test]
    fn language_precedence() {
        assert_eq!(
            Language::choose(Some(Language::En), Some(Language::Ja), Some("ja_JP")),
            Language::En
        );
        assert_eq!(
            Language::choose(None, Some(Language::Ja), Some("en_US")),
            Language::Ja
        );
        assert_eq!(Language::choose(None, None, Some("ja_JP")), Language::Ja);
        assert_eq!(Language::choose(None, None, None), Language::En);
    }
    #[test]
    fn theme_precedence_and_config_roundtrip() {
        assert_eq!(
            ThemeChoice::choose(Some(ThemeChoice::Dark), Some(ThemeChoice::Light)),
            ThemeChoice::Dark
        );
        assert_eq!(
            ThemeChoice::choose(None, Some(ThemeChoice::Light)),
            ThemeChoice::Light
        );
        assert_eq!(ThemeChoice::choose(None, None), ThemeChoice::Dark);
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("config.toml");
        let mut config = AppConfig::default();
        config.ui.lang = Some(Language::Ja);
        config.ui.theme = Some(ThemeChoice::Light);
        config.save(&path).unwrap();
        let loaded = AppConfig::load(&path);
        assert_eq!(loaded.ui.lang, Some(Language::Ja));
        assert_eq!(loaded.ui.theme, Some(ThemeChoice::Light));
    }
    #[test]
    fn config_load_retains_paths_after_invalid_ui_and_save_is_atomic() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("config.toml");
        fs::write(
            &path,
            "[ui]\nlang = 4\n[paths]\nsteamvr_settings = 'sample.vrsettings'\n",
        )
        .unwrap();
        let mut config = AppConfig::load(&path);
        assert_eq!(
            config.paths.get("steamvr_settings").map(String::as_str),
            Some("sample.vrsettings")
        );
        config.ui.lang = Some(Language::Ja);
        config.save(&path).unwrap();
        assert_eq!(
            AppConfig::load(&path)
                .paths
                .get("steamvr_settings")
                .map(String::as_str),
            Some("sample.vrsettings")
        );
        assert_eq!(AppConfig::load(&path).ui.lang, Some(Language::Ja));
    }
    #[test]
    fn session_safety_flags_are_not_persisted() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("config.toml");
        let flags = crate::safety::SessionFlags {
            safety_unlock: crate::safety::SafetyUnlock(true),
            advanced_mode: crate::safety::AdvancedMode(true),
        };
        assert!(flags.safety_unlock.0 && flags.advanced_mode.0);
        AppConfig::default().save(&path).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(!text.contains("safety_unlock") && !text.contains("advanced_mode"));
        assert!(!crate::safety::SessionFlags::default().safety_unlock.0);
        assert!(!crate::safety::SessionFlags::default().advanced_mode.0);
    }
}
