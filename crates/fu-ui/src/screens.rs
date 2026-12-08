//! ナビゲーション、ヘッダー、各画面の本体を描く。

use crate::{
    capability_short_id, capability_title, setting_input_text,
    theme::{self, ThemeMode, ThemePalette, HIT, RADIUS},
    widgets::{self, Btn, Tone, EDIT_W, RESET_W},
    AppUi, Screen, HOME_PERFORMANCE_IDS, HOME_VISUAL_KEYS,
};
use egui::{Align, Color32, Id, Layout, Rect, Sense, Stroke, StrokeKind, Ui};
use fu_core::{
    i18n::Language,
    preset::Preset,
    settings::{ApplyKind, SettingKey},
    traits::{BackendKind, CapabilityId},
};
use std::time::{Duration, Instant};

/// 左のナビゲーションの幅。
pub(crate) const RAIL_W: f32 = 248.0;
/// ヘッダーの高さ。
pub(crate) const HEADER_H: f32 = 72.0;
/// ヘッダーの右端の余白。
pub(crate) const HEADER_PAD_RIGHT: f32 = 16.0;
/// 終了ボタンの大きさ。
pub(crate) const EXIT_SIZE: [f32; 2] = [120.0, 64.0];
const CONTENT_PAD_LEFT: i8 = 24;
const CONTENT_PAD_RIGHT: i8 = 12;
const BRAND_H: f32 = 84.0;
const NAV_H: f32 = 64.0;
/// ナビゲーション下部の状態表示のうち、常に出る部分（余白、書き込み先、区切り線）の高さ。
const STATUS_FOOTER_H: f32 = 20.0 + 52.0 + 8.0 + 1.0;
/// 高度なモードや安全解除を示す行 1 つ分の高さ。
const STATUS_FLAG_H: f32 = 32.0;

impl AppUi {
    pub(crate) fn palette(&self) -> ThemePalette {
        ThemePalette::for_mode(self.theme)
    }

    /// 現在の画面と確認ダイアログを描画する。
    pub fn show(&mut self, ctx: &egui::Context) {
        self.pending_hover_card = None;
        self.active_hover_card = None;
        self.poll_worker();
        // 別スレッドの結果を受け取るために定期的に描き直す。端末機能の処理中は短い間隔で確かめ、
        // それ以外は動作情報の更新間隔に合わせる。保持の確認の残り時間は各ダイアログが短い間隔を求める。
        ctx.request_repaint_after(if self.system_busy() {
            Duration::from_millis(100)
        } else {
            Duration::from_millis(500)
        });
        if self
            .pending
            .as_ref()
            .and_then(|p| p.deadline)
            .is_some_and(|deadline| Instant::now() >= deadline)
        {
            self.revert_pending();
        }
        self.show_rail(ctx);
        self.show_header(ctx);
        self.show_content(ctx);
        self.flush_help_card(ctx);
        self.show_modals(ctx);
    }

