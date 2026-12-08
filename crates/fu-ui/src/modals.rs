//! 編集と確認のダイアログを描く。

use crate::{
    theme::{self, ThemePalette, HIT, RADIUS},
    widgets::{self, Btn, Tone},
    AppUi,
};
use egui::{Align, Layout, Rect, Sense, Stroke, Ui};
use fu_core::{settings::ValueType, traits::CapValue};
use std::time::{Duration, Instant};

/// ダイアログの外枠の幅。
const MODAL_W: f32 = 640.0;
const MODAL_PAD: i8 = 28;
/// 変更を保持するかを選べる時間。
const KEEP_SECONDS: f32 = 15.0;

/// 中央に置いた面にダイアログの中身を描く。背景の操作は受け付けない。
fn modal<R>(
    ctx: &egui::Context,
    p: &ThemePalette,
    id: &str,
    title: &str,
    content: impl FnOnce(&mut Ui) -> R,
) -> R {
    egui::Modal::new(egui::Id::new(("modal", id)))
        .backdrop_color(p.backdrop)
        .frame(
            egui::Frame::new()
                .fill(p.elevated)
                .stroke(Stroke::new(1.0_f32, p.border_strong))
                .corner_radius(6)
                .shadow(ctx.style().visuals.window_shadow)
                .inner_margin(egui::Margin::same(MODAL_PAD)),
        )
        .show(ctx, |ui| {
            let width = MODAL_W - MODAL_PAD as f32 * 2.0;
            ui.set_width(width);
            ui.spacing_mut().item_spacing.y = 12.0;
            widgets::text(ui, title, theme::heading(), p.body);
            content(ui)
        })
        .inner
}

/// ダイアログ下部のボタンの並び。右端に確定、その左に取り消しを置く。
fn footer(
    ui: &mut Ui,
    p: &ThemePalette,
    cancel: &str,
    confirm: &str,
    tone: Tone,
    confirm_enabled: bool,
) -> (bool, bool) {
    ui.add_space(8.0);
    let width = ui.available_width();
    ui.allocate_ui_with_layout(
        egui::vec2(width, HIT),
        Layout::right_to_left(Align::Center),
        |ui| {
            let confirmed = Btn::new(confirm)
                .size(180.0, HIT)
                .tone(tone)
                .enabled(confirm_enabled)
                .show(ui, p)
                .clicked();
            let cancelled = Btn::new(cancel).size(160.0, HIT).show(ui, p).clicked();
            (cancelled, confirmed)
        },
    )
    .inner
}

/// 現在の値と新しい値を左右に並べて比べる。新しい値の側にだけクリムゾンの線を引く。
fn compare(ui: &mut Ui, p: &ThemePalette, old_label: &str, old: &str, new_label: &str, new: &str) {
    ui.columns(2, |columns| {
        let cells = [
            (old_label, old, p.border_strong, p.muted),
            (new_label, new, p.accent, p.body),
        ];
        for (ui, (label, value, stripe, color)) in columns.iter_mut().zip(cells) {
            let response = egui::Frame::new()
                .fill(p.panel)
                .corner_radius(RADIUS)
                .inner_margin(egui::Margin {
                    left: 18,
                    right: 12,
                    top: 12,
                    bottom: 12,
                })
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 6.0;
                    widgets::text(ui, label, theme::caption(), p.muted);
                    widgets::text(ui, value, egui::FontId::monospace(26.0), color);
                })
                .response;
            let rect = response.rect;
            ui.painter().rect_filled(
                Rect::from_min_max(
                    rect.left_top(),
                    egui::pos2(rect.left() + 3.0, rect.bottom()),
                ),
                egui::CornerRadius {
                    nw: RADIUS,
                    sw: RADIUS,
                    ne: 0,
                    se: 0,
                },
                stripe,
            );
        }
    });
}

/// 見出しと値を 1 行に並べる控えめな補足。
fn meta_line(ui: &mut Ui, p: &ThemePalette, label: &str, value: &str) {
    ui.horizontal_wrapped(|ui| {
        ui.label(
            egui::RichText::new(label)
                .font(theme::caption())
                .color(p.muted),
        );
        ui.label(egui::RichText::new(value).font(theme::mono()).color(p.body));
    });
}

