use crate::i18n::AppConfig;
use serde::Serialize;
use std::{
    collections::BTreeMap,
    env,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Default, Serialize)]
pub struct PathResolution {
    pub resolved: Option<PathBuf>,
    pub source: String,
    pub candidates_checked: Vec<PathBuf>,
}
#[derive(Clone, Debug, Default)]
pub struct PathOverrides {
    pub openvr_lib: Option<PathBuf>,
    pub vrpath: Option<PathBuf>,
    pub steamvr_settings: Option<PathBuf>,
    pub vrpreferences: Option<PathBuf>,
    pub deckard_dir: Option<PathBuf>,
    pub steam_logs: Option<PathBuf>,
}
#[derive(Clone, Debug, Default, Serialize)]
pub struct ResolvedPaths {
    pub openvr_lib: PathResolution,
    pub vrpath: PathResolution,
    pub steamvr_settings: PathResolution,
    pub vrpreferences: PathResolution,
    pub deckard_dir: PathResolution,
    pub steam_logs: PathResolution,
    pub runtime: PathResolution,
}

fn home() -> PathBuf {
    env::var_os("HOME")
        .or_else(|| env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_default()
}
fn candidate(value: Option<PathBuf>, source: &str, candidates: Vec<PathBuf>) -> PathResolution {
    if let Some(value) = value {
        return PathResolution {
            resolved: Some(value.clone()),
            source: source.into(),
            candidates_checked: vec![value],
        };
    }
    let resolved = candidates.iter().find(|path| path.exists()).cloned();
    PathResolution {
        resolved,
        source: "probe".into(),
        candidates_checked: candidates,
    }
}
fn select(
    name: &str,
    cli: Option<PathBuf>,
    config: &AppConfig,
    candidates: Vec<PathBuf>,
) -> PathResolution {
    if cli.is_some() {
        return candidate(cli, "cli", candidates);
    }
    let env_key = format!("FRAME_UTILS_{}", name.to_ascii_uppercase());
    if let Some(value) = env::var_os(&env_key) {
        return candidate(Some(PathBuf::from(value)), "env", candidates);
    }
    if let Some(value) = config.paths.get(name) {
        return candidate(Some(PathBuf::from(value)), "config", candidates);
    }
    candidate(None, "probe", candidates)
}
fn vrpath_entries(path: Option<&Path>, key: &str) -> Vec<PathBuf> {
    path.and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|text| crate::schema::parse_tolerant(&text).ok())
        .and_then(|value| value.get(key)?.as_array().cloned())
        .into_iter()
        .flatten()
        .filter_map(|value| value.as_str().map(PathBuf::from))
        .collect()
}