    fn show_rail(&mut self, ctx: &egui::Context) {
        let p = self.palette();
        egui::SidePanel::left("navigation")
            .exact_width(RAIL_W)
            .resizable(false)
            .frame(egui::Frame::new().fill(p.panel))
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                brand(ui, &p, self.text("title"));
                ui.add_space(12.0);
                // 下部の状態表示の高さを先に除き、残りに画面の一覧を置く。入りきらないときはスクロールする。
                let flags = [self.flags.safety_unlock.0, self.flags.advanced_mode.0]
                    .into_iter()
                    .filter(|flag| *flag)
                    .count();
                let footer = STATUS_FOOTER_H + STATUS_FLAG_H * flags as f32;
                let list_height = (ui.available_height() - footer).max(NAV_H);
                egui::ScrollArea::vertical()
                    .id_salt("navigation-items")
                    .max_height(list_height)
                    .auto_shrink([false, false])
                    // ポインターの揺れでドラッグと判定され、クリックを取りこぼさないようにする。
                    .drag_to_scroll(false)
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                        for screen in Screen::ALL {
                            let label = self.text(screen.key()).to_owned();
                            if nav_item(ui, &p, &label, self.screen == screen).clicked() {
                                self.screen = screen;
                            }
                        }
                    });
                ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                    ui.add_space(20.0);
                    if self.flags.safety_unlock.0 {
                        status_line(ui, &p, p.warning, self.text("unlock"), None);
                    }
                    if self.flags.advanced_mode.0 {
                        status_line(ui, &p, p.warning, self.text("advanced"), None);
                    }
                    let (dot, name) = match self.backend.kind() {
                        BackendKind::Live => (p.accent, "Live"),
                        BackendKind::File => (p.muted, "File"),
                        BackendKind::Mock => (p.warning, "Mock"),
                    };
                    status_line(ui, &p, dot, name, Some(self.text("write_path")));
                    ui.add_space(8.0);
                    let width = ui.available_width();
                    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 1.0), Sense::hover());
                    ui.painter().hline(
                        rect.x_range(),
                        rect.center().y,
                        Stroke::new(1.0_f32, p.border),
                    );
                });
            });
    }

    fn show_header(&mut self, ctx: &egui::Context) {
        let p = self.palette();
        egui::TopBottomPanel::top("header")
            .resizable(false)
            .frame(
                egui::Frame::new()
                    .fill(p.background)
                    .inner_margin(egui::Margin {
                        left: CONTENT_PAD_LEFT,
                        right: HEADER_PAD_RIGHT as i8,
                        top: ((HEADER_H - HIT) / 2.0) as i8,
                        bottom: ((HEADER_H - HIT) / 2.0) as i8,
                    }),
            )
            .show(ctx, |ui| {
                let width = ui.available_width();
                ui.allocate_ui_with_layout(
                    egui::vec2(width, HIT),
                    Layout::right_to_left(Align::Center),
                    |ui| {
                        // コントローラーで押しやすいよう 64 px の高さを確保し、ナビゲーションから離して右上に置く。
                        if Btn::new(self.text("exit"))
                            .size(EXIT_SIZE[0], EXIT_SIZE[1])
                            .tone(Tone::Destructive)
                            .show(ui, &p)
                            .clicked()
                        {
                            self.request_exit();
                        }
                        ui.add_space(12.0);
                        let language = match self.language {
                            Language::Ja => 0,
                            Language::En => 1,
                        };
                        if let Some(index) =
                            widgets::segmented(ui, &p, "language", &["JA", "EN"], language, 64.0)
                        {
                            self.switch_language(if index == 0 {
                                Language::Ja
                            } else {
                                Language::En
                            });
                        }
                        let theme = match self.theme {
                            ThemeMode::Dark => 0,
                            ThemeMode::Light => 1,
                        };
                        if let Some(index) =
                            widgets::segmented(ui, &p, "theme", &["Dark", "Light"], theme, 88.0)
                        {
                            self.switch_theme(
                                ui.ctx(),
                                if index == 0 {
                                    ThemeMode::Dark
                                } else {
                                    ThemeMode::Light
                                },
                            );
                        }
                        ui.add_space(16.0);
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            let heading = self.text(self.screen.key()).to_owned();
                            let galley = widgets::elided(
                                ui,
                                &heading,
                                theme::heading(),
                                p.body,
                                ui.available_width(),
                            );
                            let (rect, _) = ui.allocate_exact_size(galley.size(), Sense::hover());
                            ui.painter().galley(rect.min, galley, p.body);
                        });
                    },
                );
                if let Some(banner) = self.banner.clone() {
                    ui.add_space(4.0);
                    let mut dismiss = false;
                    ui.horizontal(|ui| {
                        let width = (ui.available_width() - 152.0).max(200.0);
                        ui.allocate_ui(egui::vec2(width, 0.0), |ui| {
                            widgets::notice(ui, &p, p.error, &banner, theme::body());
                        });
                        dismiss = Btn::new(self.text("dismiss"))
                            .size(140.0, HIT)
                            .show(ui, &p)
                            .clicked();
                    });
                    if dismiss {
                        self.banner = None;
                    }
                    ui.add_space(4.0);
                }
            });
    }

    fn show_content(&mut self, ctx: &egui::Context) {
        let p = self.palette();
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(p.background)
                    .inner_margin(egui::Margin {
                        left: CONTENT_PAD_LEFT,
                        right: CONTENT_PAD_RIGHT,
                        top: 16,
                        bottom: 0,
                    }),
            )
            .show(ctx, |ui| {
                let missing: Vec<String> = self
                    .missing_paths
                    .iter()
                    .chain(&self.data.missing_paths)
                    .cloned()
                    .collect();
                if !missing.is_empty() {
                    widgets::notice(ui, &p, p.warning, &missing.join("\n"), theme::mono_small());
                    ui.add_space(4.0);
                }
                match self.screen {
                    Screen::Home => self.home_screen(ui, &p),
                    Screen::SteamVr => self.settings_screen(ui, &p, false),
                    Screen::Preferences => self.settings_screen(ui, &p, true),
                    Screen::Hardware => self.hardware_screen(ui, &p),
                    Screen::Telemetry => self.telemetry_screen(ui, &p),
                    Screen::System => self.system_screen(ui, &p),
                    Screen::Presets => self.presets_screen(ui, &p),
                    Screen::Backups => self.backups_screen(ui, &p),
                    Screen::AppSettings => self.app_settings_screen(ui, &p),
                }
            });
    }

    /// よく使う設定を集めたトップページ。行の描画、ホバー詳細、編集ダイアログ、安全確認、
    /// 変更の記録は SteamVR 設定とハードウェアの画面と同じものを使う。
    fn home_screen(&mut self, ui: &mut Ui, p: &ThemePalette) {
        let visual: Vec<usize> = HOME_VISUAL_KEYS
            .iter()
            .filter_map(|key| {
                self.schema
                    .entries
                    .iter()
                    .position(|entry| entry.key.section == "steamvr" && entry.key.key == *key)
            })
            .collect();
        let performance: Vec<(String, String, bool)> = HOME_PERFORMANCE_IDS
            .iter()
            .filter_map(|id| {
                self.data
                    .capabilities
                    .iter()
                    .find(|row| row.0 == *id)
                    .cloned()
            })
            .collect();
        let mut open = None;
        egui::ScrollArea::vertical()
            .id_salt("home")
            .auto_shrink([false, false])
            .drag_to_scroll(false)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                if self.home_section_header(ui, p, "home_visual", "home_open_steamvr") {
                    open = Some(Screen::SteamVr);
                }
                widgets::hairline(ui, p);
                if visual.is_empty() {
                    ui.add_space(12.0);
                    widgets::text(ui, self.text("not_found"), theme::body(), p.muted);
                }
                for index in visual {
                    self.setting_row(ui, p, index);
                }
                if !performance.is_empty() {
                    ui.add_space(28.0);
                    if self.home_section_header(ui, p, "home_performance", "home_open_hardware") {
                        open = Some(Screen::Hardware);
                    }
                    widgets::hairline(ui, p);
                    for (name, value, writable) in &performance {
                        self.capability_row(ui, p, name, value, *writable);
                    }
                }
                ui.add_space(24.0);
            });
        if let Some(screen) = open {
            self.screen = screen;
        }
    }

    /// トップページの区分の見出し。右端に、元の画面へ移るボタンを置く。押されたら真を返す。
    fn home_section_header(&self, ui: &mut Ui, p: &ThemePalette, title: &str, link: &str) -> bool {
        let title = self.text(title).to_owned();
        let link = self.text(link).to_owned();
        let mut clicked = false;
        let width = ui.available_width();
        ui.allocate_ui_with_layout(
            egui::vec2(width, HIT),
            Layout::right_to_left(Align::Center),
            |ui| {
                clicked = Btn::new(&link).show(ui, p).clicked();
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let galley =
                        widgets::elided(ui, &title, theme::title(), p.body, ui.available_width());
                    let (rect, _) = ui.allocate_exact_size(galley.size(), Sense::hover());
                    ui.painter().galley(rect.min, galley, p.body);
                });
            },
        );
        ui.add_space(8.0);
        clicked
    }

    /// 検索、絞り込み、定義元の選択を 1 行に並べる。
    fn settings_toolbar(&mut self, ui: &mut Ui, p: &ThemePalette) {
        let changed = self.text("changed").to_owned();
        let curated = self.text("curated").to_owned();
        let search_hint = self.text("search").to_owned();
        let all_sources = self.text("all_sources").to_owned();
        let mut sources: Vec<String> = self
            .schema
            .entries
            .iter()
            .filter_map(|entry| entry.source.as_ref())
            .map(|path| path.display().to_string())
            .collect();
        sources.sort();
        sources.dedup();
        let toggle_width = |text: &str| {
            ui.painter()
                .layout_no_wrap(text.to_owned(), theme::body(), p.body)
                .size()
                .x
                + 76.0
        };
        let combo_width = 260.0;
        let reserved = toggle_width(&changed) + toggle_width(&curated) + combo_width + 48.0;
        let search_width = (ui.available_width() - reserved).max(240.0);
        ui.horizontal_wrapped(|ui| {
            widgets::text_field(ui, p, &mut self.search, search_width, &search_hint, false);
            widgets::toggle(ui, p, &mut self.changed_only, &changed);
            widgets::toggle(ui, p, &mut self.curated_only, &curated);
            let selected = if self.source_filter.is_empty() {
                all_sources.clone()
            } else {
                file_name(&self.source_filter)
            };
            egui::ComboBox::from_id_salt("source-filter")
                .width(combo_width - 40.0)
                .height(520.0)
                .selected_text(selected)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.source_filter, String::new(), &all_sources);
                    for source in &sources {
                        ui.selectable_value(
                            &mut self.source_filter,
                            source.clone(),
                            file_name(source),
                        );
                    }
                });
        });
    }

    /// SteamVR 設定とアプリ別設定の一覧を描く。
    fn settings_screen(&mut self, ui: &mut Ui, p: &ThemePalette, per_app: bool) {
        self.settings_toolbar(ui, p);
        ui.add_space(4.0);
        widgets::hairline(ui, p);
        let query = self.search.to_lowercase();
        let indices: Vec<usize> = self
            .schema
            .entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| {
                entry.key.section.starts_with("steam.app.") == per_app
                    && (!self.curated_only || entry.curated.is_some())
                    && (self.source_filter.is_empty()
                        || entry
                            .source
                            .as_ref()
                            .is_some_and(|p| p.to_string_lossy().contains(&self.source_filter)))
                    && (entry.key.section.to_lowercase().contains(&query)
                        || entry.key.key.to_lowercase().contains(&query)
                        || self
                            .display_name(&entry.key.section, &entry.key.key)
                            .to_lowercase()
                            .contains(&query))
            })
            .filter(|(_, entry)| {
                let value = self.values.get(&entry.key).cloned().flatten();
                !self.changed_only || (value.is_some() && value != entry.default)
            })
            .map(|(index, _)| index)
            .collect();
        egui::ScrollArea::vertical()
            .id_salt(("settings", per_app))
            .auto_shrink([false, false])
            .drag_to_scroll(false)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                if indices.is_empty() && !per_app {
                    ui.add_space(16.0);
                    widgets::text(ui, self.text("no_results"), theme::body(), p.muted);
                }
                for index in indices {
                    self.setting_row(ui, p, index);
                }
                if per_app {
                    self.preferences_rows(ui, p);
                }
                ui.add_space(24.0);
            });
    }

    fn setting_row(&mut self, ui: &mut Ui, p: &ThemePalette, index: usize) {
        let entry = self.schema.entries[index].clone();
        let value = self.values.get(&entry.key).cloned().flatten();
        let modified = value.is_some() && value != entry.default;
        let displayed = self.setting_value_text(value.as_ref().or(entry.default.as_ref()));
        let title = self.display_name(&entry.key.section, &entry.key.key);
        let key_line = format!("{}.{}", entry.key.section, entry.key.key);
        let apply = entry
            .curated
            .as_ref()
            .map(|meta| meta.apply)
            .unwrap_or(ApplyKind::Unknown);
        let mut tags = vec![(self.apply_kind_text(apply).to_owned(), p.muted)];
        if modified {
            tags.push((self.text("changed_tag").to_owned(), p.crimson_tint));
        }
        if entry.user_defined {
            tags.push((self.text("user_defined").to_owned(), p.muted));
        }
        if entry.metadata_mismatch {
            tags.push((self.text("mismatch_tag").to_owned(), p.warning));
        }
        let edit_label = self.text("edit").to_owned();
        let reset_label = self.text("reset_short").to_owned();
        let help = self.setting_help(&entry);
        let value_color = if value.is_some() { p.body } else { p.muted };
        let mut edit = false;
        let mut reset = false;
        let mut action_hovered = false;
        let id = Id::new(("setting-row", &entry.key.section, &entry.key.key));
        let response = widgets::table_row(
            ui,
            p,
            id,
            |ui| row_label(ui, p, &title, &key_line, &tags),
            |ui, rect| widgets::value_cell(ui, rect, &displayed, value_color),
            |ui| {
                let edit_response = Btn::new(&edit_label).size(EDIT_W, HIT).show(ui, p);
                action_hovered |= edit_response.hovered();
                edit = edit_response.clicked();
                let reset_response = Btn::new(&reset_label)
                    .size(RESET_W, HIT)
                    .tone(Tone::Destructive)
                    .show(ui, p);
                action_hovered |= reset_response.hovered();
                reset = reset_response.clicked();
            },
        );
        if let Some(response) = response {
            if response.hovered() || action_hovered {
                self.queue_help_card(id, response.rect, help);
            }
        }
        if edit {
            self.edit_value = setting_input_text(value.as_ref().or(entry.default.as_ref()));
            self.selected = Some(entry.key.clone());
        }
        if reset {
            self.pending_reset = Some(entry.key);
        }
    }

    /// アプリが用意した設定ファイルの値を、閲覧専用の行として並べる。
    fn preferences_rows(&mut self, ui: &mut Ui, p: &ThemePalette) {
        ui.add_space(20.0);
        widgets::section_label(ui, p, self.text("preferences_read_only"));
        ui.add_space(8.0);
        widgets::hairline(ui, p);
        if self.data.preferences.is_empty() {
            ui.add_space(12.0);
            widgets::text(ui, self.text("not_found"), theme::body(), p.muted);
            if self.data.preferences_path.is_none() {
                ui.add_space(4.0);
                widgets::text(ui, self.text("preferences_hint"), theme::caption(), p.muted);
            }
        }
        let source = self
            .data
            .preferences_path
            .as_ref()
            .map(|path| path.display().to_string())
            .unwrap_or_default();
        for (app, key, value) in self.data.preferences.clone() {
            let displayed = self.setting_value_text(Some(&value));
            let title = self.display_name(&app, &key);
            let key_line = format!("{app}.{key}");
            let tags = vec![(self.text("read_only").to_owned(), p.muted)];
            let id = Id::new(("preference-row", &app, &key));
            let response = widgets::table_row(
                ui,
                p,
                id,
                |ui| row_label(ui, p, &title, &key_line, &tags),
                |ui, rect| widgets::value_cell(ui, rect, &displayed, p.body),
                |_| {},
            );
            if let Some(response) = response.filter(|response| response.hovered()) {
                let metadata = vec![
                    (self.text("old_value").to_owned(), displayed.clone()),
                    (self.text("help_source").to_owned(), source.clone()),
                ];
                let help = self.help_content(&app, &key, title, key_line, metadata);
                self.queue_help_card(id, response.rect, help);
            }
        }
    }

    fn hardware_screen(&mut self, ui: &mut Ui, p: &ThemePalette) {
        let model = self
            .data
            .system
            .iter()
            .find(|(name, _)| name == "DeviceModel")
            .map(|(_, value)| value.clone());
        let bus = self
            .data
            .system
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case("bus"))
            .map(|(_, value)| value.clone());
        let busy = self.system_busy();
        let mut refresh = false;
        let width = ui.available_width();
        ui.allocate_ui_with_layout(
            egui::vec2(width, HIT),
            Layout::right_to_left(Align::Center),
            |ui| {
                if self.system.is_some() {
                    refresh = Btn::new(self.text("refresh_hardware"))
                        .size(240.0, HIT)
                        .show(ui, p)
                        .clicked();
                }
                if busy {
                    ui.add_space(8.0);
                    widgets::text(ui, self.text("loading"), theme::caption(), p.muted);
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    spec_pair(
                        ui,
                        p,
                        self.text("device"),
                        model.as_deref().unwrap_or(self.text("not_found")),
                    );
                    if let Some(bus) = &bus {
                        ui.add_space(24.0);
                        spec_pair(ui, p, self.text("bus"), bus);
                    }
                });
            },
        );
        if refresh {
            self.refresh_hardware();
        }
        ui.add_space(8.0);
        widgets::notice(
            ui,
            p,
            p.border_strong,
            self.text("brightness_guidance"),
            theme::caption(),
        );
        ui.add_space(8.0);
        if self.data.capabilities.is_empty() {
            widgets::notice(
                ui,
                p,
                p.warning,
                self.text("manager_unavailable"),
                theme::body(),
            );
            return;
        }
        let rows = self.data.capabilities.clone();
        egui::ScrollArea::vertical()
            .id_salt("hardware")
            .auto_shrink([false, false])
            .drag_to_scroll(false)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for writable in [true, false] {
                    let group: Vec<_> = rows.iter().filter(|row| row.2 == writable).collect();
                    if group.is_empty() {
                        continue;
                    }
                    widgets::section_label(
                        ui,
                        p,
                        self.text(if writable { "control" } else { "read_only" }),
                    );
                    ui.add_space(8.0);
                    widgets::hairline(ui, p);
                    for (name, value, _) in group {
                        self.capability_row(ui, p, name, value, writable);
                    }
                    ui.add_space(20.0);
                }
            });
    }

    fn capability_row(
        &mut self,
        ui: &mut Ui,
        p: &ThemePalette,
        name: &str,
        value: &str,
        writable: bool,
    ) {
        let loading = value.is_empty();
        let displayed = if loading {
            self.text("loading").to_owned()
        } else {
            value.to_owned()
        };
        let title = capability_title(name).to_owned();
        let key_line = capability_short_id(name).to_owned();
        let tags = if writable {
            Vec::new()
        } else {
            vec![(self.text("read_only").to_owned(), p.muted)]
        };
        let edit_label = self.text("edit").to_owned();
        let help = self.capability_help(name, &displayed);
        let mut edit = false;
        let mut action_hovered = false;
        let id = Id::new(("capability-row", name));
        let response = widgets::table_row(
            ui,
            p,
            id,
            |ui| row_label(ui, p, &title, &key_line, &tags),
            |ui, rect| {
                widgets::value_cell(ui, rect, &displayed, if loading { p.muted } else { p.body })
            },
            |ui| {
                if writable {
                    let edit_response = Btn::new(&edit_label).size(EDIT_W, HIT).show(ui, p);
                    action_hovered = edit_response.hovered();
                    edit = edit_response.clicked();
                }
            },
        );
        if let Some(response) = response {
            if response.hovered() || action_hovered {
                self.queue_help_card(id, response.rect, help);
            }
        }
        if edit {
            self.open_capability_editor(CapabilityId(name.to_owned()));
        }
    }

    fn telemetry_screen(&mut self, ui: &mut Ui, p: &ThemePalette) {
        widgets::notice(
            ui,
            p,
            p.border_strong,
            self.text("brightness_guidance"),
            theme::caption(),
        );
        ui.add_space(12.0);
        widgets::hairline(ui, p);
        egui::ScrollArea::vertical()
            .id_salt("telemetry")
            .auto_shrink([false, false])
            .drag_to_scroll(false)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                if self.data.telemetry.is_empty() {
                    ui.add_space(12.0);
                    widgets::text(ui, self.text("not_found"), theme::body(), p.muted);
                }
                for (name, value) in &self.data.telemetry {
                    info_row(ui, p, name, value);
                }
            });
    }

    fn system_screen(&mut self, ui: &mut Ui, p: &ThemePalette) {
        let search_hint = self.text("search").to_owned();
        let redact = self.text("redact").to_owned();
        egui::ScrollArea::vertical()
            .id_salt("system")
            .auto_shrink([false, false])
            .drag_to_scroll(false)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                widgets::hairline(ui, p);
                for (name, value) in &self.data.system {
                    if name == "mesavars.sh" {
                        continue;
                    }
                    info_row(ui, p, name, value);
                }
                ui.spacing_mut().item_spacing.y = 12.0;
                if let Some((_, script)) = self
                    .data
                    .system
                    .iter()
                    .find(|(name, _)| name == "mesavars.sh")
                    .cloned()
                {
                    ui.add_space(16.0);
                    if Btn::new(self.text("view_mesavars"))
                        .size(320.0, HIT)
                        .show(ui, p)
                        .clicked()
                    {
                        self.show_mesavars = !self.show_mesavars;
                    }
                    if self.show_mesavars {
                        widgets::code_box(ui, p, "mesavars", &script, 300.0);
                    }
                }
                ui.add_space(12.0);
                widgets::section_label(ui, p, self.text("logs"));
                let refresh_label = self.text("refresh").to_owned();
                let export_label = self.text("export").to_owned();
                let mut refresh = false;
                let mut export = false;
                ui.horizontal_wrapped(|ui| {
                    let width = (ui.available_width() - 640.0).max(240.0);
                    widgets::text_field(ui, p, &mut self.log_search, width, &search_hint, false);
                    refresh = Btn::new(&refresh_label).show(ui, p).clicked();
                    widgets::toggle(ui, p, &mut self.log_redact, &redact);
                    export = Btn::new(&export_label).show(ui, p).clicked();
                });
                if refresh {
                    self.refresh_logs();
                }
                if export {
                    self.export_logs();
                }
                for (name, value) in &self.data.logs {
                    egui::CollapsingHeader::new(
                        egui::RichText::new(name).font(theme::mono()).color(p.body),
                    )
                    .id_salt(("log", name))
                    .show(ui, |ui| {
                        widgets::code_box(ui, p, name, value, 360.0);
                    });
                }
                ui.add_space(24.0);
            });
    }

    fn presets_screen(&mut self, ui: &mut Ui, p: &ThemePalette) {
        let apply_label = self.text("apply").to_owned();
        let export_label = self.text("export_preset").to_owned();
        egui::ScrollArea::vertical()
            .id_salt("presets")
            .auto_shrink([false, false])
            .drag_to_scroll(false)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                widgets::hairline(ui, p);
                if self.data.presets.is_empty() {
                    ui.add_space(12.0);
                    widgets::text(ui, self.text("no_presets"), theme::body(), p.muted);
                    ui.add_space(12.0);
                }
                for name in self.data.presets.clone() {
                    let mut apply = false;
                    let mut export = false;
                    list_row(
                        ui,
                        p,
                        Id::new(("preset-row", &name)),
                        |ui| {
                            widgets::text(ui, &name, theme::body(), p.body);
                        },
                        |ui| {
                            export = Btn::new(&export_label).show(ui, p).clicked();
                            apply = Btn::new(&apply_label)
                                .size(EDIT_W, HIT)
                                .show(ui, p)
                                .clicked();
                        },
                    );
                    if apply {
                        if let Some(dir) = &self.data.preset_dir {
                            match Preset::import(&dir.join(&name)) {
                                Ok(preset) => self.pending_preset = Some(preset),
                                Err(error) => self.banner = Some(error.to_string()),
                            }
                        }
                    }
                    if export {
                        self.preset_export_name = Some(name.clone());
                    }
                }
                ui.spacing_mut().item_spacing.y = 12.0;
                if self.data.preset_writable {
                    self.preset_editor(ui, p);
                }
                ui.add_space(24.0);
            });
    }

    /// プリセットの作成、取り込み、書き出しの欄。
    fn preset_editor(&mut self, ui: &mut Ui, p: &ThemePalette) {
        ui.add_space(16.0);
        widgets::section_label(ui, p, self.text("create_preset"));
        let width = ui.available_width().min(560.0);
        let hint = self.text("preset_name").to_owned();
        widgets::text_field(ui, p, &mut self.preset_name, width, &hint, false);
        egui::Frame::new()
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(RADIUS)
            .inner_margin(egui::Margin::same(8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                egui::ScrollArea::vertical()
                    .id_salt("preset-selection")
                    .max_height(320.0)
                    .auto_shrink([false, true])
                    .drag_to_scroll(false)
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        for entry in &self.schema.entries {
                            let mut selected = self.preset_selected.contains(&entry.key);
                            let label = format!("{}.{}", entry.key.section, entry.key.key);
                            if widgets::toggle(ui, p, &mut selected, &label).changed() {
                                if selected {
                                    self.preset_selected.insert(entry.key.clone());
                                } else {
                                    self.preset_selected.remove(&entry.key);
                                }
                            }
                        }
                        for (name, _, writable) in &self.data.capabilities {
                            if !writable {
                                continue;
                            }
                            let mut selected = self.preset_selected_capabilities.contains(name);
                            if widgets::toggle(ui, p, &mut selected, capability_short_id(name))
                                .changed()
                            {
                                if selected {
                                    self.preset_selected_capabilities.insert(name.clone());
                                } else {
                                    self.preset_selected_capabilities.remove(name);
                                }
                            }
                        }
                    });
            });
        if Btn::new(self.text("create_preset"))
            .tone(Tone::Primary)
            .show(ui, p)
            .clicked()
        {
            self.create_preset();
        }
        ui.add_space(16.0);
        widgets::section_label(ui, p, self.text("import"));
        let hint = self.text("import_path").to_owned();
        let label = self.text("import").to_owned();
        let mut import = false;
        ui.horizontal(|ui| {
            let width = (ui.available_width() - 300.0).max(240.0);
            widgets::text_field(ui, p, &mut self.preset_import_path, width, &hint, true);
            import = Btn::new(&label).show(ui, p).clicked();
        });
        if import {
            self.import_preset();
        }
        if let Some(name) = self.preset_export_name.clone() {
            ui.add_space(16.0);
            widgets::section_label(ui, p, self.text("export_preset"));
            widgets::text(ui, &name, theme::mono(), p.body);
            let hint = self.text("export_path").to_owned();
            let label = self.text("export_preset").to_owned();
            let mut export = false;
            ui.horizontal(|ui| {
                let width = (ui.available_width() - 300.0).max(240.0);
                widgets::text_field(ui, p, &mut self.preset_export_path, width, &hint, true);
                export = Btn::new(&label).show(ui, p).clicked();
            });
            if export {
                self.export_preset();
            }
        }
    }

    fn backups_screen(&mut self, ui: &mut Ui, p: &ThemePalette) {
        if !self.session_changes.is_empty() {
            let count = self.session_changes.len();
            let mut undo_last = false;
            let mut undo_all = false;
            egui::Frame::new()
                .fill(p.panel)
                .stroke(Stroke::new(1.0_f32, p.border))
                .corner_radius(RADIUS)
                .inner_margin(egui::Margin::symmetric(16, 10))
                .show(ui, |ui| {
                    let width = ui.available_width();
                    ui.allocate_ui_with_layout(
                        egui::vec2(width, HIT),
                        Layout::right_to_left(Align::Center),
                        |ui| {
                            undo_all = Btn::new(self.text("undo_session"))
                                .tone(Tone::Destructive)
                                .show(ui, p)
                                .clicked();
                            undo_last = Btn::new(self.text("undo_last"))
                                .tone(Tone::Destructive)
                                .show(ui, p)
                                .clicked();
                            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                spec_pair(ui, p, self.text("session_changes"), &count.to_string());
                            });
                        },
                    );
                });
            if undo_last {
                self.pending_undo = Some(1);
            }
            if undo_all {
                self.pending_undo = Some(count);
            }
            ui.add_space(12.0);
        }
        let restore_label = self.text("restore").to_owned();
        egui::ScrollArea::vertical()
            .id_salt("backups")
            .auto_shrink([false, false])
            .drag_to_scroll(false)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                widgets::hairline(ui, p);
                if self.data.backup_entries.is_empty() {
                    ui.add_space(12.0);
                    widgets::text(ui, self.text("no_backups"), theme::body(), p.muted);
                }
                for entry in self.data.backup_entries.clone() {
                    let mut restore = false;
                    list_row(
                        ui,
                        p,
                        Id::new(("backup-row", &entry.file)),
                        |ui| {
                            widgets::text(ui, &entry.file, theme::mono(), p.body);
                            widgets::text(ui, &entry.reason, theme::caption(), p.muted);
                        },
                        |ui| {
                            restore = Btn::new(&restore_label)
                                .tone(Tone::Destructive)
                                .show(ui, p)
                                .clicked();
                        },
                    );
                    if restore {
                        self.pending_restore = Some(entry);
                    }
                }
                ui.add_space(24.0);
            });
    }

    fn app_settings_screen(&mut self, ui: &mut Ui, p: &ThemePalette) {
        widgets::hairline(ui, p);
        let language = match self.language {
            Language::Ja => 0,
            Language::En => 1,
        };
        let mut picked_language = None;
        form_row(ui, p, self.text("language"), |ui| {
            picked_language = widgets::segmented(
                ui,
                p,
                "settings-language",
                &["日本語", "English"],
                language,
                132.0,
            );
        });
        if let Some(index) = picked_language {
            self.switch_language(if index == 0 {
                Language::Ja
            } else {
                Language::En
            });
        }
        let theme = match self.theme {
            ThemeMode::Dark => 0,
            ThemeMode::Light => 1,
        };
        let mut picked_theme = None;
        form_row(ui, p, self.text("theme"), |ui| {
            picked_theme =
                widgets::segmented(ui, p, "settings-theme", &["Dark", "Light"], theme, 132.0);
        });
        if let Some(index) = picked_theme {
            let mode = if index == 0 {
                ThemeMode::Dark
            } else {
                ThemeMode::Light
            };
            self.switch_theme(ui.ctx(), mode);
        }
        ui.add_space(16.0);
        for (flag, label, note) in [
            (0, "advanced", "advanced_note"),
            (1, "unlock", "unlock_note"),
        ] {
            let label = self.text(label).to_owned();
            let note = self.text(note).to_owned();
            let value = if flag == 0 {
                &mut self.flags.advanced_mode.0
            } else {
                &mut self.flags.safety_unlock.0
            };
            widgets::toggle(ui, p, value, &label);
            ui.horizontal(|ui| {
                ui.add_space(48.0);
                ui.set_max_width(720.0);
                widgets::text(ui, &note, theme::caption(), p.muted);
            });
            ui.add_space(8.0);
        }
    }

    /// 編集中の設定項目のキーを、確認ダイアログの見出しに使う形で返す。
    pub(crate) fn setting_title(&self, key: &SettingKey) -> (String, String) {
        (
            self.display_name(&key.section, &key.key),
            format!("{}.{}", key.section, key.key),
        )
    }
}