/// 残り時間を示す細い線と、1 秒ごとの目盛りを描く。
fn countdown(ui: &mut Ui, p: &ThemePalette, deadline: Instant, seconds_label: &str) {
    let remaining = deadline.saturating_duration_since(Instant::now());
    let fraction = (remaining.as_secs_f32() / KEEP_SECONDS).clamp(0.0, 1.0);
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(remaining.as_secs().to_string())
                .font(theme::mono_large())
                .color(p.body),
        );
        ui.label(
            egui::RichText::new(seconds_label)
                .font(theme::body())
                .color(p.muted),
        );
    });
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 20.0), Sense::hover());
    let painter = ui.painter();
    let track = Rect::from_min_size(rect.left_top(), egui::vec2(width, 4.0));
    painter.rect_filled(track, 2, p.border);
    let filled = Rect::from_min_size(track.min, egui::vec2(width * fraction, 4.0));
    painter.rect_filled(filled, 2, p.accent);
    let steps = KEEP_SECONDS as usize;
    for step in 0..=steps {
        let x = rect.left() + width * step as f32 / KEEP_SECONDS;
        let length = if step % 5 == 0 { 10.0 } else { 5.0 };
        painter.vline(
            x.clamp(rect.left() + 0.5, rect.right() - 0.5),
            (track.bottom() + 4.0)..=(track.bottom() + 4.0 + length),
            Stroke::new(1.0_f32, p.border_strong),
        );
    }
}

/// 選択肢を縦に並べる。選ばれている項目は左端にクリムゾンの線を引く。
fn choice_list(ui: &mut Ui, p: &ThemePalette, options: &[String], value: &mut String) {
    egui::ScrollArea::vertical()
        .id_salt("choices")
        .drag_to_scroll(false)
        .max_height(320.0)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            for option in options {
                let width = ui.available_width();
                let (rect, response) =
                    ui.allocate_exact_size(egui::vec2(width, HIT), Sense::click());
                #[cfg(test)]
                ui.ctx().data_mut(|data| {
                    data.insert_temp(egui::Id::new(("choice-rect", option)), rect)
                });
                let active = *value == *option;
                let label = option.clone();
                response.widget_info(|| {
                    egui::WidgetInfo::selected(egui::WidgetType::RadioButton, true, active, &label)
                });
                if response.clicked() {
                    *value = option.clone();
                }
                let painter = ui.painter();
                if active {
                    painter.rect_filled(rect, RADIUS, p.accent_wash);
                    painter.rect_filled(
                        Rect::from_min_max(
                            rect.left_top(),
                            egui::pos2(rect.left() + 3.0, rect.bottom()),
                        ),
                        0,
                        p.accent,
                    );
                } else if response.hovered() {
                    painter.rect_filled(rect, RADIUS, p.hover);
                }
                let color = if active { p.body } else { p.muted };
                let galley = painter.layout_no_wrap(option.clone(), theme::mono(), color);
                painter.galley(
                    egui::pos2(rect.left() + 20.0, rect.center().y - galley.size().y / 2.0),
                    galley,
                    color,
                );
                if response.has_focus() {
                    widgets::focus_ring(ui, rect, p);
                }
            }
        });
}

/// 真偽値の入力。有効と無効の 2 択で選ぶ。
fn bool_input(ui: &mut Ui, p: &ThemePalette, value: &mut String, on: &str, off: &str) {
    let selected = if value.trim() == "true" { 0 } else { 1 };
    if let Some(index) = widgets::segmented(ui, p, "bool-input", &[on, off], selected, 160.0) {
        *value = (index == 0).to_string();
    }
}

/// 解説が長い場合でもダイアログが画面に収まるよう、高さを抑えて描く。
fn help_panel(ui: &mut Ui, p: &ThemePalette, help: &widgets::HelpContent) {
    egui::Frame::new()
        .fill(p.panel)
        .corner_radius(RADIUS)
        .inner_margin(egui::Margin::same(16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::ScrollArea::vertical()
                .id_salt("modal-help")
                .drag_to_scroll(false)
                .max_height(280.0)
                .auto_shrink([false, true])
                .show(ui, |ui| widgets::help_body(ui, p, help, false));
        });
}