#[cfg(windows)]
fn windows_steam_path() -> Option<PathBuf> {
    let output = std::process::Command::new("reg")
        .args(["query", "HKCU\\Software\\Valve\\Steam", "/v", "SteamPath"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .find_map(|line| {
            line.split_once("REG_SZ")
                .map(|(_, path)| PathBuf::from(path.trim()))
        })
}
impl ResolvedPaths {
    pub fn resolve(cli: &PathOverrides, config: &AppConfig) -> Self {
        let home = home();
        let vrpath_candidates = if cfg!(windows) {
            env::var_os("LOCALAPPDATA")
                .map(|path| PathBuf::from(path).join("openvr/openvrpaths.vrpath"))
                .into_iter()
                .collect()
        } else {
            let mut paths = Vec::new();
            if let Some(xdg) = env::var_os("XDG_CONFIG_HOME") {
                paths.push(PathBuf::from(xdg).join("openvr/openvrpaths.vrpath"));
            }
            paths.push(home.join(".config/openvr/openvrpaths.vrpath"));
            paths
        };
        let vrpath = select("vrpath", cli.vrpath.clone(), config, vrpath_candidates);
        let runtime = candidate(
            None,
            "vrpath",
            vrpath_entries(vrpath.resolved.as_deref(), "runtime"),
        );
        let mut settings_candidates: Vec<_> = vrpath_entries(vrpath.resolved.as_deref(), "config")
            .into_iter()
            .map(|path| path.join("steamvr.vrsettings"))
            .collect();
        if cfg!(target_os = "linux") {
            settings_candidates.push(home.join(".local/share/Steam/config/steamvr.vrsettings"));
            settings_candidates.push(home.join(".steam/steam/config/steamvr.vrsettings"));
        }
        #[cfg(windows)]
        if let Some(path) = windows_steam_path() {
            settings_candidates.push(path.join("config/steamvr.vrsettings"));
        }
        let steamvr_settings = select(
            "steamvr_settings",
            cli.steamvr_settings.clone(),
            config,
            settings_candidates,
        );
        let vrpreferences = select(
            "vrpreferences",
            cli.vrpreferences.clone(),
            config,
            Vec::new(),
        );
        let deckard_dir = select(
            "deckard_dir",
            cli.deckard_dir.clone(),
            config,
            vec![
                PathBuf::from("/usr/share/deckard"),
                PathBuf::from("/run/host/usr/share/deckard"),
            ],
        );
        let mut log_candidates = vec![home.join(".local/share/Steam/logs")];
        log_candidates.extend(vrpath_entries(vrpath.resolved.as_deref(), "log"));
        let steam_logs = select("steam_logs", cli.steam_logs.clone(), config, log_candidates);
        let openvr_lib = select("openvr_lib", cli.openvr_lib.clone(), config, Vec::new());
        Self {
            openvr_lib,
            vrpath,
            steamvr_settings,
            vrpreferences,
            deckard_dir,
            steam_logs,
            runtime,
        }
    }
    pub fn as_map(&self) -> BTreeMap<&'static str, &PathResolution> {
        BTreeMap::from([
            ("openvr_lib", &self.openvr_lib),
            ("vrpath", &self.vrpath),
            ("steamvr_settings", &self.steamvr_settings),
            ("vrpreferences", &self.vrpreferences),
            ("deckard_dir", &self.deckard_dir),
            ("steam_logs", &self.steam_logs),
            ("runtime", &self.runtime),
        ])
    }
}

pub fn project_dirs() -> Option<directories::ProjectDirs> {
    directories::ProjectDirs::from("", "", "poyo-frame-utils")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    static DECKARD_ENV_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn cli_precedes_config() {
        let mut config = AppConfig::default();
        config
            .paths
            .insert("deckard_dir".into(), "configured".into());
        let cli = PathOverrides {
            deckard_dir: Some("from-cli".into()),
            ..Default::default()
        };
        assert_eq!(
            ResolvedPaths::resolve(&cli, &config)
                .deckard_dir
                .resolved
                .unwrap(),
            PathBuf::from("from-cli")
        );
    }
    #[test]
    fn environment_precedes_config_and_missing_probes_are_safe() {
        let _guard = DECKARD_ENV_LOCK.lock().unwrap();
        let previous = env::var_os("FRAME_UTILS_DECKARD_DIR");
        let mut config = AppConfig::default();
        config
            .paths
            .insert("deckard_dir".into(), "configured".into());
        std::env::set_var("FRAME_UTILS_DECKARD_DIR", "from-env");
        let resolved = ResolvedPaths::resolve(&PathOverrides::default(), &config);
        if let Some(previous) = previous {
            env::set_var("FRAME_UTILS_DECKARD_DIR", previous);
        } else {
            env::remove_var("FRAME_UTILS_DECKARD_DIR");
        }
        assert_eq!(
            resolved.deckard_dir.resolved,
            Some(PathBuf::from("from-env"))
        );
        assert_eq!(resolved.deckard_dir.source, "env");
        let missing = ResolvedPaths::resolve(
            &PathOverrides {
                vrpath: Some(PathBuf::from("missing-openvrpaths.vrpath")),
                ..Default::default()
            },
            &AppConfig::default(),
        );
        assert!(missing.runtime.resolved.is_none());
    }

    #[test]
    fn deckard_probe_checks_host_path_after_primary() {
        let _guard = DECKARD_ENV_LOCK.lock().unwrap();
        let previous = env::var_os("FRAME_UTILS_DECKARD_DIR");
        env::remove_var("FRAME_UTILS_DECKARD_DIR");
        let resolved = ResolvedPaths::resolve(&PathOverrides::default(), &AppConfig::default());
        if let Some(previous) = previous {
            env::set_var("FRAME_UTILS_DECKARD_DIR", previous);
        }

        assert_eq!(resolved.deckard_dir.source, "probe");
        assert_eq!(
            resolved.deckard_dir.candidates_checked,
            vec![
                PathBuf::from("/usr/share/deckard"),
                PathBuf::from("/run/host/usr/share/deckard"),
            ]
        );
    }

    #[test]
    fn candidate_uses_existing_fallback() {
        let temp = tempfile::tempdir().unwrap();
        let missing_primary = temp.path().join("missing-primary");
        let existing_fallback = temp.path().join("existing-fallback");
        std::fs::create_dir(&existing_fallback).unwrap();

        let resolved = candidate(
            None,
            "probe",
            vec![missing_primary, existing_fallback.clone()],
        );

        assert_eq!(resolved.resolved, Some(existing_fallback));
    }
}