/// ナビゲーション上部の名前とマーク。
fn brand(ui: &mut Ui, p: &ThemePalette, title: &str) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(RAIL_W, BRAND_H), Sense::hover());
    let painter = ui.painter();
    let mark = Rect::from_center_size(
        egui::pos2(rect.left() + 20.0 + 18.0, rect.center().y),
        egui::vec2(36.0, 36.0),
    );
    painter.rect_filled(mark, RADIUS, p.accent);
    let letter = painter.layout_no_wrap("P".into(), egui::FontId::monospace(24.0), p.accent_text);
    painter.galley(mark.center() - letter.size() / 2.0, letter, p.accent_text);
    let text_left = mark.right() + 14.0;
    let galley = painter.layout(
        title.to_owned(),
        egui::FontId::proportional(20.0),
        p.body,
        rect.right() - 16.0 - text_left,
    );
    painter.galley(
        egui::pos2(text_left, rect.center().y - galley.size().y / 2.0),
        galley,
        p.body,
    );
    painter.hline(
        rect.x_range(),
        rect.bottom() - 0.5,
        Stroke::new(1.0_f32, p.border),
    );
}

/// ナビゲーションの 1 項目。選択中は左端にクリムゾンの線を引く。
fn nav_item(ui: &mut Ui, p: &ThemePalette, label: &str, active: bool) -> egui::Response {
    // スクロールバーが出たときに幅がはみ出さないよう、残りの幅に合わせる。
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, NAV_H), Sense::click());
    let label_owned = label.to_owned();
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::SelectableLabel,
            true,
            active,
            &label_owned,
        )
    });
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let painter = ui.painter();
    if active {
        painter.rect_filled(rect, 0, p.accent_wash);
        painter.rect_filled(
            Rect::from_min_max(
                rect.left_top(),
                egui::pos2(rect.left() + 3.0, rect.bottom()),
            ),
            0,
            p.accent,
        );
    } else if response.hovered() {
        painter.rect_filled(rect, 0, p.hover);
    }
    let color = if active || response.hovered() {
        p.body
    } else {
        p.muted
    };
    let galley = painter.layout(
        label.to_owned(),
        egui::FontId::proportional(21.0),
        color,
        rect.width() - 24.0 - 16.0,
    );
    painter.galley(
        egui::pos2(rect.left() + 24.0, rect.center().y - galley.size().y / 2.0),
        galley,
        color,
    );
    if response.has_focus() {
        painter.rect_stroke(
            rect.shrink(2.0),
            0,
            Stroke::new(2.0_f32, p.accent),
            StrokeKind::Inside,
        );
    }
    response
}