impl AppUi {
    pub(crate) fn show_modals(&mut self, ctx: &egui::Context) {
        let p = self.palette();
        self.setting_editor(ctx, &p);
        self.preference_editor(ctx, &p);
        self.undo_confirm(ctx, &p);
        self.restore_confirm(ctx, &p);
        self.reset_confirm(ctx, &p);
        self.capability_editor_modal(ctx, &p);
        self.capability_confirm(ctx, &p);
        self.preset_confirm(ctx, &p);
        self.preset_countdown(ctx, &p);
        self.preference_confirm(ctx, &p);
        self.setting_confirm(ctx, &p);
        self.setting_countdown(ctx, &p);
    }

    /// SteamVR 設定の編集。解説、現在の値、入力欄を並べる。
    fn setting_editor(&mut self, ctx: &egui::Context, p: &ThemePalette) {
        let Some(key) = self.selected.clone() else {
            return;
        };
        let Some(entry) = self
            .schema
            .entries
            .iter()
            .find(|entry| entry.key == key)
            .cloned()
        else {
            self.selected = None;
            return;
        };
        let (title, key_line) = self.setting_title(&key);
        let help = self.setting_help(&entry);
        let current = self.setting_value_text(
            self.values
                .get(&key)
                .cloned()
                .flatten()
                .as_ref()
                .or(entry.default.as_ref()),
        );
        let apply = entry
            .curated
            .as_ref()
            .map(|meta| self.apply_kind_text(meta.apply).to_owned());
        let soft = entry
            .curated
            .as_ref()
            .and_then(|meta| meta.limits.soft)
            .map(|(min, max)| format!("{min} – {max}"));
        let labels = [
            self.text("old_value").to_owned(),
            self.text("edit_value").to_owned(),
            self.text("apply_timing").to_owned(),
            self.text("soft_range").to_owned(),
            self.text("value_on").to_owned(),
            self.text("value_off").to_owned(),
            self.text("cancel").to_owned(),
            self.text("apply").to_owned(),
        ];
        let (cancel, confirm) = modal(ctx, p, "setting-editor", &title, |ui| {
            widgets::text(ui, &key_line, theme::mono_small(), p.muted);
            help_panel(ui, p, &help);
            meta_line(ui, p, &labels[0], &current);
            if let Some(apply) = &apply {
                meta_line(ui, p, &labels[2], apply);
            }
            if let Some(soft) = &soft {
                meta_line(ui, p, &labels[3], soft);
            }
            widgets::text(ui, &labels[1], theme::caption(), p.muted);
            if entry.value_type == ValueType::Bool {
                bool_input(ui, p, &mut self.edit_value, &labels[4], &labels[5]);
            } else {
                let width = ui.available_width();
                widgets::text_field(ui, p, &mut self.edit_value, width, "", true);
            }
            footer(ui, p, &labels[6], &labels[7], Tone::Primary, true)
        });
        if cancel {
            self.selected = None;
        } else if confirm {
            match self.parse_input(&entry) {
                Some(value) => self.begin_setting_edit(&key, value),
                None => self.banner = Some("invalid setting value".into()),
            }
            self.selected = None;
        }
    }

