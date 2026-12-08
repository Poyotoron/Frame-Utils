#![forbid(unsafe_code)]

//! VR とデスクトップで共有する画面と配色を提供する。

mod modals;
mod screens;
mod theme;
mod widgets;

pub use theme::{contrast_ratio, register_font, ThemeMode, ThemePalette};
pub use widgets::HelpContent;

use anyhow::Context as _;
use fu_core::{
    backup::{
        apply_live_restore_plan, live_restore_plan, BackupEntry, BackupStore, ChangeJournal,
        FileSnapshot,
    },
    capability::{
        cap_to_setting, setting_to_cap, validate_capability_value, CapabilityConstraints,
    },
    i18n::{AppConfig, Catalog, Language},
    preset::{Preset, PresetEntry, PresetTarget},
    safety::{SafetyGate, SessionFlags},
    schema::{Schema, SchemaEntry},
    settings::{ApplyKind, SettingKey, SettingValue, ValueType},
    traits::{
        BackendKind, CapValue, CapabilityId, LogSource, SettingsBackend, SystemBackend, SystemInfo,
    },
    vrsettings::{FileSettings, JsonDocument},
};
use fu_system::worker::{
    CapabilityRow, HardwareChange, HardwareRevert, SystemCmd, SystemResult, SystemWorker,
};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::mpsc::{self, Receiver, Sender},
    time::{Duration, Instant},
};

enum WorkerCommand {
    Visibility(bool),
    RefreshLogs(Vec<LogSource>, String),
    ExportLogs {
        sources: Vec<LogSource>,
        info: SystemInfo,
        redact: bool,
        home: PathBuf,
        username: String,
        data_dir: PathBuf,
    },
}

enum WorkerResult {
    Telemetry(Vec<(String, String)>),
    Logs(Vec<(String, String)>),
    Export(std::result::Result<PathBuf, String>),
}