/// ナビゲーション下部の状態表示。色の点と文字で 1 行に描く。
fn status_line(ui: &mut Ui, p: &ThemePalette, dot: Color32, value: &str, label: Option<&str>) {
    let height = if label.is_some() { 52.0 } else { 32.0 };
    let (rect, _) = ui.allocate_exact_size(egui::vec2(RAIL_W, height), Sense::hover());
    let painter = ui.painter();
    let mut y = rect.top();
    if let Some(label) = label {
        let galley = painter.layout_no_wrap(label.to_owned(), theme::small(), p.muted);
        painter.galley(egui::pos2(rect.left() + 24.0, y), galley, p.muted);
        y += 22.0;
    }
    let galley = painter.layout(value.to_owned(), theme::caption(), p.body, RAIL_W - 64.0);
    let center_y = y + galley.size().y / 2.0;
    painter.circle_filled(egui::pos2(rect.left() + 28.0, center_y), 4.0, dot);
    painter.galley(egui::pos2(rect.left() + 42.0, y), galley, p.body);
}

/// 表の見出し列。表示名、キー、控えめなタグを並べる。
fn row_label(ui: &mut Ui, p: &ThemePalette, title: &str, key: &str, tags: &[(String, Color32)]) {
    widgets::text(ui, title, theme::body(), p.body);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 14.0;
        ui.add(
            egui::Label::new(
                egui::RichText::new(key)
                    .font(theme::mono_small())
                    .color(p.muted),
            )
            .wrap(),
        );
        for (tag, color) in tags {
            ui.label(egui::RichText::new(tag).font(theme::small()).color(*color));
        }
    });
}