    /// アプリ別設定の編集。現状は書き込まずに拒否するが、入力の流れは残しておく。
    fn preference_editor(&mut self, ctx: &egui::Context, p: &ThemePalette) {
        let Some((app, key)) = self.selected_preference.clone() else {
            return;
        };
        let is_new = !self
            .data
            .preferences
            .iter()
            .any(|row| row.0 == app && row.1 == key);
        let title = self.text("preferences").to_owned();
        let advanced = self.text("advanced").to_owned();
        let cancel_label = self.text("cancel").to_owned();
        let apply_label = self.text("apply").to_owned();
        let type_labels: Vec<(ValueType, String)> = [
            ValueType::Bool,
            ValueType::I32,
            ValueType::F32,
            ValueType::String,
        ]
        .into_iter()
        .map(|value_type| (value_type, self.value_type_text(value_type).to_owned()))
        .collect();
        let selected_type = self.value_type_text(self.preference_type).to_owned();
        let (cancel, confirm) = modal(ctx, p, "preference-editor", &title, |ui| {
            widgets::text(ui, format!("{app}.{key}"), theme::mono_small(), p.muted);
            if is_new {
                widgets::text(ui, &advanced, theme::caption(), p.warning);
                egui::ComboBox::from_id_salt("preference-type")
                    .selected_text(selected_type)
                    .show_ui(ui, |ui| {
                        for (value_type, label) in &type_labels {
                            ui.selectable_value(&mut self.preference_type, *value_type, label);
                        }
                    });
            }
            let width = ui.available_width();
            widgets::text_field(ui, p, &mut self.preference_edit_value, width, "", true);
            footer(ui, p, &cancel_label, &apply_label, Tone::Primary, true)
        });
        if cancel {
            self.selected_preference = None;
        } else if confirm {
            if let Some(value) = self.parse_preference_input(self.preference_type) {
                self.pending_preference = Some((app, key, value));
            } else {
                self.banner = Some("invalid preference value".into());
            }
            self.selected_preference = None;
        }
    }