fn spawn_worker(root: PathBuf) -> (Sender<WorkerCommand>, Receiver<WorkerResult>) {
    let (command_tx, command_rx) = mpsc::channel();
    let (result_tx, result_rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut visible = true;
        let mut next_telemetry = Instant::now();
        loop {
            let wait = next_telemetry.saturating_duration_since(Instant::now());
            match command_rx.recv_timeout(wait) {
                Ok(WorkerCommand::Visibility(value)) => {
                    visible = value;
                    next_telemetry = Instant::now()
                        + if visible {
                            Duration::from_millis(500)
                        } else {
                            Duration::from_secs(5)
                        };
                }
                Ok(WorkerCommand::RefreshLogs(sources, search)) => {
                    let logs = sources
                        .iter()
                        .filter_map(|source| {
                            fu_system::tail_log(
                                &source.path,
                                (!search.is_empty()).then_some(search.as_str()),
                            )
                            .ok()
                            .map(|text| (source.name.clone(), text))
                        })
                        .collect();
                    let _ = result_tx.send(WorkerResult::Logs(logs));
                }
                Ok(WorkerCommand::ExportLogs {
                    sources,
                    info,
                    redact,
                    home,
                    username,
                    data_dir,
                }) => {
                    let result = (|| -> anyhow::Result<PathBuf> {
                        let downloads = home.join("Downloads");
                        let directory = if downloads.is_dir() {
                            downloads
                        } else {
                            data_dir.join("exports")
                        };
                        std::fs::create_dir_all(&directory)?;
                        let stamp = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)?
                            .as_millis();
                        let target = directory.join(format!(
                            "poyo-frame-utils-logs-{stamp}-{}.tar.gz",
                            std::process::id()
                        ));
                        fu_system::export_logs(&target, &sources, &info, redact, &home, &username)?;
                        Ok(target)
                    })()
                    .map_err(|error| error.to_string());
                    let _ = result_tx.send(WorkerResult::Export(result));
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    let values = fu_system::read_sysfs(&root).values;
                    if result_tx.send(WorkerResult::Telemetry(values)).is_err() {
                        break;
                    }
                    next_telemetry = Instant::now()
                        + if visible {
                            Duration::from_millis(500)
                        } else {
                            Duration::from_secs(5)
                        };
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
    });
    (command_tx, result_rx)
}

pub const ICON_SVG: &str = include_str!("../../../assets/icon.svg");

/// トップページの「表示・明るさ・解像度」に並べる SteamVR 設定（`steamvr` セクションのキー）。
pub const HOME_VISUAL_KEYS: [&str; 5] = [
    "analogGain",
    "supersampleScale",
    "supersampleManualOverride",
    "preferredRefreshRate",
    "motionSmoothing",
];
/// トップページの「端末パフォーマンス」に並べる端末機能。端末が報告したものだけを表示する。
pub const HOME_PERFORMANCE_IDS: [&str; 3] = [
    "com.steampowered.SteamOSManager1.PerformanceProfile1.PerformanceProfile",
    "com.steampowered.SteamOSManager1.GpuPerformanceLevel1.GpuPerformanceLevel",
    "com.steampowered.SteamOSManager1.CpuBoost1.CpuBoostState",
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Screen {
    /// よく使う設定を集めたトップページ。各項目は元の画面にも残る。
    Home,
    SteamVr,
    Preferences,
    Hardware,
    Telemetry,
    System,
    Presets,
    Backups,
    AppSettings,
}
impl Screen {
    pub const ALL: [Self; 9] = [
        Self::Home,
        Self::SteamVr,
        Self::Preferences,
        Self::Hardware,
        Self::Telemetry,
        Self::System,
        Self::Presets,
        Self::Backups,
        Self::AppSettings,
    ];
    pub fn key(self) -> &'static str {
        match self {
            Self::Home => "home",
            Self::SteamVr => "steamvr",
            Self::Preferences => "preferences",
            Self::Hardware => "hardware",
            Self::Telemetry => "telemetry",
            Self::System => "system",
            Self::Presets => "presets",
            Self::Backups => "backups",
            Self::AppSettings => "app_settings",
        }
    }
}

#[derive(Clone)]
struct PendingChange {
    key: SettingKey,
    old: Option<SettingValue>,
    new: SettingValue,
    deadline: Option<Instant>,
}
type PreviousValues = Vec<(PresetTarget, SettingKey, Option<SettingValue>)>;
type SteamVrPrevious = Vec<(SettingKey, Option<SettingValue>)>;

/// このセッションで確定した変更。元に戻す操作の対象になる。
#[derive(Clone)]
enum SessionChange {
    Setting(PendingChange),
    Capability(HardwareChange),
}

/// 端末機能の編集画面。現在値と制約は別スレッドから届くまで `loaded` が空になる。
struct CapabilityEditor {
    id: CapabilityId,
    loaded: Option<EditorData>,
}
#[derive(Clone)]
struct EditorData {
    current: CapValue,
    constraints: CapabilityConstraints,
    options: Vec<String>,
}

/// 別スレッドへ送った複数件の書き込みの目的。結果が届いたときの後処理を決める。
enum HardwareRequest {
    PresetApply {
        preset: Preset,
        steamvr_previous: SteamVrPrevious,
    },
    PresetRollback,
    PresetRevert,
    Undo {
        start: usize,
        count: usize,
    },
    UndoRollback,
}

fn capability_input_text(value: &CapValue) -> String {
    match value {
        CapValue::Bool(value) => value.to_string(),
        CapValue::Integer(value) => value.to_string(),
        CapValue::Text(value) => value.clone(),
    }
}

/// 端末機能の ID の末尾（プロパティ名）を画面上の名前にする。
fn capability_title(id: &str) -> &str {
    id.rsplit('.').next().unwrap_or(id)
}

/// 端末機能の ID から共通の接頭辞を除き、インターフェース名とプロパティ名だけを残す。
fn capability_short_id(id: &str) -> &str {
    id.strip_prefix("com.steampowered.SteamOSManager1.")
        .unwrap_or(id)
}

/// 編集欄に入れる、設定値の文字列表現。
fn setting_input_text(value: Option<&SettingValue>) -> String {
    match value {
        Some(SettingValue::Bool(value)) => value.to_string(),
        Some(SettingValue::I32(value)) => value.to_string(),
        Some(SettingValue::F32(value)) => value.to_string(),
        Some(SettingValue::String(value)) => value.clone(),
        None => String::new(),
    }
}

fn parse_capability_input(current: &CapValue, input: &str) -> anyhow::Result<CapValue> {
    Ok(match current {
        CapValue::Bool(_) => CapValue::Bool(input.trim().parse()?),
        CapValue::Integer(_) => CapValue::Integer(input.trim().parse()?),
        CapValue::Text(_) => CapValue::Text(input.to_owned()),
    })
}

#[derive(Clone, Default)]
pub struct ScreenData {
    pub missing_paths: Vec<String>,
    pub preferences: Vec<(String, String, SettingValue)>,
    pub preferences_text: Option<String>,
    pub preferences_path: Option<PathBuf>,
    pub data_dir: Option<PathBuf>,
    pub capabilities: Vec<(String, String, bool)>,
    pub telemetry: Vec<(String, String)>,
    pub system: Vec<(String, String)>,
    pub logs: Vec<(String, String)>,
    pub log_sources: Vec<LogSource>,
    pub presets: Vec<String>,
    pub preset_dir: Option<PathBuf>,
    pub preset_writable: bool,
    pub backups: Vec<String>,
    pub backup_entries: Vec<BackupEntry>,
    pub settings_path: Option<PathBuf>,
}

pub struct AppUi {
    pub schema: Schema,
    pub backend: Box<dyn SettingsBackend>,
    pub config: AppConfig,
    pub config_path: PathBuf,
    pub language: Language,
    pub theme: ThemeMode,
    pub screen: Screen,
    pub search: String,
    pub changed_only: bool,
    pub curated_only: bool,
    pub source_filter: String,
    pub flags: SessionFlags,
    pub banner: Option<String>,
    pub missing_paths: Vec<String>,
    pub data: ScreenData,
    values: HashMap<SettingKey, Option<SettingValue>>,
    selected: Option<SettingKey>,
    edit_value: String,
    pending: Option<PendingChange>,
    session_changes: Vec<SessionChange>,
    pending_undo: Option<usize>,
    pending_restore: Option<BackupEntry>,
    pending_reset: Option<SettingKey>,
    pending_preset: Option<Preset>,
    active_preset: Option<(Preset, PreviousValues, Instant)>,
    preset_name: String,
    preset_selected: HashSet<SettingKey>,
    preset_selected_capabilities: HashSet<String>,
    preset_import_path: String,
    preset_export_path: String,
    preset_export_name: Option<String>,
    system: Option<SystemWorker>,
    system_in_flight: usize,
    hardware_requests: HashMap<u64, HardwareRequest>,
    capability_values: HashMap<String, CapValue>,
    capability_editor: Option<CapabilityEditor>,
    capability_edit_value: String,
    pending_capability: Option<(CapabilityId, CapValue, CapValue)>,
    log_search: String,
    log_redact: bool,
    selected_preference: Option<(String, String)>,
    preference_edit_value: String,
    preference_type: ValueType,
    pending_preference: Option<(String, String, SettingValue)>,
    show_mesavars: bool,
    worker_tx: Sender<WorkerCommand>,
    worker_rx: Receiver<WorkerResult>,
    dashboard_visible: bool,
    exit_requested: bool,
    catalog: Catalog,
    hover_target: Option<(egui::Id, f64)>,
    hover_last_shown: f64,
    pending_hover_card: Option<(egui::Id, egui::Rect, HelpContent)>,
    active_hover_card: Option<(egui::Id, egui::Rect)>,
}
impl AppUi {
    pub fn new(
        ctx: &egui::Context,
        backend: Box<dyn SettingsBackend>,
        schema: Schema,
        config_path: PathBuf,
        config: AppConfig,
        language: Language,
        theme: ThemeMode,
    ) -> Self {
        let root = if backend.kind() == BackendKind::Mock {
            PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures"))
        } else {
            PathBuf::from("/")
        };
        let (worker_tx, worker_rx) = spawn_worker(root);
        let values = schema
            .entries
            .iter()
            .map(|entry| {
                (
                    entry.key.clone(),
                    backend.get(&entry.key, entry.value_type).ok().flatten(),
                )
            })
            .collect();
        register_font(ctx);
        ThemePalette::for_mode(theme).apply(ctx, theme);
        theme::install_style(ctx);
        Self {
            schema,
            backend,
            config,
            config_path,
            language,
            theme,
            screen: Screen::Home,
            search: String::new(),
            changed_only: false,
            curated_only: false,
            source_filter: String::new(),
            flags: SessionFlags::default(),
            banner: None,
            missing_paths: Vec::new(),
            data: ScreenData::default(),
            values,
            selected: None,
            edit_value: String::new(),
            pending: None,
            session_changes: Vec::new(),
            pending_undo: None,
            pending_restore: None,
            pending_reset: None,
            pending_preset: None,
            active_preset: None,
            preset_name: String::new(),
            preset_selected: HashSet::new(),
            preset_selected_capabilities: HashSet::new(),
            preset_import_path: String::new(),
            preset_export_path: String::new(),
            preset_export_name: None,
            system: None,
            system_in_flight: 0,
            hardware_requests: HashMap::new(),
            capability_values: HashMap::new(),
            capability_editor: None,
            capability_edit_value: String::new(),
            pending_capability: None,
            log_search: String::new(),
            log_redact: true,
            selected_preference: None,
            preference_edit_value: String::new(),
            preference_type: ValueType::I32,
            pending_preference: None,
            show_mesavars: false,
            worker_tx,
            worker_rx,
            dashboard_visible: true,
            exit_requested: false,
            catalog: Catalog::default(),
            hover_target: None,
            hover_last_shown: f64::NEG_INFINITY,
            pending_hover_card: None,
            active_hover_card: None,
        }
    }
    pub(crate) fn modal_open(&self) -> bool {
        self.selected.is_some()
            || self.selected_preference.is_some()
            || self.pending_undo.is_some()
            || self.pending_restore.is_some()
            || self.pending_reset.is_some()
            || self.capability_editor.is_some()
            || self.pending_capability.is_some()
            || self.pending_preset.is_some()
            || self.active_preset.is_some()
            || self.pending_preference.is_some()
            || self.pending.is_some()
    }
    pub(crate) fn queue_help_card(&mut self, id: egui::Id, anchor: egui::Rect, help: HelpContent) {
        self.pending_hover_card = Some((id, anchor, help));
    }
    pub(crate) fn flush_help_card(&mut self, ctx: &egui::Context) {
        if self.modal_open() {
            self.hover_target = None;
            self.pending_hover_card = None;
            return;
        }
        let Some((id, anchor, help)) = self.pending_hover_card.take() else {
            self.hover_target = None;
            return;
        };
        if ctx.input(|i| i.pointer.any_down() || i.pointer.any_click() || !i.pointer.has_pointer())
        {
            self.hover_target = None;
            return;
        }
        let now = ctx.input(|i| i.time);
        let since = self
            .hover_target
            .filter(|(target, _)| *target == id)
            .map_or(now, |(_, since)| since);
        self.hover_target = Some((id, since));
        let style = ctx.style();
        let (delay, grace) = (
            style.interaction.tooltip_delay as f64,
            style.interaction.tooltip_grace_time as f64,
        );
        let elapsed = now - since;
        if elapsed >= delay || now - self.hover_last_shown < grace {
            let p = self.palette();
            let rect = widgets::paint_help_card(ctx, &p, anchor, &help);
            self.hover_last_shown = now;
            self.active_hover_card = Some((id, rect));
        } else {
            ctx.request_repaint_after_secs((delay - elapsed).max(0.01) as f32);
        }
    }
    #[cfg(test)]
    pub(crate) fn active_help_card(&self) -> Option<(egui::Id, egui::Rect)> {
        self.active_hover_card
    }
    /// 終了ボタンが押され、ホストにアプリの終了を求めているかを返す。
    pub fn exit_requested(&self) -> bool {
        self.exit_requested
    }
    /// 確定していない一時変更を元に戻してから、ホストに終了を求める。
    pub fn request_exit(&mut self) {
        self.dashboard_hidden();
        self.exit_requested = true;
    }
    fn text(&self, key: &str) -> &str {
        self.catalog.text(self.language, key)
    }
    fn setting_value_text(&self, value: Option<&SettingValue>) -> String {
        match value {
            Some(SettingValue::Bool(true)) => self.text("value_on").to_owned(),
            Some(SettingValue::Bool(false)) => self.text("value_off").to_owned(),
            Some(SettingValue::I32(value)) => value.to_string(),
            Some(SettingValue::F32(value)) => value.to_string(),
            Some(SettingValue::String(value)) => value.clone(),
            None => self.text("value_unset").to_owned(),
        }
    }
    fn capability_value_text(&self, value: &CapValue) -> String {
        match value {
            CapValue::Bool(value) => self
                .text(if *value { "value_on" } else { "value_off" })
                .to_owned(),
            CapValue::Integer(value) => value.to_string(),
            CapValue::Text(value) => value.clone(),
        }
    }
    fn value_type_text(&self, value_type: ValueType) -> &str {
        self.text(match value_type {
            ValueType::Bool => "type_bool",
            ValueType::I32 => "type_i32",
            ValueType::F32 => "type_f32",
            ValueType::String => "type_string",
        })
    }
    /// 調整済みの解説があればそれを、なければ `metadata` を並べた解説を作る。
    fn help_content(
        &self,
        section: &str,
        key: &str,
        title: String,
        key_line: String,
        metadata: Vec<(String, String)>,
    ) -> HelpContent {
        match self.catalog.setting_help(self.language, section, key) {
            Some(help) => HelpContent {
                title,
                key: key_line,
                summary: Some(help.summary),
                higher: Some((self.text("help_higher").to_owned(), help.higher)),
                lower: Some((self.text("help_lower").to_owned(), help.lower)),
                caution: help
                    .caution
                    .map(|caution| (self.text("help_caution").to_owned(), caution)),
                metadata: Vec::new(),
                note: None,
            },
            None => HelpContent {
                title,
                key: key_line,
                metadata,
                note: Some(self.text("help_unavailable").to_owned()),
                ..HelpContent::default()
            },
        }
    }
    /// 設定項目の画面上の名前。翻訳がなければキー名をそのまま使う。
    fn display_name(&self, section: &str, key: &str) -> String {
        let name = self.text(&format!("setting_{key}"));
        if name == "?" || section.is_empty() {
            key.to_owned()
        } else {
            name.to_owned()
        }
    }
    /// SteamVR の設定項目の解説。解説がない項目には定義ファイルから分かる型、既定値、定義元を並べる。
    fn setting_help(&self, entry: &SchemaEntry) -> HelpContent {
        let metadata = vec![
            (
                self.text("help_type").to_owned(),
                self.value_type_text(entry.value_type).to_owned(),
            ),
            (
                self.text("help_default").to_owned(),
                self.setting_value_text(entry.default.as_ref()),
            ),
            (
                self.text("help_source").to_owned(),
                entry
                    .source
                    .as_ref()
                    .map(|path| path.display().to_string())
                    .unwrap_or_else(|| self.text("user_defined").to_owned()),
            ),
        ];
        self.help_content(
            &entry.key.section,
            &entry.key.key,
            self.display_name(&entry.key.section, &entry.key.key),
            format!("{}.{}", entry.key.section, entry.key.key),
            metadata,
        )
    }
    /// 端末機能の解説。解説がない項目には機能 ID、インターフェース、現在値を並べる。
    fn capability_help(&self, name: &str, value: &str) -> HelpContent {
        let interface = name
            .rsplit_once('.')
            .map_or(name, |(interface, _)| interface);
        let metadata = vec![
            (self.text("help_capability_id").to_owned(), name.to_owned()),
            (self.text("help_interface").to_owned(), interface.to_owned()),
            (self.text("old_value").to_owned(), value.to_owned()),
        ];
        self.help_content(
            "steamos-manager",
            name,
            capability_title(name).to_owned(),
            capability_short_id(name).to_owned(),
            metadata,
        )
    }
    fn apply_kind_text(&self, kind: ApplyKind) -> &str {
        self.text(match kind {
            ApplyKind::Live => "apply_live",
            ApplyKind::RestartSteamVR => "apply_restart_steamvr",
            ApplyKind::RestartApp => "apply_restart_app",
            ApplyKind::Reboot => "apply_reboot",
            ApplyKind::Unknown => "apply_unknown",
        })
    }
    /// CLI の指定は起動時の初期値だけに効く。画面で切り替えた値は常に config.toml へ保存する。
    pub fn switch_language(&mut self, language: Language) {
        self.language = language;
        self.config.ui.lang = Some(language);
        if let Err(error) = self.config.save(&self.config_path) {
            self.banner = Some(error.to_string());
        }
    }
    /// 配色を即時に切り替え、言語と同じく config.toml へ保存する。
    pub fn switch_theme(&mut self, ctx: &egui::Context, theme: ThemeMode) {
        self.theme = theme;
        ThemePalette::for_mode(theme).apply(ctx, theme);
        self.config.ui.theme = Some(theme.into());
        if let Err(error) = self.config.save(&self.config_path) {
            self.banner = Some(error.to_string());
        }
    }
    /// 値を安全確認にかけ、問題がなければ書き込み前の確認ダイアログを開く。
    fn begin_setting_edit(&mut self, key: &SettingKey, value: SettingValue) {
        let Some(entry) = self.schema.entries.iter().find(|entry| entry.key == *key) else {
            self.banner = Some("unknown setting".into());
            return;
        };
        match SafetyGate::check(
            &value,
            entry.value_type,
            entry.curated.as_ref(),
            self.flags,
            true,
        ) {
            Ok(()) => {
                let old = self.backend.get(key, entry.value_type).ok().flatten();
                self.pending = Some(PendingChange {
                    key: key.clone(),
                    old,
                    new: value,
                    deadline: None,
                });
            }
            Err(error) => self.banner = Some(error.to_string()),
        }
    }
    fn parse_input(&self, entry: &SchemaEntry) -> Option<SettingValue> {
        use fu_core::settings::ValueType;
        match entry.value_type {
            ValueType::Bool => self.edit_value.parse().ok().map(SettingValue::Bool),
            ValueType::I32 => self.edit_value.parse().ok().map(SettingValue::I32),
            ValueType::F32 => self.edit_value.parse().ok().map(SettingValue::F32),
            ValueType::String => Some(SettingValue::String(self.edit_value.clone())),
        }
    }
    fn parse_preference_input(&self, value_type: ValueType) -> Option<SettingValue> {
        match value_type {
            ValueType::Bool => self
                .preference_edit_value
                .parse()
                .ok()
                .map(SettingValue::Bool),
            ValueType::I32 => self
                .preference_edit_value
                .parse()
                .ok()
                .map(SettingValue::I32),
            ValueType::F32 => self
                .preference_edit_value
                .parse()
                .ok()
                .map(SettingValue::F32),
            ValueType::String => Some(SettingValue::String(self.preference_edit_value.clone())),
        }
    }
    fn apply_preference(&mut self) {
        self.pending_preference = None;
        self.banner = Some("preferences are read-only".into());
    }
    fn apply_pending(&mut self) {
        let Some(pending) = self.pending.as_mut() else {
            return;
        };
        if pending.deadline.is_some() {
            return;
        }
        if let Err(error) = self
            .backend
            .set(&pending.key, &pending.new)
            .and_then(|_| self.backend.flush())
        {
            self.banner = Some(error.to_string());
            self.pending = None;
        } else if self.backend.kind() == BackendKind::Live {
            self.values
                .insert(pending.key.clone(), Some(pending.new.clone()));
            if let Some(entry) = self
                .schema
                .entries
                .iter()
                .find(|item| item.key == pending.key)
            {
                if entry.curated.as_ref().is_some_and(|meta| meta.risky_visual) {
                    pending.deadline = Some(Instant::now() + Duration::from_secs(15));
                } else {
                    self.commit_live_change();
                }
            }
        } else {
            self.values
                .insert(pending.key.clone(), Some(pending.new.clone()));
            self.pending = None;
            self.refresh_backups();
        }
    }
    fn commit_live_change(&mut self) {
        let Some(pending) = self.pending.clone() else {
            return;
        };
        let result = self
            .data
            .data_dir
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("data directory missing"))
            .and_then(|dir| {
                ChangeJournal::new(dir).record(
                    "steamvr",
                    pending.key.clone(),
                    pending.old.clone(),
                    Some(pending.new.clone()),
                )
            });
        if let Err(error) = result {
            self.banner = Some(error.to_string());
            if let Some(change) = self.pending.as_mut() {
                change.deadline = Some(Instant::now());
            }
            self.revert_pending();
        } else {
            self.session_changes.push(SessionChange::Setting(pending));
            self.pending = None;
        }
    }
    /// 戻す値が安全確認を通るか、書き込む前に確かめる。
    fn validate_setting_undo(&self, changes: &[PendingChange]) -> anyhow::Result<()> {
        for change in changes {
            let entry = self
                .schema
                .entries
                .iter()
                .find(|entry| entry.key == change.key)
                .ok_or_else(|| anyhow::anyhow!("unknown setting in journal"))?;
            let value = change.old.as_ref().unwrap_or(&change.new);
            SafetyGate::check(
                value,
                entry.value_type,
                entry.curated.as_ref(),
                self.flags,
                true,
            )?;
        }
        Ok(())
    }
    /// SteamVR 設定を以前の値へ戻し、途中で失敗したら戻した分を元に戻す。
    fn write_setting_undo(&mut self, changes: &[PendingChange]) -> anyhow::Result<()> {
        if changes.is_empty() {
            return Ok(());
        }
        self.validate_setting_undo(changes)?;
        let mut applied: Vec<&PendingChange> = Vec::new();
        for change in changes {
            let write = match &change.old {
                Some(value) => self.backend.set(&change.key, value),
                None => self.backend.remove(&change.key),
            };
            if let Err(error) = write {
                for previous in applied.iter().rev() {
                    self.backend.set(&previous.key, &previous.new)?;
                }
                self.backend.flush()?;
                return Err(error);
            }
            applied.push(change);
        }
        if let Err(error) = self.backend.flush() {
            for previous in applied.iter().rev() {
                self.backend.set(&previous.key, &previous.new)?;
            }
            self.backend.flush()?;
            return Err(error);
        }
        for change in changes {
            self.values.insert(change.key.clone(), change.old.clone());
        }
        Ok(())
    }
    fn session_setting_changes(&self, start: usize, count: usize) -> Vec<PendingChange> {
        self.session_changes
            .get(start..start + count)
            .unwrap_or_default()
            .iter()
            .rev()
            .filter_map(|change| match change {
                SessionChange::Setting(change) => Some(change.clone()),
                SessionChange::Capability(_) => None,
            })
            .collect()
    }
    /// 直近の変更を新しい順に戻す。端末機能は別スレッドで戻し、その結果を待って SteamVR 設定を戻す。
    fn undo_session_changes(&mut self, count: usize) {
        if self
            .hardware_requests
            .values()
            .any(|request| matches!(request, HardwareRequest::Undo { .. }))
        {
            self.banner = Some(self.text("loading").to_owned());
            return;
        }
        let count = count.min(self.session_changes.len());
        let start = self.session_changes.len() - count;
        if let Err(error) = self.validate_setting_undo(&self.session_setting_changes(start, count))
        {
            self.banner = Some(error.to_string());
            return;
        }
        let reverts: Vec<HardwareRevert> = self.session_changes[start..]
            .iter()
            .rev()
            .filter_map(|change| match change {
                SessionChange::Capability(change) => Some(HardwareRevert {
                    id: change.id.clone(),
                    expected_current: change.new.clone(),
                    restore: change.old.clone(),
                }),
                SessionChange::Setting(_) => None,
            })
            .collect();
        if reverts.is_empty() {
            self.finish_undo(start, count, Vec::new());
        } else {
            self.request_hardware_revert(reverts, HardwareRequest::Undo { start, count });
        }
    }
    fn finish_undo(&mut self, start: usize, count: usize, hardware: Vec<HardwareChange>) {
        let changes = self.session_setting_changes(start, count);
        match self.write_setting_undo(&changes) {
            Ok(()) => {
                if start + count <= self.session_changes.len() {
                    self.session_changes.drain(start..start + count);
                }
            }
            Err(error) => {
                self.banner = Some(error.to_string());
                let rollback: Vec<HardwareRevert> = hardware
                    .into_iter()
                    .map(|change| HardwareRevert {
                        id: change.id,
                        expected_current: change.new,
                        restore: change.old,
                    })
                    .collect();
                if !rollback.is_empty() {
                    self.request_hardware_revert(rollback, HardwareRequest::UndoRollback);
                }
            }
        }
    }
    /// 端末機能を別スレッドへ渡し、画面の更新を止めずに処理する。
    pub fn attach_system(&mut self, system: Box<dyn SystemBackend>) {
        self.system = Some(SystemWorker::spawn(system));
        self.send_system(SystemCmd::ReadAll);
    }
    fn send_system(&mut self, command: SystemCmd) -> bool {
        let result = match self.system.as_ref() {
            Some(worker) => worker.send(command),
            None => Err(anyhow::anyhow!("system backend unavailable")),
        };
        match result {
            Ok(()) => {
                self.system_in_flight += 1;
                true
            }
            Err(error) => {
                self.banner = Some(error.to_string());
                false
            }
        }
    }
    /// 別スレッドで処理中の端末機能の命令があるかを返す。
    pub fn system_busy(&self) -> bool {
        self.system_in_flight > 0
    }
    /// 端末機能を調べ直す。
    pub fn refresh_hardware(&mut self) {
        self.send_system(SystemCmd::Probe);
    }
    /// 編集画面を開き、現在値と制約を別スレッドへ要求する。届くまでは読み込み中と表示する。
    pub fn open_capability_editor(&mut self, id: CapabilityId) {
        self.capability_editor = Some(CapabilityEditor {
            id: id.clone(),
            loaded: None,
        });
        self.send_system(SystemCmd::OpenEditor(id));
    }
    fn request_hardware_revert(
        &mut self,
        entries: Vec<HardwareRevert>,
        purpose: HardwareRequest,
    ) -> bool {
        let Some(request) = self.system.as_mut().map(SystemWorker::next_request) else {
            self.banner = Some("system backend unavailable".into());
            return false;
        };
        let sent = self.send_system(SystemCmd::RevertHardwareEntries {
            request,
            entries,
            flags: self.flags,
            confirmed: true,
        });
        if sent {
            self.hardware_requests.insert(request, purpose);
        }
        sent
    }
    fn set_capability_rows(&mut self, rows: Vec<CapabilityRow>) {
        self.capability_values.clear();
        let mut display = Vec::with_capacity(rows.len());
        for row in rows {
            let text = match row.value {
                Ok(value) => {
                    let text = self.capability_value_text(&value);
                    self.capability_values.insert(row.id.clone(), value);
                    text
                }
                Err(error) => error,
            };
            display.push((row.id, text, row.writable));
        }
        self.data.capabilities = display;
        self.preset_selected_capabilities
            .retain(|name| self.data.capabilities.iter().any(|row| row.0 == *name));
    }
    fn update_capability(&mut self, id: &CapabilityId, value: CapValue) {
        let text = self.capability_value_text(&value);
        if let Some(row) = self.data.capabilities.iter_mut().find(|row| row.0 == id.0) {
            row.1 = text;
        }
        self.capability_values.insert(id.0.clone(), value);
    }
    fn journal_capability(
        &self,
        id: &CapabilityId,
        old: &CapValue,
        new: &CapValue,
    ) -> anyhow::Result<()> {
        let dir = self
            .data
            .data_dir
            .as_deref()
            .context("data directory missing")?;
        ChangeJournal::new(dir).record(
            "steamos-manager",
            SettingKey::new("steamos-manager", &id.0),
            Some(cap_to_setting(old)?),
            Some(cap_to_setting(new)?),
        )
    }
    fn handle_system_result(&mut self, result: SystemResult) {
        match result {
            SystemResult::Capabilities(rows) => self.set_capability_rows(rows),
            SystemResult::Editor {
                id,
                current,
                constraints,
            } => {
                let Some(editor) = self.capability_editor.as_mut().filter(|e| e.id == id) else {
                    return;
                };
                match current {
                    Ok(current) => {
                        let options = match &current {
                            CapValue::Bool(_) => vec!["true".into(), "false".into()],
                            _ => constraints.choices.clone().unwrap_or_default(),
                        };
                        self.capability_edit_value = capability_input_text(&current);
                        editor.loaded = Some(EditorData {
                            current,
                            constraints,
                            options,
                        });
                    }
                    Err(error) => {
                        self.capability_editor = None;
                        self.banner = Some(error);
                    }
                }
            }
            SystemResult::Written {
                id,
                old,
                new,
                note,
                result,
            } => match result {
                Err(error) => self.banner = Some(error),
                Ok(()) if note == "edit" => {
                    self.update_capability(&id, new.clone());
                    if let Err(error) = self.journal_capability(&id, &old, &new) {
                        self.banner = Some(error.to_string());
                        self.send_system(SystemCmd::Write {
                            id,
                            expected_old: new,
                            new_value: old,
                            note: "rollback".into(),
                            flags: self.flags,
                            confirmed: true,
                        });
                    } else {
                        self.session_changes
                            .push(SessionChange::Capability(HardwareChange { id, old, new }));
                    }
                }
                Ok(()) => self.update_capability(&id, new),
            },
            SystemResult::HardwareApplied { request, result } => {
                match (self.hardware_requests.remove(&request), result) {
                    (
                        Some(HardwareRequest::PresetApply {
                            preset,
                            steamvr_previous,
                        }),
                        Ok(changes),
                    ) => self.finish_preset(preset, steamvr_previous, changes),
                    (_, Ok(changes)) => {
                        for change in changes {
                            self.update_capability(&change.id, change.new);
                        }
                    }
                    (_, Err(error)) => self.banner = Some(error),
                }
            }
            SystemResult::HardwareReverted { request, result } => {
                match (self.hardware_requests.remove(&request), result) {
                    (Some(HardwareRequest::Undo { start, count }), Ok(changes)) => {
                        for change in &changes {
                            self.update_capability(&change.id, change.new.clone());
                        }
                        self.finish_undo(start, count, changes);
                    }
                    (_, Ok(changes)) => {
                        for change in changes {
                            self.update_capability(&change.id, change.new);
                        }
                    }
                    (_, Err(error)) => self.banner = Some(error),
                }
            }
        }
    }
    fn refresh_logs(&mut self) {
        let _ = self.worker_tx.send(WorkerCommand::RefreshLogs(
            self.data.log_sources.clone(),
            self.log_search.clone(),
        ));
    }
    fn export_logs(&mut self) {
        let Some(data_dir) = self.data.data_dir.clone() else {
            self.banner = Some("data directory missing".into());
            return;
        };
        let home = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from)
            .unwrap_or_default();
        let username = std::env::var("USER")
            .or_else(|_| std::env::var("USERNAME"))
            .unwrap_or_default();
        let _ = self.worker_tx.send(WorkerCommand::ExportLogs {
            sources: self.data.log_sources.clone(),
            info: SystemInfo {
                values: self.data.system.clone(),
            },
            redact: self.log_redact,
            home,
            username,
            data_dir,
        });
    }
    /// バックグラウンド処理の完了通知を画面状態に反映する。
    pub fn poll_worker(&mut self) -> bool {
        let mut changed = false;
        while let Ok(result) = self.worker_rx.try_recv() {
            changed = true;
            match result {
                WorkerResult::Telemetry(values) => self.data.telemetry = values,
                WorkerResult::Logs(logs) => self.data.logs = logs,
                WorkerResult::Export(Ok(path)) => {
                    self.banner = Some(format!("{}: {}", self.text("export"), path.display()))
                }
                WorkerResult::Export(Err(error)) => self.banner = Some(error),
            }
        }
        let results: Vec<_> =
            std::iter::from_fn(|| self.system.as_ref().and_then(SystemWorker::try_recv)).collect();
        for result in results {
            changed = true;
            self.system_in_flight = self.system_in_flight.saturating_sub(1);
            self.handle_system_result(result);
        }
        changed
    }
    /// オーバーレイの表示状態をワーカーの更新間隔に伝える。
    pub fn set_dashboard_visible(&mut self, visible: bool) {
        if self.dashboard_visible != visible {
            self.dashboard_visible = visible;
            let _ = self.worker_tx.send(WorkerCommand::Visibility(visible));
        }
    }
    fn restore_backup(&mut self, entry: &BackupEntry) {
        let result = (|| -> anyhow::Result<()> {
            let target = self
                .data
                .settings_path
                .as_deref()
                .ok_or_else(|| anyhow::anyhow!("settings path missing"))?;
            let data_dir = self
                .data
                .data_dir
                .as_deref()
                .ok_or_else(|| anyhow::anyhow!("data directory missing"))?;
            let store = BackupStore::new(data_dir);
            let bytes = store.verified_bytes(target, entry)?;
            let backup = JsonDocument::parse(std::str::from_utf8(&bytes)?)?;
            let current = JsonDocument::parse(&std::fs::read_to_string(target)?)?;
            let plan = live_restore_plan(&current, &backup);
            for (key, new) in &plan {
                let schema_entry = self.schema.entries.iter().find(|item| item.key == *key);
                let old = current.get(key);
                let value = new.as_ref().or(old.as_ref());
                if let Some(value) = value {
                    let value_type = schema_entry
                        .map(|item| item.value_type)
                        .unwrap_or(value.value_type());
                    SafetyGate::check(
                        value,
                        value_type,
                        schema_entry.and_then(|item| item.curated.as_ref()),
                        self.flags,
                        true,
                    )?;
                }
            }
            if self.backend.kind() == BackendKind::Live {
                store.create(target, "pre-restore")?;
                apply_live_restore_plan(
                    self.backend.as_mut(),
                    &plan,
                    &self.schema,
                    self.flags,
                    true,
                )?;
            } else {
                let snapshot = FileSnapshot::read(target)?;
                store.restore(target, entry, &snapshot)?;
                self.backend = Box::new(FileSettings::open(target.to_path_buf(), data_dir)?);
            }
            for (key, value) in plan {
                self.values.insert(key, value);
            }
            Ok(())
        })();
        if let Err(error) = result {
            self.banner = Some(error.to_string());
        } else {
            self.refresh_backups();
        }
    }
    fn refresh_backups(&mut self) {
        if let (Some(settings_path), Some(data_dir)) = (
            self.data.settings_path.as_deref(),
            self.data.data_dir.as_deref(),
        ) {
            match BackupStore::new(data_dir).entries(settings_path) {
                Ok(backups) => {
                    self.data.backups = backups
                        .iter()
                        .map(|entry| format!("{}: {}", entry.file, entry.reason))
                        .collect();
                    self.data.backup_entries = backups;
                }
                Err(error) => self.banner = Some(error.to_string()),
            }
        }
    }
    fn reset_setting(&mut self, key: &SettingKey) {
        let result = (|| -> anyhow::Result<()> {
            let entry = self
                .schema
                .entries
                .iter()
                .find(|item| item.key == *key)
                .ok_or_else(|| anyhow::anyhow!("unknown setting"))?;
            let old = self.backend.get(key, entry.value_type)?;
            if let Some(value) = entry.default.as_ref().or(old.as_ref()) {
                SafetyGate::check(
                    value,
                    entry.value_type,
                    entry.curated.as_ref(),
                    self.flags,
                    true,
                )?;
            }
            self.backend.remove(key)?;
            self.backend.flush()?;
            self.values.insert(key.clone(), None);
            if let Some(data_dir) = self.data.data_dir.as_deref() {
                ChangeJournal::new(data_dir).record("steamvr", key.clone(), old, None)?;
            }
            Ok(())
        })();
        if let Err(error) = result {
            self.banner = Some(error.to_string());
        } else {
            self.refresh_backups();
        }
    }
    /// 適用中のプリセットを戻す。端末機能は現在値を確かめたうえで別スレッドで戻す。
    fn revert_preset(&mut self) {
        let Some((preset, previous, _)) = self.active_preset.take() else {
            return;
        };
        let mut reverts = Vec::new();
        let mut steamvr_reverted = false;
        for (entry, (target, key, value)) in preset.entries.iter().zip(previous).rev() {
            match &target {
                PresetTarget::SteamVR => {
                    let result = match &value {
                        Some(value) => self.backend.set(&key, value),
                        None => self.backend.remove(&key),
                    };
                    if let Err(error) = result {
                        self.banner = Some(error.to_string());
                    }
                    self.values.insert(key, value);
                    steamvr_reverted = true;
                }
                PresetTarget::SteamOSManager(name) => {
                    let Some(old) = value else {
                        continue;
                    };
                    match (setting_to_cap(&entry.value), setting_to_cap(&old)) {
                        (Ok(expected_current), Ok(restore)) => reverts.push(HardwareRevert {
                            id: CapabilityId(name.clone()),
                            expected_current,
                            restore,
                        }),
                        (Err(error), _) | (_, Err(error)) => self.banner = Some(error.to_string()),
                    }
                }
            }
        }
        if steamvr_reverted {
            if let Err(error) = self.backend.flush() {
                self.banner = Some(error.to_string());
            }
        }
        if !reverts.is_empty() {
            self.request_hardware_revert(reverts, HardwareRequest::PresetRevert);
        }
    }
    /// SteamVR 設定を検証して現在値を控え、端末機能の書き込み内容をまとめる。
    fn prepare_preset(
        &self,
        preset: &Preset,
    ) -> anyhow::Result<(SteamVrPrevious, Vec<(CapabilityId, CapValue)>)> {
        let mut steamvr = Vec::new();
        let mut hardware = Vec::new();
        for entry in &preset.entries {
            match &entry.target {
                PresetTarget::SteamVR => {
                    let item = self
                        .schema
                        .entries
                        .iter()
                        .find(|item| item.key == entry.key)
                        .with_context(|| format!("unknown key: {}", entry.key.key))?;
                    SafetyGate::check(
                        &entry.value,
                        item.value_type,
                        item.curated.as_ref(),
                        self.flags,
                        true,
                    )?;
                    steamvr.push((
                        entry.key.clone(),
                        self.backend.get(&entry.key, item.value_type)?,
                    ));
                }
                PresetTarget::SteamOSManager(name) => {
                    if entry.key.section != "steamos-manager" || entry.key.key != *name {
                        anyhow::bail!("capability key mismatch");
                    }
                    hardware.push((CapabilityId(name.clone()), setting_to_cap(&entry.value)?));
                }
            }
        }
        Ok((steamvr, hardware))
    }
    /// プリセットを適用する。端末機能を含む場合は、別スレッドでの書き込みが済んでから SteamVR 設定を書き込む。
    fn apply_preset(&mut self, preset: Preset) {
        let (steamvr_previous, hardware) = match self.prepare_preset(&preset) {
            Ok(prepared) => prepared,
            Err(error) => {
                self.banner = Some(error.to_string());
                return;
            }
        };
        if hardware.is_empty() {
            self.finish_preset(preset, steamvr_previous, Vec::new());
            return;
        }
        let Some(request) = self.system.as_mut().map(SystemWorker::next_request) else {
            self.banner = Some("system backend unavailable".into());
            return;
        };
        if self.send_system(SystemCmd::ApplyHardwareEntries {
            request,
            entries: hardware,
            flags: self.flags,
            confirmed: true,
        }) {
            self.hardware_requests.insert(
                request,
                HardwareRequest::PresetApply {
                    preset,
                    steamvr_previous,
                },
            );
        }
    }
    /// SteamVR 設定をまとめて書き込み、失敗したら書き込んだ分を戻す。
    fn write_steamvr_entries(
        &mut self,
        entries: &[(SettingKey, SettingValue)],
        previous: &SteamVrPrevious,
    ) -> anyhow::Result<()> {
        if entries.is_empty() {
            return Ok(());
        }
        let mut applied = 0;
        let result = (|| {
            for (key, value) in entries {
                self.backend.set(key, value)?;
                applied += 1;
            }
            self.backend.flush()
        })();
        if let Err(error) = result {
            for (key, _) in entries[..applied].iter().rev() {
                match previous
                    .iter()
                    .find(|(item, _)| item == key)
                    .and_then(|(_, value)| value.clone())
                {
                    Some(value) => self.backend.set(key, &value)?,
                    None => self.backend.remove(key)?,
                }
            }
            self.backend.flush()?;
            return Err(error);
        }
        Ok(())
    }
    fn finish_preset(
        &mut self,
        preset: Preset,
        steamvr_previous: SteamVrPrevious,
        hardware: Vec<HardwareChange>,
    ) {
        let steamvr: Vec<(SettingKey, SettingValue)> = preset
            .entries
            .iter()
            .filter(|entry| matches!(entry.target, PresetTarget::SteamVR))
            .map(|entry| (entry.key.clone(), entry.value.clone()))
            .collect();
        if let Err(error) = self.write_steamvr_entries(&steamvr, &steamvr_previous) {
            self.banner = Some(error.to_string());
            let rollback: Vec<HardwareRevert> = hardware
                .into_iter()
                .map(|change| HardwareRevert {
                    id: change.id,
                    expected_current: change.new,
                    restore: change.old,
                })
                .collect();
            if !rollback.is_empty() {
                self.request_hardware_revert(rollback, HardwareRequest::PresetRollback);
            }
            return;
        }
        for (key, value) in steamvr {
            self.values.insert(key, Some(value));
        }
        for change in &hardware {
            self.update_capability(&change.id, change.new.clone());
        }
        let previous: PreviousValues = preset
            .entries
            .iter()
            .map(|entry| {
                let old = match &entry.target {
                    PresetTarget::SteamVR => steamvr_previous
                        .iter()
                        .find(|(key, _)| *key == entry.key)
                        .and_then(|(_, value)| value.clone()),
                    PresetTarget::SteamOSManager(name) => hardware
                        .iter()
                        .find(|change| change.id.0 == *name)
                        .and_then(|change| cap_to_setting(&change.old).ok()),
                };
                (entry.target.clone(), entry.key.clone(), old)
            })
            .collect();
        if self.backend.kind() == BackendKind::Live && preset.risky_visual(&self.schema) {
            self.active_preset = Some((preset, previous, Instant::now() + Duration::from_secs(15)));
        } else if let Err(error) = self.record_preset(&preset, &previous) {
            self.banner = Some(error.to_string());
        }
    }
    /// 適用したプリセットを変更履歴とセッションの変更に記録する。
    fn record_preset(&mut self, preset: &Preset, previous: &PreviousValues) -> anyhow::Result<()> {
        let live = self.backend.kind() == BackendKind::Live;
        for (entry, (_, _, old)) in preset.entries.iter().zip(previous.iter()) {
            let target = match &entry.target {
                PresetTarget::SteamVR if !live => continue,
                PresetTarget::SteamVR => "steamvr",
                PresetTarget::SteamOSManager(_) => "steamos-manager",
            };
            let dir = self
                .data
                .data_dir
                .as_deref()
                .context("data directory missing")?;
            ChangeJournal::new(dir).record(
                target,
                entry.key.clone(),
                old.clone(),
                Some(entry.value.clone()),
            )?;
            match &entry.target {
                PresetTarget::SteamVR => {
                    self.session_changes
                        .push(SessionChange::Setting(PendingChange {
                            key: entry.key.clone(),
                            old: old.clone(),
                            new: entry.value.clone(),
                            deadline: None,
                        }))
                }
                PresetTarget::SteamOSManager(name) => {
                    if let Some(old) = old {
                        self.session_changes
                            .push(SessionChange::Capability(HardwareChange {
                                id: CapabilityId(name.clone()),
                                old: setting_to_cap(old)?,
                                new: setting_to_cap(&entry.value)?,
                            }));
                    }
                }
            }
        }
        Ok(())
    }
    fn commit_preset(&mut self) {
        if let Some((preset, previous, _)) = self.active_preset.take() {
            if let Err(error) = self.record_preset(&preset, &previous) {
                self.banner = Some(error.to_string());
                self.active_preset = Some((preset, previous, Instant::now()));
                self.revert_preset();
            }
        }
    }
    fn create_preset(&mut self) {
        let result = (|| -> anyhow::Result<()> {
            let directory = self
                .data
                .preset_dir
                .as_deref()
                .ok_or_else(|| anyhow::anyhow!("preset directory missing"))?;
            let name = self.preset_name.trim();
            if name.is_empty() {
                anyhow::bail!("preset name is empty");
            }
            let filename: String = name
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                        c
                    } else {
                        '_'
                    }
                })
                .collect();
            let mut entries = self
                .preset_selected
                .iter()
                .filter_map(|key| {
                    self.values
                        .get(key)
                        .and_then(Clone::clone)
                        .map(|value| PresetEntry {
                            target: PresetTarget::SteamVR,
                            key: key.clone(),
                            value,
                        })
                })
                .collect::<Vec<_>>();
            for name in &self.preset_selected_capabilities {
                let value = cap_to_setting(
                    self.capability_values
                        .get(name)
                        .with_context(|| format!("{name}: {}", self.text("loading")))?,
                )?;
                entries.push(PresetEntry {
                    target: PresetTarget::SteamOSManager(name.clone()),
                    key: SettingKey::new("steamos-manager", name),
                    value,
                });
            }
            if entries.is_empty() {
                anyhow::bail!("select settings with current values");
            }
            std::fs::create_dir_all(directory)?;
            let filename = format!("{filename}.json");
            Preset {
                name: name.into(),
                entries,
            }
            .export(&directory.join(&filename))?;
            if !self.data.presets.contains(&filename) {
                self.data.presets.push(filename);
            }
            Ok(())
        })();
        if let Err(error) = result {
            self.banner = Some(error.to_string());
        }
    }
    fn import_preset(&mut self) {
        let result = (|| -> anyhow::Result<()> {
            let preset = Preset::import(std::path::Path::new(&self.preset_import_path))?;
            let directory = self
                .data
                .preset_dir
                .as_deref()
                .ok_or_else(|| anyhow::anyhow!("preset directory missing"))?;
            std::fs::create_dir_all(directory)?;
            let filename = format!("imported-{}.json", self.data.presets.len());
            preset.export(&directory.join(&filename))?;
            self.data.presets.push(filename);
            Ok(())
        })();
        if let Err(error) = result {
            self.banner = Some(error.to_string());
        }
    }
    fn export_preset(&mut self) {
        let result = (|| -> anyhow::Result<()> {
            let directory = self
                .data
                .preset_dir
                .as_deref()
                .ok_or_else(|| anyhow::anyhow!("preset directory missing"))?;
            let name = self
                .preset_export_name
                .as_deref()
                .ok_or_else(|| anyhow::anyhow!("select preset"))?;
            let preset = Preset::import(&directory.join(name))?;
            preset.export(std::path::Path::new(&self.preset_export_path))
        })();
        if let Err(error) = result {
            self.banner = Some(error.to_string());
        }
    }
    /// 編集画面の入力を、届いている制約で検証して確認ダイアログ用の変更にする。
    fn prepare_capability_change(&self) -> anyhow::Result<(CapabilityId, CapValue, CapValue)> {
        let editor = self
            .capability_editor
            .as_ref()
            .context("editor is closed")?;
        let data = editor
            .loaded
            .as_ref()
            .context("device values are loading")?;
        let new = parse_capability_input(&data.current, &self.capability_edit_value)?;
        validate_capability_value(&editor.id, &new, &data.constraints, self.flags, true)?;
        Ok((editor.id.clone(), data.current.clone(), new))
    }
    /// 確認済みの変更を別スレッドへ送る。現在値の照合と安全確認は書き込み直前にも行う。
    fn apply_capability(&mut self) {
        let Some((id, old, new)) = self.pending_capability.take() else {
            return;
        };
        self.send_system(SystemCmd::Write {
            id,
            expected_old: old,
            new_value: new,
            note: "edit".into(),
            flags: self.flags,
            confirmed: true,
        });
    }
    fn revert_pending(&mut self) {
        if let Some(pending) = self.pending.take() {
            if pending.deadline.is_some() {
                self.values.insert(pending.key.clone(), pending.old.clone());
                let result = match pending.old {
                    Some(old) => self.backend.set(&pending.key, &old),
                    None => self.backend.remove(&pending.key),
                };
                if let Err(error) = result.and_then(|_| self.backend.flush()) {
                    self.banner = Some(error.to_string());
                }
            }
        }
    }
    pub fn dashboard_hidden(&mut self) {
        self.set_dashboard_visible(false);
        self.revert_pending();
        self.revert_preset();
    }
}
impl Drop for AppUi {
    fn drop(&mut self) {
        self.revert_pending();
        self.revert_preset();
        // 終了前に、端末機能を戻す処理の結果を最大 3 秒待つ。
        let deadline = Instant::now() + Duration::from_secs(3);
        while self.hardware_requests.values().any(|request| {
            matches!(
                request,
                HardwareRequest::PresetRevert
                    | HardwareRequest::PresetRollback
                    | HardwareRequest::UndoRollback
            )
        }) {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let Some(result) = self
                .system
                .as_ref()
                .filter(|_| !remaining.is_zero())
                .and_then(|worker| worker.recv_timeout(remaining))
            else {
                break;
            };
            self.system_in_flight = self.system_in_flight.saturating_sub(1);
            self.handle_system_result(result);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::Id;
    struct SharedLiveValue(std::sync::Arc<std::sync::Mutex<Option<SettingValue>>>);
    impl SettingsBackend for SharedLiveValue {
        fn kind(&self) -> BackendKind {
            BackendKind::Live
        }
        fn get(&self, _key: &SettingKey, _ty: ValueType) -> anyhow::Result<Option<SettingValue>> {
            Ok(self.0.lock().unwrap().clone())
        }
        fn set(&mut self, _key: &SettingKey, value: &SettingValue) -> anyhow::Result<()> {
            *self.0.lock().unwrap() = Some(value.clone());
            Ok(())
        }
        fn remove(&mut self, _key: &SettingKey) -> anyhow::Result<()> {
            *self.0.lock().unwrap() = None;
            Ok(())
        }
        fn flush(&mut self) -> anyhow::Result<()> {
            Ok(())
        }
    }
    #[test]
    fn dashboard_hide_and_app_drop_revert_unkept_live_change() {
        let value = std::sync::Arc::new(std::sync::Mutex::new(Some(SettingValue::F32(1.2))));
        let mut app = AppUi::new(
            &egui::Context::default(),
            Box::new(SharedLiveValue(value.clone())),
            Schema::default(),
            PathBuf::from("config.toml"),
            AppConfig::default(),
            Language::En,
            ThemeMode::Dark,
        );
        let key = SettingKey::new("steamvr", "analogGain");
        let change = PendingChange {
            key,
            old: Some(SettingValue::F32(1.0)),
            new: SettingValue::F32(1.2),
            deadline: Some(Instant::now() + Duration::from_secs(15)),
        };
        app.pending = Some(change.clone());
        app.dashboard_hidden();
        assert_eq!(*value.lock().unwrap(), Some(SettingValue::F32(1.0)));
        *value.lock().unwrap() = Some(SettingValue::F32(1.2));
        app.pending = Some(change);
        drop(app);
        assert_eq!(*value.lock().unwrap(), Some(SettingValue::F32(1.0)));
    }
    #[test]
    fn exit_request_reverts_unkept_live_change() {
        let value = std::sync::Arc::new(std::sync::Mutex::new(Some(SettingValue::F32(1.2))));
        let mut app = AppUi::new(
            &egui::Context::default(),
            Box::new(SharedLiveValue(value.clone())),
            Schema::default(),
            PathBuf::from("config.toml"),
            AppConfig::default(),
            Language::En,
            ThemeMode::Dark,
        );
        assert!(!app.exit_requested());
        app.pending = Some(PendingChange {
            key: SettingKey::new("steamvr", "analogGain"),
            old: Some(SettingValue::F32(1.0)),
            new: SettingValue::F32(1.2),
            deadline: Some(Instant::now() + Duration::from_secs(15)),
        });
        app.request_exit();
        assert!(app.exit_requested());
        assert!(app.pending.is_none());
        assert_eq!(*value.lock().unwrap(), Some(SettingValue::F32(1.0)));
    }
    #[test]
    fn clicking_top_right_exit_button_requests_exit() {
        let ctx = egui::Context::default();
        let mut app = AppUi::new(
            &ctx,
            Box::new(fu_mock::MockSettings::default()),
            Schema::default(),
            PathBuf::from("config.toml"),
            AppConfig::default(),
            Language::En,
            ThemeMode::Dark,
        );
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0));
        // 右上の終了ボタンの中央付近を押して離す。
        let target = egui::pos2(1280.0 - 8.0 - 60.0, 8.0 + 32.0);
        // ボタンの位置が前のフレームまでに確定してからでないとホバーが判定されないため、先に 2 フレーム描画する。
        let frames = [
            vec![egui::Event::PointerMoved(target)],
            Vec::new(),
            vec![egui::Event::PointerButton {
                pos: target,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::default(),
            }],
            vec![egui::Event::PointerButton {
                pos: target,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::default(),
            }],
        ];
        for (index, events) in frames.into_iter().enumerate() {
            let input = egui::RawInput {
                screen_rect: Some(screen),
                time: Some(index as f64 * 0.05),
                events,
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| app.show(ctx));
        }
        assert!(app.exit_requested());
    }
    #[test]
    fn preference_edit_is_rejected() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("vrpreferences.json");
        let original = r#"{"applications":{"sample":{"steam_frame":{"preferResolution":2048,"unknown":true}}}}"#;
        std::fs::write(&path, original).unwrap();
        let mut app = AppUi::new(
            &egui::Context::default(),
            Box::new(fu_mock::MockSettings::default()),
            Schema::default(),
            temp.path().join("config.toml"),
            AppConfig::default(),
            Language::En,
            ThemeMode::Dark,
        );
        app.data.preferences_path = Some(path.clone());
        app.data.preferences_text = Some(original.into());
        app.data.data_dir = Some(temp.path().to_path_buf());
        app.data.preferences.push((
            "sample".into(),
            "preferResolution".into(),
            SettingValue::I32(2048),
        ));
        app.pending_preference = Some((
            "sample".into(),
            "preferResolution".into(),
            SettingValue::I32(3072),
        ));
        app.apply_preference();
        assert!(app
            .banner
            .as_deref()
            .is_some_and(|message| message.contains("read-only")));
        let output = std::fs::read_to_string(&path).unwrap();
        assert_eq!(output, original);
        assert_eq!(
            BackupStore::new(temp.path()).entries(&path).unwrap().len(),
            0
        );
    }
    const TDP: &str = "com.steampowered.SteamOSManager1.TdpLimit1.TdpLimit";
    const CHARGE: &str = "com.steampowered.SteamOSManager1.BatteryChargeLimit1.MaxChargeLevel";

    fn fixtures() -> PathBuf {
        PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures"))
    }
    fn new_app(
        ctx: &egui::Context,
        backend: Box<dyn SettingsBackend>,
        schema: Schema,
        dir: &std::path::Path,
    ) -> AppUi {
        let mut app = AppUi::new(
            ctx,
            backend,
            schema,
            dir.join("config.toml"),
            AppConfig::default(),
            Language::En,
            ThemeMode::Dark,
        );
        app.data.data_dir = Some(dir.to_path_buf());
        app
    }
    fn fixture_system() -> Box<fu_mock::MockSystem> {
        Box::new(fu_mock::MockSystem::from_fixture(&fixtures()).unwrap())
    }
    fn wait_idle(app: &mut AppUi) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            app.poll_worker();
            if !app.system_busy() {
                break;
            }
            assert!(Instant::now() < deadline, "system worker did not finish");
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    fn reload(app: &mut AppUi) {
        app.send_system(SystemCmd::ReadAll);
        wait_idle(app);
    }
    fn capability(app: &AppUi, id: &str) -> Option<CapValue> {
        app.capability_values.get(id).cloned()
    }
    fn frame(ctx: &egui::Context, app: &mut AppUi) -> Duration {
        let start = Instant::now();
        let _ = ctx.run(egui::RawInput::default(), |ctx| app.show(ctx));
        start.elapsed()
    }
    fn live_settings(values: &[(SettingKey, SettingValue)]) -> fu_mock::MockSettings {
        let mut settings = fu_mock::MockSettings {
            kind: BackendKind::Live,
            ..fu_mock::MockSettings::default()
        };
        settings.values.extend(values.iter().cloned());
        settings
    }
    fn curated_schema() -> Schema {
        let user = fu_core::schema::parse_tolerant(
            r#"{"steamvr":{"analogGain":1.0,"motionSmoothing":false},"driver_custom":{"level":1}}"#,
        )
        .unwrap();
        Schema::scan(std::path::Path::new("missing-runtime"), Some(&user)).unwrap()
    }

    #[test]
    fn capability_write_obeys_reported_bounds() {
        let temp = tempfile::tempdir().unwrap();
        let ctx = egui::Context::default();
        let mut app = new_app(
            &ctx,
            Box::new(fu_mock::MockSettings::default()),
            Schema::default(),
            temp.path(),
        );
        app.attach_system(fixture_system());
        wait_idle(&mut app);
        assert_eq!(capability(&app, TDP), Some(CapValue::Integer(12)));
        app.open_capability_editor(CapabilityId(TDP.into()));
        wait_idle(&mut app);
        let loaded = app
            .capability_editor
            .as_ref()
            .and_then(|editor| editor.loaded.clone())
            .unwrap();
        assert_eq!(loaded.constraints.hard, Some((3, 15)));
        app.capability_edit_value = "20".into();
        assert!(app.prepare_capability_change().is_err());
        app.capability_edit_value = "14".into();
        assert!(app.prepare_capability_change().is_ok());
        app.pending_capability = Some((
            CapabilityId(TDP.into()),
            CapValue::Integer(12),
            CapValue::Integer(20),
        ));
        app.apply_capability();
        wait_idle(&mut app);
        assert!(app.banner.take().is_some());
        reload(&mut app);
        assert_eq!(capability(&app, TDP), Some(CapValue::Integer(12)));
        app.pending_capability = Some((
            CapabilityId(TDP.into()),
            CapValue::Integer(12),
            CapValue::Integer(14),
        ));
        app.apply_capability();
        wait_idle(&mut app);
        assert_eq!(app.banner, None);
        reload(&mut app);
        assert_eq!(capability(&app, TDP), Some(CapValue::Integer(14)));
        assert_eq!(ChangeJournal::new(temp.path()).read().unwrap().len(), 1);
        assert!(matches!(
            app.session_changes.as_slice(),
            [SessionChange::Capability(_)]
        ));
    }

    #[test]
    fn undo_reverts_capability_and_setting_changes_together() {
        let temp = tempfile::tempdir().unwrap();
        let ctx = egui::Context::default();
        let gain = SettingKey::new("steamvr", "analogGain");
        let mut app = new_app(
            &ctx,
            Box::new(live_settings(&[(gain.clone(), SettingValue::F32(1.2))])),
            curated_schema(),
            temp.path(),
        );
        app.attach_system(fixture_system());
        wait_idle(&mut app);
        app.pending_capability = Some((
            CapabilityId(TDP.into()),
            CapValue::Integer(12),
            CapValue::Integer(14),
        ));
        app.apply_capability();
        wait_idle(&mut app);
        app.session_changes
            .push(SessionChange::Setting(PendingChange {
                key: gain.clone(),
                old: Some(SettingValue::F32(1.0)),
                new: SettingValue::F32(1.2),
                deadline: None,
            }));
        app.undo_session_changes(2);
        wait_idle(&mut app);
        assert_eq!(app.banner, None);
        assert!(app.session_changes.is_empty());
        assert_eq!(
            app.backend.get(&gain, ValueType::F32).unwrap(),
            Some(SettingValue::F32(1.0))
        );
        reload(&mut app);
        assert_eq!(capability(&app, TDP), Some(CapValue::Integer(12)));

        app.session_changes
            .push(SessionChange::Capability(HardwareChange {
                id: CapabilityId(TDP.into()),
                old: CapValue::Integer(10),
                new: CapValue::Integer(13),
            }));
        app.undo_session_changes(1);
        wait_idle(&mut app);
        assert!(app
            .banner
            .take()
            .is_some_and(|message| message.contains("changed outside")));
        assert_eq!(app.session_changes.len(), 1);
        reload(&mut app);
        assert_eq!(capability(&app, TDP), Some(CapValue::Integer(12)));
    }

    #[test]
    fn mixed_preset_applies_hardware_then_steamvr_and_reverts_through_safety_gate() {
        let temp = tempfile::tempdir().unwrap();
        let ctx = egui::Context::default();
        let gain = SettingKey::new("steamvr", "analogGain");
        let mut app = new_app(
            &ctx,
            Box::new(live_settings(&[(gain.clone(), SettingValue::F32(1.0))])),
            curated_schema(),
            temp.path(),
        );
        app.attach_system(fixture_system());
        wait_idle(&mut app);
        let preset = Preset {
            name: "mixed".into(),
            entries: vec![
                PresetEntry {
                    target: PresetTarget::SteamOSManager(TDP.into()),
                    key: SettingKey::new("steamos-manager", TDP),
                    value: SettingValue::I32(14),
                },
                PresetEntry {
                    target: PresetTarget::SteamOSManager(CHARGE.into()),
                    key: SettingKey::new("steamos-manager", CHARGE),
                    value: SettingValue::I32(90),
                },
                PresetEntry {
                    target: PresetTarget::SteamVR,
                    key: gain.clone(),
                    value: SettingValue::F32(1.2),
                },
            ],
        };
        app.apply_preset(preset.clone());
        wait_idle(&mut app);
        assert_eq!(app.banner, None);
        assert!(app.active_preset.is_some());
        assert_eq!(capability(&app, TDP), Some(CapValue::Integer(14)));
        assert_eq!(
            app.backend.get(&gain, ValueType::F32).unwrap(),
            Some(SettingValue::F32(1.2))
        );
        app.revert_preset();
        wait_idle(&mut app);
        assert_eq!(app.banner, None);
        reload(&mut app);
        assert_eq!(capability(&app, TDP), Some(CapValue::Integer(12)));
        assert_eq!(capability(&app, CHARGE), Some(CapValue::Integer(80)));
        assert_eq!(
            app.backend.get(&gain, ValueType::F32).unwrap(),
            Some(SettingValue::F32(1.0))
        );

        app.apply_preset(preset);
        wait_idle(&mut app);
        if let Some((_, previous, _)) = app.active_preset.as_mut() {
            for (target, _, old) in previous.iter_mut() {
                if matches!(target, PresetTarget::SteamOSManager(name) if name == CHARGE) {
                    *old = Some(SettingValue::I32(30));
                }
            }
        }
        app.revert_preset();
        wait_idle(&mut app);
        assert!(app.banner.take().is_some());
        reload(&mut app);
        assert_eq!(capability(&app, CHARGE), Some(CapValue::Integer(90)));
    }

    #[test]
    fn hardware_tab_collapses_and_rejects_values_outside_choices() {
        let temp = tempfile::tempdir().unwrap();
        let ctx = egui::Context::default();
        let mut app = new_app(
            &ctx,
            Box::new(fu_mock::MockSettings::default()),
            Schema::default(),
            temp.path(),
        );
        app.attach_system(Box::new(fu_mock::MockSystem::default()));
        wait_idle(&mut app);
        assert!(app.data.capabilities.is_empty());
        for screen in [Screen::Hardware, Screen::Presets] {
            app.screen = screen;
            frame(&ctx, &mut app);
        }
        app.data.preset_dir = Some(temp.path().join("presets"));
        app.preset_name = "empty".into();
        app.preset_selected_capabilities.insert(TDP.into());
        app.create_preset();
        assert!(app.banner.take().is_some());

        let level = "com.steampowered.SteamOSManager1.GpuPerformanceLevel1.GpuPerformanceLevel";
        let mut app = new_app(
            &ctx,
            Box::new(fu_mock::MockSettings::default()),
            Schema::default(),
            temp.path(),
        );
        app.attach_system(fixture_system());
        wait_idle(&mut app);
        app.open_capability_editor(CapabilityId(level.into()));
        wait_idle(&mut app);
        app.capability_edit_value = "turbo".into();
        assert!(app.prepare_capability_change().is_err());
        app.pending_capability = Some((
            CapabilityId(level.into()),
            CapValue::Text("sample".into()),
            CapValue::Text("turbo".into()),
        ));
        app.apply_capability();
        wait_idle(&mut app);
        assert!(app
            .banner
            .take()
            .is_some_and(|message| message.contains("device choice")));
        app.capability_edit_value = "alternate".into();
        let change = app.prepare_capability_change().unwrap();
        app.pending_capability = Some(change);
        app.apply_capability();
        wait_idle(&mut app);
        assert_eq!(app.banner, None);
        assert_eq!(
            capability(&app, level),
            Some(CapValue::Text("alternate".into()))
        );
    }

    #[test]
    fn slow_system_never_blocks_a_frame() {
        let temp = tempfile::tempdir().unwrap();
        let ctx = egui::Context::default();
        let mut app = new_app(
            &ctx,
            Box::new(fu_mock::MockSettings::default()),
            Schema::default(),
            temp.path(),
        );
        let mut system = fu_mock::MockSystem::from_fixture(&fixtures()).unwrap();
        system.delay = Duration::from_millis(500);
        app.data.capabilities = system
            .capabilities
            .iter()
            .map(|capability| (capability.id.0.clone(), String::new(), capability.writable))
            .collect();
        app.screen = Screen::Hardware;
        for _ in 0..3 {
            frame(&ctx, &mut app);
        }
        let start = Instant::now();
        app.attach_system(Box::new(system));
        app.open_capability_editor(CapabilityId(TDP.into()));
        app.pending_capability = Some((
            CapabilityId(TDP.into()),
            CapValue::Integer(12),
            CapValue::Integer(14),
        ));
        app.apply_capability();
        app.refresh_hardware();
        assert!(start.elapsed() < Duration::from_millis(16));
        assert!(app.system_busy());
        let elapsed = frame(&ctx, &mut app);
        assert!(
            elapsed < Duration::from_millis(16),
            "frame took {elapsed:?}"
        );
        assert!(app
            .capability_editor
            .as_ref()
            .is_some_and(|editor| editor.loaded.is_none()));
    }

    #[test]
    fn fallback_help_labels_type_default_and_source() {
        let temp = tempfile::tempdir().unwrap();
        let ctx = egui::Context::default();
        let schema = Schema::scan(&fixtures().join("runtime"), None).unwrap();
        let app = new_app(
            &ctx,
            Box::new(fu_mock::MockSettings::default()),
            schema,
            temp.path(),
        );
        let entry = app
            .schema
            .entries
            .iter()
            .find(|entry| entry.key == SettingKey::new("driver_cv", "sampleLevel"))
            .unwrap();
        assert!(entry.curated.is_none());
        let source = entry.source.as_ref().unwrap().display().to_string();
        let help = app.setting_help(entry);
        assert_eq!(help.title, "sampleLevel");
        assert_eq!(help.key, "driver_cv.sampleLevel");
        assert_eq!(
            help.metadata,
            vec![
                ("Type".to_owned(), "Integer".to_owned()),
                ("Default".to_owned(), "3".to_owned()),
                ("Defined in".to_owned(), source),
            ]
        );
        assert_eq!(help.note.as_deref(), Some(app.text("help_unavailable")));
        let id = "com.steampowered.SteamOSManager1.Unknown1.Value";
        let hardware = app.capability_help(id, "sample");
        assert_eq!(hardware.title, "Value");
        assert_eq!(hardware.key, "Unknown1.Value");
        assert_eq!(
            hardware.metadata,
            vec![
                ("Capability ID".to_owned(), id.to_owned()),
                (
                    "Interface".to_owned(),
                    "com.steampowered.SteamOSManager1.Unknown1".to_owned()
                ),
                ("Current value".to_owned(), "sample".to_owned()),
            ]
        );
        assert_eq!(hardware.note.as_deref(), Some(app.text("help_unavailable")));
    }

    #[test]
    fn restore_and_undo_require_advanced_mode_for_uncurated_keys() {
        let temp = tempfile::tempdir().unwrap();
        let ctx = egui::Context::default();
        let path = temp.path().join("steamvr.vrsettings");
        std::fs::write(&path, r#"{"driver_custom":{"level":1}}"#).unwrap();
        let store = BackupStore::new(temp.path());
        let backup = store.create(&path, "original").unwrap();
        std::fs::write(&path, r#"{"driver_custom":{"level":5}}"#).unwrap();
        let level = SettingKey::new("driver_custom", "level");
        let mut app = new_app(
            &ctx,
            Box::new(live_settings(&[(level.clone(), SettingValue::I32(5))])),
            curated_schema(),
            temp.path(),
        );
        app.data.settings_path = Some(path.clone());
        app.restore_backup(&backup);
        assert!(app.banner.take().is_some());
        assert_eq!(
            app.backend.get(&level, ValueType::I32).unwrap(),
            Some(SettingValue::I32(5))
        );
        assert!(store
            .entries(&path)
            .unwrap()
            .iter()
            .all(|entry| entry.reason != "pre-restore"));

        app.session_changes
            .push(SessionChange::Setting(PendingChange {
                key: level.clone(),
                old: Some(SettingValue::I32(2)),
                new: SettingValue::I32(5),
                deadline: None,
            }));
        app.undo_session_changes(1);
        assert!(app.banner.take().is_some());
        assert_eq!(app.session_changes.len(), 1);
        assert_eq!(
            app.backend.get(&level, ValueType::I32).unwrap(),
            Some(SettingValue::I32(5))
        );

        app.flags.advanced_mode.0 = true;
        app.restore_backup(&backup);
        assert_eq!(app.banner, None);
        assert_eq!(
            app.backend.get(&level, ValueType::I32).unwrap(),
            Some(SettingValue::I32(1))
        );
        assert!(store
            .entries(&path)
            .unwrap()
            .iter()
            .any(|entry| entry.reason == "pre-restore"));
    }

    #[test]
    fn file_backend_risky_change_is_confirmed_before_write_without_countdown() {
        let temp = tempfile::tempdir().unwrap();
        let ctx = egui::Context::default();
        let path = temp.path().join("steamvr.vrsettings");
        let original = "{\n  \"steamvr\": {\n    \"analogGain\": 1.0\n  }\n}\n";
        std::fs::write(&path, original).unwrap();
        let backend = FileSettings::open(path.clone(), temp.path()).unwrap();
        let mut app = new_app(&ctx, Box::new(backend), curated_schema(), temp.path());
        let gain = SettingKey::new("steamvr", "analogGain");
        app.begin_setting_edit(&gain, SettingValue::F32(1.2));
        assert!(app
            .pending
            .as_ref()
            .is_some_and(|pending| pending.deadline.is_none()));
        frame(&ctx, &mut app);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        app.apply_pending();
        assert!(app.pending.is_none());
        assert!(std::fs::read_to_string(&path)
            .unwrap()
            .contains("\"analogGain\": 1.2"));
    }

    #[test]
    fn language_and_theme_switches_update_state_and_persist() {
        let temp = tempfile::tempdir().unwrap();
        let ctx = egui::Context::default();
        let mut app = new_app(
            &ctx,
            Box::new(fu_mock::MockSettings::default()),
            Schema::default(),
            temp.path(),
        );
        app.switch_language(Language::Ja);
        app.switch_theme(&ctx, ThemeMode::Light);
        assert_eq!(app.language, Language::Ja);
        assert_eq!(app.theme, ThemeMode::Light);
        let saved = AppConfig::load(&temp.path().join("config.toml"));
        assert_eq!(saved.ui.lang, Some(Language::Ja));
        assert_eq!(saved.ui.theme, Some(fu_core::i18n::ThemeChoice::Light));
    }
    /// オーバーレイと同じ大きさの画面で 1 フレーム描画する。
    fn overlay_frame(ctx: &egui::Context, app: &mut AppUi, time: f64, events: Vec<egui::Event>) {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1600.0, 1000.0),
            )),
            time: Some(time),
            events,
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| app.show(ctx));
    }
    fn press(pos: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::default(),
        }
    }
    /// ポインターを動かしてから 1 回だけ押して離す。
    fn single_click(ctx: &egui::Context, app: &mut AppUi, time: &mut f64, pos: egui::Pos2) {
        for events in [
            vec![egui::Event::PointerMoved(pos)],
            vec![press(pos, true)],
            vec![press(pos, false)],
        ] {
            overlay_frame(ctx, app, *time, events);
            *time += 0.05;
        }
    }
    /// ナビゲーションの項目の中央。ブランド表示（84）と余白（12）の下に、高さ 64 の項目が並ぶ。
    fn nav_center(screen: Screen) -> egui::Pos2 {
        let index = Screen::ALL.iter().position(|item| *item == screen).unwrap();
        egui::pos2(124.0, 84.0 + 12.0 + 64.0 * index as f32 + 32.0)
    }
    fn setting_detail(ctx: &egui::Context, key: &str) -> Option<egui::Response> {
        ctx.read_response(Id::new(("setting-row", "steamvr", key)).with("detail"))
    }
    fn home_schema() -> Schema {
        let user = fu_core::schema::parse_tolerant(
            r#"{"steamvr":{"analogGain":1.0,"supersampleScale":1.0,"supersampleManualOverride":false,"preferredRefreshRate":90.0,"motionSmoothing":false,"enableHomeApp":true}}"#,
        )
        .unwrap();
        Schema::scan(std::path::Path::new("missing-runtime"), Some(&user)).unwrap()
    }
    #[test]
    fn home_is_default_and_shares_rows_and_state_with_steamvr_tab() {
        let temp = tempfile::tempdir().unwrap();
        let ctx = egui::Context::default();
        let gain = SettingKey::new("steamvr", "analogGain");
        let mut settings = fu_mock::MockSettings::default();
        settings
            .values
            .extend([(gain.clone(), SettingValue::F32(1.0))]);
        let mut app = new_app(&ctx, Box::new(settings), home_schema(), temp.path());
        assert_eq!(app.screen, Screen::Home);
        assert_eq!(Screen::ALL.len(), 9);
        assert_eq!(Screen::ALL[0], Screen::Home);
        let mut time = 0.0;
        for _ in 0..2 {
            overlay_frame(&ctx, &mut app, time, Vec::new());
            time += 0.05;
        }
        for key in [
            "analogGain",
            "supersampleScale",
            "supersampleManualOverride",
            "preferredRefreshRate",
            "motionSmoothing",
        ] {
            assert!(setting_detail(&ctx, key).is_some(), "{key} is not on Home");
        }
        // トップページに選んでいない項目は並べない。
        assert!(setting_detail(&ctx, "enableHomeApp").is_none());
        // 端末機能が報告されていなければ、端末パフォーマンスの区分は出さない。
        assert!(app.data.capabilities.is_empty());

        // 1 回のクリックで編集ダイアログが開く。
        let home_rect = setting_detail(&ctx, "analogGain").unwrap().rect;
        let edit = egui::pos2(
            home_rect.right() + 4.0 + widgets::EDIT_W / 2.0,
            home_rect.center().y,
        );
        single_click(&ctx, &mut app, &mut time, edit);
        assert_eq!(app.selected.as_ref(), Some(&gain));
        assert_eq!(app.edit_value, "1");

        // 書き込みは SteamVR 設定の画面と同じ安全確認と状態を通る。
        app.selected = None;
        app.begin_setting_edit(&gain, SettingValue::F32(1.2));
        assert!(app.pending.is_some());
        app.apply_pending();
        assert_eq!(app.banner, None);
        assert_eq!(app.values.get(&gain), Some(&Some(SettingValue::F32(1.2))));
        assert_eq!(
            app.backend.get(&gain, ValueType::F32).unwrap(),
            Some(SettingValue::F32(1.2))
        );

        // ナビゲーションも 1 回のクリックで切り替わり、同じ行が SteamVR 設定の画面にも並ぶ。
        single_click(&ctx, &mut app, &mut time, nav_center(Screen::SteamVr));
        assert_eq!(app.screen, Screen::SteamVr);
        for _ in 0..2 {
            overlay_frame(&ctx, &mut app, time, Vec::new());
            time += 0.05;
        }
        let steamvr_rect = setting_detail(&ctx, "analogGain").unwrap().rect;
        assert_ne!(steamvr_rect, home_rect);
        assert!(setting_detail(&ctx, "enableHomeApp").is_some());
        assert_eq!(app.values.get(&gain), Some(&Some(SettingValue::F32(1.2))));

        // トップページへ 1 回のクリックで戻る。
        single_click(&ctx, &mut app, &mut time, nav_center(Screen::Home));
        assert_eq!(app.screen, Screen::Home);
    }

    #[test]
    fn home_lists_reported_performance_capabilities() {
        let temp = tempfile::tempdir().unwrap();
        let ctx = egui::Context::default();
        let mut app = new_app(
            &ctx,
            Box::new(fu_mock::MockSettings::default()),
            home_schema(),
            temp.path(),
        );
        app.attach_system(fixture_system());
        wait_idle(&mut app);
        let mut time = 0.0;
        for _ in 0..2 {
            overlay_frame(&ctx, &mut app, time, Vec::new());
            time += 0.05;
        }
        for id in HOME_PERFORMANCE_IDS {
            let reported = app.data.capabilities.iter().any(|row| row.0 == id);
            let shown = ctx
                .read_response(Id::new(("capability-row", id)).with("detail"))
                .is_some();
            assert_eq!(shown, reported, "{id}");
        }
        assert!(app
            .data
            .capabilities
            .iter()
            .any(|row| HOME_PERFORMANCE_IDS.contains(&row.0.as_str())));
        // 報告されていても、トップページに選んでいない端末機能は並べない。
        assert!(ctx
            .read_response(Id::new(("capability-row", TDP)).with("detail"))
            .is_none());
    }

    #[test]
    fn row_hover_moves_between_rows_and_actions_click_first_time() {
        let temp = tempfile::tempdir().unwrap();
        let ctx = egui::Context::default();
        let mut app = new_app(
            &ctx,
            Box::new(fu_mock::MockSettings::default()),
            home_schema(),
            temp.path(),
        );
        app.screen = Screen::SteamVr;
        let mut time = 0.0;
        for _ in 0..2 {
            overlay_frame(&ctx, &mut app, time, Vec::new());
            time += 0.05;
        }
        let first = setting_detail(&ctx, "analogGain").unwrap().rect;
        let second = setting_detail(&ctx, "supersampleScale").unwrap().rect;
        let hover_at = |ctx: &egui::Context, app: &mut AppUi, time: &mut f64, pos: egui::Pos2| {
            overlay_frame(ctx, app, *time, vec![egui::Event::PointerMoved(pos)]);
            // 時刻を進め、ホバー詳細の待ち時間を過ぎてから判定する。
            for _ in 0..3 {
                *time += 0.1;
                overlay_frame(ctx, app, *time, Vec::new());
            }
        };
        hover_at(&ctx, &mut app, &mut time, first.center());
        let response = setting_detail(&ctx, "analogGain").unwrap();
        assert!(response.hovered());
        assert_eq!(
            app.active_help_card().map(|(id, _)| id),
            Some(Id::new(("setting-row", "steamvr", "analogGain")))
        );
        hover_at(&ctx, &mut app, &mut time, second.center());
        let previous = setting_detail(&ctx, "analogGain").unwrap();
        let current = setting_detail(&ctx, "supersampleScale").unwrap();
        assert!(!previous.hovered());
        assert_ne!(
            app.active_help_card().map(|(id, _)| id),
            Some(Id::new(("setting-row", "steamvr", "analogGain")))
        );
        assert!(current.hovered());
        assert_eq!(
            app.active_help_card().map(|(id, _)| id),
            Some(Id::new(("setting-row", "steamvr", "supersampleScale")))
        );

        // 行のホバー判定は操作の列に重ならず、初期値ボタンは 1 回のクリックで反応する。
        let reset = egui::pos2(
            second.right() + 4.0 + widgets::ACTION_W - widgets::RESET_W / 2.0,
            second.center().y,
        );
        assert!(!second.contains(reset));
        // ボタンの上では行のホバー詳細ではなく、ボタンのホバーになる。
        hover_at(&ctx, &mut app, &mut time, reset);
        let row = setting_detail(&ctx, "supersampleScale").unwrap();
        assert!(!row.hovered());
        assert_eq!(
            app.active_help_card().map(|(id, _)| id),
            Some(Id::new(("setting-row", "steamvr", "supersampleScale")))
        );
        single_click(&ctx, &mut app, &mut time, reset);
        assert_eq!(
            app.pending_reset,
            Some(SettingKey::new("steamvr", "supersampleScale"))
        );
    }

    #[test]
    fn open_help_card_does_not_block_other_buttons() {
        let temp = tempfile::tempdir().unwrap();
        let ctx = egui::Context::default();
        let mut app = new_app(
            &ctx,
            Box::new(fu_mock::MockSettings::default()),
            home_schema(),
            temp.path(),
        );
        app.screen = Screen::SteamVr;
        let mut time = 0.0;
        for _ in 0..2 {
            overlay_frame(&ctx, &mut app, time, Vec::new());
            time += 0.05;
        }
        let first = setting_detail(&ctx, "analogGain").unwrap().rect;
        let second = setting_detail(&ctx, "supersampleScale").unwrap().rect;
        overlay_frame(
            &ctx,
            &mut app,
            time,
            vec![egui::Event::PointerMoved(first.center())],
        );
        time += 0.1;
        overlay_frame(&ctx, &mut app, time, Vec::new());
        assert!(app.active_help_card().is_some());
        let edit = egui::pos2(
            second.right() + 4.0 + widgets::EDIT_W / 2.0,
            second.center().y,
        );
        single_click(&ctx, &mut app, &mut time, edit);
        assert_eq!(
            app.selected,
            Some(SettingKey::new("steamvr", "supersampleScale"))
        );

        app.selected = None;
        overlay_frame(
            &ctx,
            &mut app,
            time,
            vec![egui::Event::PointerMoved(first.center())],
        );
        for _ in 0..3 {
            time += 0.1;
            overlay_frame(&ctx, &mut app, time, Vec::new());
        }
        let card = app.active_help_card().unwrap().1;
        let button_min = egui::pos2(card.left() + 24.0, card.top() + 24.0);
        let button_center = button_min + egui::vec2(45.0, 20.0);
        assert!(card.contains(button_center));
        let mut clicked = false;
        let mut button_frame = |events: Vec<egui::Event>, time: f64| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1600.0, 1000.0),
                )),
                time: Some(time),
                events,
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                app.show(ctx);
                egui::Area::new(Id::new("under-help-card"))
                    .order(egui::Order::Foreground)
                    .fixed_pos(button_min)
                    .show(ctx, |ui| {
                        clicked |= ui
                            .add_sized([90.0, 40.0], egui::Button::new("test"))
                            .clicked();
                    });
            });
        };
        time += 0.05;
        button_frame(Vec::new(), time);
        time += 0.05;
        button_frame(vec![egui::Event::PointerMoved(button_center)], time);
        time += 0.05;
        button_frame(vec![press(button_center, true)], time);
        time += 0.05;
        button_frame(vec![press(button_center, false)], time);
        assert!(clicked);
    }

    #[test]
    fn forty_point_pointer_drift_still_clicks() {
        let temp = tempfile::tempdir().unwrap();
        let ctx = egui::Context::default();
        let mut app = new_app(
            &ctx,
            Box::new(fu_mock::MockSettings::default()),
            home_schema(),
            temp.path(),
        );
        let mut time = 0.0;
        overlay_frame(&ctx, &mut app, time, Vec::new());
        let start = nav_center(Screen::SteamVr);
        let end = start + egui::vec2(40.0, 0.0);
        for events in [
            vec![egui::Event::PointerMoved(start)],
            vec![press(start, true)],
            vec![egui::Event::PointerMoved(end)],
            vec![press(end, false)],
        ] {
            time += 0.05;
            overlay_frame(&ctx, &mut app, time, events);
        }
        assert_eq!(app.screen, Screen::SteamVr);
    }

    #[test]
    fn theme_switch_keeps_vr_style_in_both_modes() {
        let temp = tempfile::tempdir().unwrap();
        let ctx = egui::Context::default();
        let mut app = new_app(
            &ctx,
            Box::new(fu_mock::MockSettings::default()),
            Schema::default(),
            temp.path(),
        );
        for mode in [ThemeMode::Dark, ThemeMode::Light, ThemeMode::Dark] {
            app.switch_theme(&ctx, mode);
            let style = ctx.style();
            assert!(!style.spacing.scroll.floating);
            assert!(style.spacing.scroll.bar_width >= 16.0);
            ctx.options(|options| {
                assert_eq!(options.input_options.max_click_dist, theme::CLICK_SLOP)
            });
        }
    }

    #[test]
    fn capability_choice_accepts_single_click_with_jitter() {
        let temp = tempfile::tempdir().unwrap();
        let ctx = egui::Context::default();
        let mut app = new_app(
            &ctx,
            Box::new(fu_mock::MockSettings::default()),
            Schema::default(),
            temp.path(),
        );
        let level = "com.steampowered.SteamOSManager1.GpuPerformanceLevel1.GpuPerformanceLevel";
        app.attach_system(fixture_system());
        wait_idle(&mut app);
        app.open_capability_editor(CapabilityId(level.into()));
        wait_idle(&mut app);
        let mut time = 0.0;
        for _ in 0..8 {
            overlay_frame(&ctx, &mut app, time, Vec::new());
            time += 0.05;
        }
        let rect = ctx
            .data(|data| data.get_temp::<egui::Rect>(Id::new(("choice-rect", "alternate"))))
            .unwrap();
        let start = egui::pos2(rect.left() + 40.0, rect.center().y);
        let end = start + egui::vec2(30.0, 0.0);
        for events in [
            vec![egui::Event::PointerMoved(start)],
            vec![press(start, true)],
            vec![egui::Event::PointerMoved(end)],
            vec![press(end, false)],
        ] {
            overlay_frame(&ctx, &mut app, time, events);
            time += 0.05;
        }
        assert_eq!(app.capability_edit_value, "alternate");
    }

    #[test]
    fn palette_contrast() {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let palette = ThemePalette::for_mode(mode);
            let ctx = egui::Context::default();
            palette.apply(&ctx, mode);
            theme::install_style(&ctx);
            let style = ctx.style();
            let visuals = &style.visuals;
            // スクロールバーのつまみと溝は、どの状態でも 3:1 以上の差で見分けられる。
            let scroll = style.spacing.scroll;
            assert!(!scroll.floating);
            assert!(scroll.bar_width >= 16.0);
            ctx.options(|options| {
                assert_eq!(options.input_options.max_click_dist, theme::CLICK_SLOP);
                assert_eq!(
                    options.input_options.max_click_duration,
                    theme::CLICK_MAX_SECONDS
                );
            });
            for (name, state) in [
                ("inactive", &visuals.widgets.inactive),
                ("hovered", &visuals.widgets.hovered),
                ("active", &visuals.widgets.active),
            ] {
                let handle = if scroll.foreground_color {
                    state.fg_stroke.color
                } else {
                    state.bg_fill
                };
                assert!(
                    contrast_ratio(handle, visuals.extreme_bg_color) >= 3.0,
                    "{mode:?} {name} scrollbar {handle:?} on {:?}",
                    visuals.extreme_bg_color
                );
                assert!(
                    contrast_ratio(state.fg_stroke.color, state.weak_bg_fill) >= 4.5,
                    "{mode:?} {name} text on button fill"
                );
            }
            assert!(contrast_ratio(palette.body, visuals.extreme_bg_color) >= 4.5);
            assert!(contrast_ratio(palette.body, palette.background) >= 4.5);
            assert!(contrast_ratio(palette.accent_text, palette.accent) >= 4.5);
            assert!(contrast_ratio(palette.accent_text, palette.destructive) >= 4.5);
            for foreground in [
                palette.body,
                palette.muted,
                palette.crimson_tint,
                palette.error,
                palette.warning,
            ] {
                for background in [
                    palette.background,
                    palette.panel,
                    palette.hover,
                    palette.elevated,
                ] {
                    assert!(
                        contrast_ratio(foreground, background) >= 4.5,
                        "{mode:?} {foreground:?} on {background:?}"
                    );
                }
            }
            for background in [
                palette.background,
                palette.panel,
                palette.hover,
                palette.elevated,
            ] {
                assert!(
                    contrast_ratio(palette.border_strong, background) >= 3.0,
                    "{mode:?} border on {background:?}"
                );
            }
            for (foreground, background) in [
                (
                    visuals.widgets.noninteractive.fg_stroke.color,
                    visuals.widgets.noninteractive.bg_fill,
                ),
                (
                    visuals.widgets.inactive.fg_stroke.color,
                    visuals.widgets.inactive.bg_fill,
                ),
                (
                    visuals.widgets.hovered.fg_stroke.color,
                    visuals.widgets.hovered.bg_fill,
                ),
                (
                    visuals.widgets.active.fg_stroke.color,
                    visuals.widgets.active.bg_fill,
                ),
                (
                    visuals.widgets.open.fg_stroke.color,
                    visuals.widgets.open.bg_fill,
                ),
                (visuals.selection.stroke.color, visuals.selection.bg_fill),
            ] {
                assert!(
                    contrast_ratio(foreground, background) >= 4.5,
                    "{mode:?} {foreground:?} on {background:?}"
                );
            }
            for color in [
                palette.crimson_tint,
                palette.warning,
                palette.error,
                palette.destructive,
                palette.accent,
            ] {
                assert!(
                    contrast_ratio(color, palette.background) >= 3.0,
                    "{mode:?} {color:?}"
                );
            }
        }
    }
}