/// 見出しと等幅の値を横に並べる。
fn spec_pair(ui: &mut Ui, p: &ThemePalette, label: &str, value: &str) {
    ui.label(
        egui::RichText::new(label)
            .font(theme::caption())
            .color(p.muted),
    );
    ui.add_space(4.0);
    ui.label(egui::RichText::new(value).font(theme::mono()).color(p.body));
}

/// 名前と値だけの閲覧用の行。値は左をそろえて折り返す。
fn info_row(ui: &mut Ui, p: &ThemePalette, name: &str, value: &str) {
    let label_w = 300.0_f32.min(ui.available_width() * 0.35);
    let response = egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(12, 14))
        .show(ui, |ui| {
            ui.horizontal_top(|ui| {
                ui.allocate_ui_with_layout(
                    egui::vec2(label_w, 0.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_width(label_w);
                        widgets::text(ui, name, theme::body(), p.muted);
                    },
                );
                ui.add_space(12.0);
                ui.vertical(|ui| {
                    widgets::text(ui, value, theme::mono(), p.body);
                });
            });
        })
        .response;
    ui.painter().hline(
        response.rect.x_range(),
        response.rect.bottom() - 0.5,
        Stroke::new(1.0_f32, p.border),
    );
}

/// 左に内容、右端に操作ボタンを置く行。操作ボタンは右から順に並べる。
fn list_row(
    ui: &mut Ui,
    p: &ThemePalette,
    id: Id,
    label: impl FnOnce(&mut Ui),
    actions: impl FnOnce(&mut Ui),
) {
    let width = ui.available_width();
    let top = ui.cursor().min;
    let actions_w = 420.0_f32.min(width * 0.5);
    let label_rect = Rect::from_min_max(
        egui::pos2(top.x + 12.0, top.y + 12.0),
        egui::pos2(top.x + width - actions_w - 24.0, top.y + 10_000.0),
    );
    let mut label_ui = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(id.with("label"))
            .max_rect(label_rect)
            .layout(Layout::top_down(Align::Min)),
    );
    label_ui.spacing_mut().item_spacing.y = 4.0;
    label(&mut label_ui);
    let height = label_ui.min_rect().height().max(HIT) + 24.0;
    let row = Rect::from_min_size(top, egui::vec2(width, height));
    let actions_rect = Rect::from_min_max(
        egui::pos2(row.right() - actions_w, row.center().y - HIT / 2.0),
        egui::pos2(row.right(), row.center().y + HIT / 2.0),
    );
    let mut actions_ui = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(id.with("actions"))
            .max_rect(actions_rect)
            .layout(Layout::right_to_left(Align::Center)),
    );
    actions(&mut actions_ui);
    ui.advance_cursor_after_rect(row);
    ui.painter().hline(
        row.x_range(),
        row.bottom() - 0.5,
        Stroke::new(1.0_f32, p.border),
    );
}

/// 設定画面の 1 行。左に見出し、右に操作部品を置く。
fn form_row(ui: &mut Ui, p: &ThemePalette, label: &str, control: impl FnOnce(&mut Ui)) {
    let response = egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(12, 12))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(egui::vec2(280.0, HIT), Sense::hover());
                let galley = ui
                    .painter()
                    .layout_no_wrap(label.to_owned(), theme::body(), p.body);
                ui.painter().galley(
                    egui::pos2(rect.left(), rect.center().y - galley.size().y / 2.0),
                    galley,
                    p.body,
                );
                control(ui);
            });
        })
        .response;
    ui.painter().hline(
        response.rect.x_range(),
        response.rect.bottom() - 0.5,
        Stroke::new(1.0_f32, p.border),
    );
}

/// パスからファイル名だけを取り出す。
fn file_name(path: &str) -> String {
    std::path::Path::new(path)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_owned())
}