    fn undo_confirm(&mut self, ctx: &egui::Context, p: &ThemePalette) {
        let Some(count) = self.pending_undo else {
            return;
        };
        let title = self.text("confirm").to_owned();
        let label = self.text("undo_count").to_owned();
        let cancel_label = self.text("cancel").to_owned();
        let revert_label = self.text("revert").to_owned();
        let (cancel, confirm) = modal(ctx, p, "undo", &title, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(&label)
                        .font(theme::body())
                        .color(p.muted),
                );
                ui.label(
                    egui::RichText::new(count.to_string())
                        .font(theme::mono_large())
                        .color(p.body),
                );
            });
            footer(
                ui,
                p,
                &cancel_label,
                &revert_label,
                Tone::DestructiveSolid,
                true,
            )
        });
        if cancel {
            self.pending_undo = None;
        } else if confirm {
            self.pending_undo = None;
            self.undo_session_changes(count);
        }
    }

    fn restore_confirm(&mut self, ctx: &egui::Context, p: &ThemePalette) {
        let Some(entry) = self.pending_restore.clone() else {
            return;
        };
        let title = self.text("confirm").to_owned();
        let prompt = self.text("restore_prompt").to_owned();
        let cancel_label = self.text("cancel").to_owned();
        let restore_label = self.text("restore").to_owned();
        let (cancel, confirm) = modal(ctx, p, "restore", &title, |ui| {
            widgets::text(ui, &prompt, theme::body(), p.body);
            widgets::text(ui, &entry.file, theme::mono(), p.body);
            widgets::text(ui, &entry.reason, theme::caption(), p.muted);
            footer(
                ui,
                p,
                &cancel_label,
                &restore_label,
                Tone::DestructiveSolid,
                true,
            )
        });
        if cancel {
            self.pending_restore = None;
        } else if confirm {
            self.pending_restore = None;
            self.restore_backup(&entry);
        }
    }

    fn reset_confirm(&mut self, ctx: &egui::Context, p: &ThemePalette) {
        let Some(key) = self.pending_reset.clone() else {
            return;
        };
        let (name, key_line) = self.setting_title(&key);
        let entry = self.schema.entries.iter().find(|entry| entry.key == key);
        let current = self.setting_value_text(self.values.get(&key).cloned().flatten().as_ref());
        let default = self.setting_value_text(entry.and_then(|entry| entry.default.as_ref()));
        let title = self.text("confirm").to_owned();
        let labels = [
            self.text("reset_prompt").to_owned(),
            self.text("old_value").to_owned(),
            self.text("help_default").to_owned(),
            self.text("cancel").to_owned(),
            self.text("reset").to_owned(),
        ];
        let (cancel, confirm) = modal(ctx, p, "reset", &title, |ui| {
            widgets::text(ui, &name, theme::title(), p.body);
            widgets::text(ui, &key_line, theme::mono_small(), p.muted);
            widgets::text(ui, &labels[0], theme::body(), p.body);
            compare(ui, p, &labels[1], &current, &labels[2], &default);
            footer(ui, p, &labels[3], &labels[4], Tone::DestructiveSolid, true)
        });
        if cancel {
            self.pending_reset = None;
        } else if confirm {
            self.pending_reset = None;
            self.reset_setting(&key);
        }
    }

    /// 端末機能の編集。現在値と制約が別スレッドから届くまでは読み込み中と表示する。
    fn capability_editor_modal(&mut self, ctx: &egui::Context, p: &ThemePalette) {
        let Some(id) = self
            .capability_editor
            .as_ref()
            .map(|editor| editor.id.clone())
        else {
            return;
        };
        let data = self
            .capability_editor
            .as_ref()
            .and_then(|editor| editor.loaded.clone());
        let current = data
            .as_ref()
            .map(|data| self.capability_value_text(&data.current))
            .unwrap_or_else(|| self.text("loading").to_owned());
        let help = self.capability_help(&id.0, &current);
        let title = crate::capability_title(&id.0).to_owned();
        let labels = [
            self.text("loading").to_owned(),
            self.text("old_value").to_owned(),
            self.text("accepted_range").to_owned(),
            self.text("soft_range").to_owned(),
            self.text("choices").to_owned(),
            self.text("edit_value").to_owned(),
            self.text("value_on").to_owned(),
            self.text("value_off").to_owned(),
            self.text("cancel").to_owned(),
            self.text("apply").to_owned(),
        ];
        let (cancel, confirm) = modal(ctx, p, "capability-editor", &title, |ui| {
            widgets::text(
                ui,
                crate::capability_short_id(&id.0),
                theme::mono_small(),
                p.muted,
            );
            help_panel(ui, p, &help);
            match &data {
                None => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        widgets::text(ui, &labels[0], theme::body(), p.muted);
                    });
                }
                Some(data) => {
                    meta_line(ui, p, &labels[1], &current);
                    if let Some((minimum, maximum)) = data.constraints.hard {
                        meta_line(ui, p, &labels[2], &format!("{minimum} – {maximum}"));
                    }
                    if let Some((minimum, maximum)) = data.constraints.soft {
                        meta_line(ui, p, &labels[3], &format!("{minimum} – {maximum}"));
                    }
                    if !data.options.is_empty() {
                        widgets::text(ui, &labels[4], theme::caption(), p.muted);
                        choice_list(ui, p, &data.options, &mut self.capability_edit_value);
                    } else if matches!(data.current, CapValue::Bool(_)) {
                        widgets::text(ui, &labels[5], theme::caption(), p.muted);
                        bool_input(
                            ui,
                            p,
                            &mut self.capability_edit_value,
                            &labels[6],
                            &labels[7],
                        );
                    } else {
                        widgets::text(ui, &labels[5], theme::caption(), p.muted);
                        let width = ui.available_width();
                        widgets::text_field(
                            ui,
                            p,
                            &mut self.capability_edit_value,
                            width,
                            "",
                            true,
                        );
                    }
                }
            }
            footer(ui, p, &labels[8], &labels[9], Tone::Primary, data.is_some())
        });
        if cancel {
            self.capability_editor = None;
        } else if confirm {
            match self.prepare_capability_change() {
                Ok(change) => self.pending_capability = Some(change),
                Err(error) => self.banner = Some(error.to_string()),
            }
            self.capability_editor = None;
        }
    }

    fn capability_confirm(&mut self, ctx: &egui::Context, p: &ThemePalette) {
        let Some((id, old, new)) = self.pending_capability.clone() else {
            return;
        };
        let old_text = self.capability_value_text(&old);
        let new_text = self.capability_value_text(&new);
        let title = self.text("confirm").to_owned();
        let labels = [
            self.text("old_value").to_owned(),
            self.text("new_value").to_owned(),
            self.text("cancel").to_owned(),
            self.text("apply").to_owned(),
        ];
        let (cancel, confirm) = modal(ctx, p, "capability-confirm", &title, |ui| {
            widgets::text(ui, crate::capability_title(&id.0), theme::title(), p.body);
            widgets::text(
                ui,
                crate::capability_short_id(&id.0),
                theme::mono_small(),
                p.muted,
            );
            compare(ui, p, &labels[0], &old_text, &labels[1], &new_text);
            footer(ui, p, &labels[2], &labels[3], Tone::Primary, true)
        });
        if cancel {
            self.pending_capability = None;
        } else if confirm {
            self.apply_capability();
        }
    }

    fn preset_confirm(&mut self, ctx: &egui::Context, p: &ThemePalette) {
        let Some(preset) = self.pending_preset.clone() else {
            return;
        };
        let title = self.text("confirm").to_owned();
        let entries_label = self.text("preset_entries").to_owned();
        let cancel_label = self.text("cancel").to_owned();
        let apply_label = self.text("apply").to_owned();
        let rows: Vec<(String, String)> = preset
            .entries
            .iter()
            .map(|entry| {
                (
                    format!(
                        "{}.{}",
                        entry.key.section,
                        crate::capability_short_id(&entry.key.key)
                    ),
                    self.setting_value_text(Some(&entry.value)),
                )
            })
            .collect();
        let (cancel, confirm) = modal(ctx, p, "preset-confirm", &title, |ui| {
            widgets::text(ui, &preset.name, theme::title(), p.body);
            meta_line(ui, p, &entries_label, &rows.len().to_string());
            egui::ScrollArea::vertical()
                .id_salt("preset-entries")
                .drag_to_scroll(false)
                .max_height(300.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    widgets::hairline(ui, p);
                    for (key, value) in &rows {
                        egui::Frame::new()
                            .inner_margin(egui::Margin::symmetric(4, 8))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    let width = (ui.available_width() - 160.0).max(120.0);
                                    let galley = widgets::elided(
                                        ui,
                                        key,
                                        theme::mono_small(),
                                        p.muted,
                                        width,
                                    );
                                    let (rect, _) = ui.allocate_exact_size(
                                        egui::vec2(width, galley.size().y),
                                        Sense::hover(),
                                    );
                                    ui.painter().galley(rect.min, galley, p.muted);
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        ui.label(
                                            egui::RichText::new(value)
                                                .font(theme::mono())
                                                .color(p.body),
                                        );
                                    });
                                });
                            });
                        widgets::hairline(ui, p);
                    }
                });
            footer(ui, p, &cancel_label, &apply_label, Tone::Primary, true)
        });
        if cancel {
            self.pending_preset = None;
        } else if confirm {
            self.pending_preset = None;
            self.apply_preset(preset);
        }
    }

    /// 適用したプリセットを保持するか戻すかを 15 秒以内に選ぶ。
    fn preset_countdown(&mut self, ctx: &egui::Context, p: &ThemePalette) {
        let Some(deadline) = self.active_preset.as_ref().map(|active| active.2) else {
            return;
        };
        if Instant::now() >= deadline {
            self.revert_preset();
            return;
        }
        let name = self
            .active_preset
            .as_ref()
            .map(|active| active.0.name.clone())
            .unwrap_or_default();
        let (revert, keep) = self.keep_dialog(ctx, p, "preset-countdown", &name, deadline);
        if keep {
            self.commit_preset();
        } else if revert {
            self.revert_preset();
        }
        ctx.request_repaint_after(Duration::from_millis(100));
    }

    fn preference_confirm(&mut self, ctx: &egui::Context, p: &ThemePalette) {
        let Some((app, key, value)) = self.pending_preference.clone() else {
            return;
        };
        let old = self
            .data
            .preferences
            .iter()
            .find(|row| row.0 == app && row.1 == key)
            .map(|row| row.2.clone());
        let old_text = self.setting_value_text(old.as_ref());
        let new_text = self.setting_value_text(Some(&value));
        let title = self.text("confirm").to_owned();
        let labels = [
            self.text("old_value").to_owned(),
            self.text("new_value").to_owned(),
            self.text("cancel").to_owned(),
            self.text("apply").to_owned(),
        ];
        let (cancel, confirm) = modal(ctx, p, "preference-confirm", &title, |ui| {
            widgets::text(ui, format!("{app}.{key}"), theme::mono_small(), p.muted);
            compare(ui, p, &labels[0], &old_text, &labels[1], &new_text);
            footer(ui, p, &labels[2], &labels[3], Tone::Primary, true)
        });
        if cancel {
            self.pending_preference = None;
        } else if confirm {
            self.apply_preference();
        }
    }

    /// 書き込み前の確認。値の比較、想定範囲、反映の時期を示す。
    fn setting_confirm(&mut self, ctx: &egui::Context, p: &ThemePalette) {
        let Some(pending) = self
            .pending
            .clone()
            .filter(|pending| pending.deadline.is_none())
        else {
            return;
        };
        let (name, key_line) = self.setting_title(&pending.key);
        let entry = self
            .schema
            .entries
            .iter()
            .find(|entry| entry.key == pending.key)
            .cloned();
        let curated = entry.as_ref().and_then(|entry| entry.curated.clone());
        let old_text = self.setting_value_text(pending.old.as_ref());
        let new_text = self.setting_value_text(Some(&pending.new));
        let soft = curated
            .as_ref()
            .and_then(|meta| meta.limits.soft)
            .map(|(min, max)| format!("{min} – {max}"));
        let apply = curated
            .as_ref()
            .map(|meta| self.apply_kind_text(meta.apply).to_owned());
        let warning = curated
            .is_none()
            .then(|| self.text("uncurated_warning").to_owned());
        let title = self.text("confirm").to_owned();
        let labels = [
            self.text("old_value").to_owned(),
            self.text("new_value").to_owned(),
            self.text("soft_range").to_owned(),
            self.text("apply_timing").to_owned(),
            self.text("help_caution").to_owned(),
            self.text("cancel").to_owned(),
            self.text("apply").to_owned(),
        ];
        let (cancel, confirm) = modal(ctx, p, "setting-confirm", &title, |ui| {
            widgets::text(ui, &name, theme::title(), p.body);
            widgets::text(ui, &key_line, theme::mono_small(), p.muted);
            compare(ui, p, &labels[0], &old_text, &labels[1], &new_text);
            if let Some(soft) = &soft {
                meta_line(ui, p, &labels[2], soft);
            }
            if let Some(apply) = &apply {
                meta_line(ui, p, &labels[3], apply);
            }
            if let Some(warning) = &warning {
                widgets::stripe_block(ui, p, p.warning, &labels[4], warning);
            }
            footer(ui, p, &labels[5], &labels[6], Tone::Primary, true)
        });
        if cancel {
            self.pending = None;
        } else if confirm {
            self.apply_pending();
        }
    }

    /// 映像に影響する変更を適用した直後、保持するか戻すかを 15 秒以内に選ぶ。
    fn setting_countdown(&mut self, ctx: &egui::Context, p: &ThemePalette) {
        let Some(pending) = self.pending.clone() else {
            return;
        };
        let Some(deadline) = pending.deadline else {
            return;
        };
        let (name, _) = self.setting_title(&pending.key);
        let (revert, keep) = self.keep_dialog(ctx, p, "setting-countdown", &name, deadline);
        if keep {
            self.commit_live_change();
        } else if revert {
            self.revert_pending();
        }
        ctx.request_repaint_after(Duration::from_millis(100));
    }

    /// 保持か取り消しかを選ぶダイアログ。押されたボタンを（戻す, 保持する）の組で返す。
    fn keep_dialog(
        &self,
        ctx: &egui::Context,
        p: &ThemePalette,
        id: &str,
        name: &str,
        deadline: Instant,
    ) -> (bool, bool) {
        let title = self.text("keep");
        let prompt = self.text("keep_prompt");
        let seconds = self.text("seconds");
        let revert = self.text("revert");
        modal(ctx, p, id, title, |ui| {
            widgets::text(ui, name, theme::title(), p.body);
            widgets::text(ui, prompt, theme::body(), p.muted);
            countdown(ui, p, deadline, seconds);
            footer(ui, p, revert, title, Tone::Primary, true)
        })
    }
}
