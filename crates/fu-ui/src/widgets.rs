//! 画面で共通に使う部品。ボタン、切り替え、入力欄、表の行、ホバー詳細を描く。

use crate::theme::{self, ThemePalette, HIT, RADIUS};
use egui::{
    text::{LayoutJob, TextWrapping},
    Align, Color32, CornerRadius, FontId, Galley, Id, Layout, Rect, Response, Sense, Stroke,
    StrokeKind, TextFormat, Ui, UiBuilder, Vec2, WidgetInfo, WidgetType,
};
use std::sync::Arc;

/// 値の列の幅。
pub const VALUE_W: f32 = 200.0;
/// 操作の列の幅。編集ボタン、間隔、初期値ボタンの合計。
pub const ACTION_W: f32 = 224.0;
pub const EDIT_W: f32 = 104.0;
pub const RESET_W: f32 = 108.0;
/// 値の列と操作の列を合わせた、行の右側に確保する幅。
pub const RIGHT_RESERVE: f32 = 440.0;
const COLUMN_GAP: f32 = RIGHT_RESERVE - VALUE_W - ACTION_W;
const ROW_PAD_X: f32 = 12.0;
const ROW_PAD_Y: f32 = 12.0;

/// ボタンの役割。色の強さを役割ごとに分け、強い色は確定操作だけに使う。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Tone {
    /// 確定する操作。クリムゾンで塗る。
    Primary,
    /// 通常の操作。細い枠線だけで示す。
    Secondary,
    /// 戻す・消す操作。普段は控えめで、ホバー時に警告色で塗る。
    Destructive,
    /// 確認ダイアログでの破壊的な確定操作。最初から警告色で塗る。
    DestructiveSolid,
}

pub struct Btn<'a> {
    text: &'a str,
    size: Vec2,
    tone: Tone,
    enabled: bool,
    font: FontId,
}
impl<'a> Btn<'a> {
    pub fn new(text: &'a str) -> Self {
        Self {
            text,
            size: egui::vec2(HIT, HIT),
            tone: Tone::Secondary,
            enabled: true,
            font: theme::body(),
        }
    }
    pub fn size(mut self, width: f32, height: f32) -> Self {
        self.size = egui::vec2(width, height.max(HIT));
        self
    }
    pub fn tone(mut self, tone: Tone) -> Self {
        self.tone = tone;
        self
    }
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
    pub fn show(self, ui: &mut Ui, p: &ThemePalette) -> Response {
        let galley = ui
            .painter()
            .layout_no_wrap(self.text.to_owned(), self.font.clone(), p.body);
        let width = self.size.x.max(galley.size().x + 40.0);
        let sense = if self.enabled {
            Sense::click()
        } else {
            Sense::hover()
        };
        let (rect, response) = ui.allocate_exact_size(egui::vec2(width, self.size.y), sense);
        let enabled = self.enabled;
        let label = self.text.to_owned();
        response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, &label));
        if !ui.is_rect_visible(rect) {
            return response;
        }
        let hovered = enabled && response.hovered();
        let pressed = enabled && response.is_pointer_button_down_on();
        let (fill, stroke, text) = if !enabled {
            (Color32::TRANSPARENT, p.border, p.muted.gamma_multiply(0.7))
        } else {
            match self.tone {
                Tone::Primary => {
                    let fill = if hovered || pressed {
                        darken(p.accent)
                    } else {
                        p.accent
                    };
                    (fill, fill, p.accent_text)
                }
                Tone::Secondary => {
                    if hovered || pressed {
                        (p.hover, p.muted, p.body)
                    } else {
                        (Color32::TRANSPARENT, p.border_strong, p.body)
                    }
                }
                Tone::Destructive => {
                    if hovered || pressed {
                        (p.destructive, p.destructive, p.accent_text)
                    } else {
                        (Color32::TRANSPARENT, p.border_strong, p.body)
                    }
                }
                Tone::DestructiveSolid => {
                    let fill = if hovered || pressed {
                        darken(p.destructive)
                    } else {
                        p.destructive
                    };
                    (fill, fill, p.accent_text)
                }
            }
        };
        let painter = ui.painter();
        painter.rect_filled(rect, RADIUS, fill);
        painter.rect_stroke(
            rect,
            RADIUS,
            Stroke::new(1.0_f32, stroke),
            StrokeKind::Inside,
        );
        if response.has_focus() {
            focus_ring(ui, rect, p);
        }
        let galley = ui
            .painter()
            .layout_no_wrap(self.text.to_owned(), self.font, text);
        let pos = rect.center() - galley.size() / 2.0;
        ui.painter().galley(pos, galley, text);
        response
    }
}

fn darken(color: Color32) -> Color32 {
    Color32::from_rgb(
        (color.r() as f32 * 0.84) as u8,
        (color.g() as f32 * 0.84) as u8,
        (color.b() as f32 * 0.84) as u8,
    )
}

/// キーボード操作で選んだ部品を示すクリムゾンの枠を描く。
pub fn focus_ring(ui: &Ui, rect: Rect, p: &ThemePalette) {
    ui.painter().rect_stroke(
        rect.expand(2.0),
        RADIUS + 2,
        Stroke::new(2.0_f32, p.accent),
        StrokeKind::Outside,
    );
}

/// 四角い印と文字で、オンとオフを切り替える。
pub fn toggle(ui: &mut Ui, p: &ThemePalette, value: &mut bool, text: &str) -> Response {
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), theme::body(), p.body);
    let box_size = 22.0;
    let width = 14.0 + box_size + 12.0 + galley.size().x + 16.0;
    let (rect, mut response) = ui.allocate_exact_size(egui::vec2(width, HIT), Sense::click());
    if response.clicked() {
        *value = !*value;
        response.mark_changed();
    }
    let checked = *value;
    let label = text.to_owned();
    response.widget_info(|| WidgetInfo::selected(WidgetType::Checkbox, true, checked, &label));
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let painter = ui.painter();
    if response.hovered() {
        painter.rect_filled(rect, RADIUS, p.hover);
    }
    if response.has_focus() {
        focus_ring(ui, rect, p);
    }
    let mark = Rect::from_center_size(
        egui::pos2(rect.left() + 14.0 + box_size / 2.0, rect.center().y),
        egui::vec2(box_size, box_size),
    );
    if checked {
        painter.rect_filled(mark, 4, p.accent);
        let stroke = Stroke::new(2.5_f32, p.accent_text);
        let a = mark.left_top() + egui::vec2(5.5, 11.5);
        let b = mark.left_top() + egui::vec2(9.5, 15.5);
        let c = mark.left_top() + egui::vec2(16.5, 7.0);
        painter.line_segment([a, b], stroke);
        painter.line_segment([b, c], stroke);
    } else {
        painter.rect_stroke(mark, 4, Stroke::new(1.5_f32, p.muted), StrokeKind::Inside);
    }
    let pos = egui::pos2(mark.right() + 12.0, rect.center().y - galley.size().y / 2.0);
    painter.galley(pos, galley, p.body);
    response
}

/// 枠でまとめた選択肢を並べ、選ばれたものに下線を引く。押された選択肢の番号を返す。
pub fn segmented(
    ui: &mut Ui,
    p: &ThemePalette,
    id_salt: &str,
    options: &[&str],
    selected: usize,
    segment_width: f32,
) -> Option<usize> {
    let size = egui::vec2(segment_width * options.len() as f32, HIT);
    let (outer, _) = ui.allocate_exact_size(size, Sense::hover());
    let base = ui.id().with(id_salt);
    let mut picked = None;
    for (index, option) in options.iter().enumerate() {
        let rect = Rect::from_min_size(
            outer.left_top() + egui::vec2(segment_width * index as f32, 0.0),
            egui::vec2(segment_width, HIT),
        );
        let response = ui.interact(rect, base.with(index), Sense::click());
        let active = index == selected;
        let label = (*option).to_owned();
        response.widget_info(|| {
            WidgetInfo::selected(WidgetType::SelectableLabel, true, active, &label)
        });
        if response.clicked() && !active {
            picked = Some(index);
        }
        if !ui.is_rect_visible(rect) {
            continue;
        }
        let painter = ui.painter();
        let corner = if options.len() == 1 {
            CornerRadius::same(RADIUS)
        } else if index == 0 {
            CornerRadius {
                nw: RADIUS,
                sw: RADIUS,
                ne: 0,
                se: 0,
            }
        } else if index + 1 == options.len() {
            CornerRadius {
                nw: 0,
                sw: 0,
                ne: RADIUS,
                se: RADIUS,
            }
        } else {
            CornerRadius::ZERO
        };
        if active || response.hovered() {
            painter.rect_filled(rect, corner, p.hover);
        }
        if active {
            let bar = Rect::from_min_max(
                egui::pos2(rect.left() + 14.0, rect.bottom() - 7.0),
                egui::pos2(rect.right() - 14.0, rect.bottom() - 4.0),
            );
            painter.rect_filled(bar, 1, p.accent);
        }
        if index > 0 {
            painter.vline(
                rect.left(),
                (rect.top() + 1.0)..=(rect.bottom() - 1.0),
                Stroke::new(1.0_f32, p.border_strong),
            );
        }
        let color = if active || response.hovered() {
            p.body
        } else {
            p.muted
        };
        let galley = painter.layout_no_wrap(label.clone(), theme::body(), color);
        painter.galley(rect.center() - galley.size() / 2.0, galley, color);
        if response.has_focus() {
            focus_ring(ui, rect, p);
        }
    }
    ui.painter().rect_stroke(
        outer,
        RADIUS,
        Stroke::new(1.0_f32, p.border_strong),
        StrokeKind::Inside,
    );
    picked
}

/// 枠付きの 1 行入力欄。フォーカス中はクリムゾンの枠で示す。
pub fn text_field(
    ui: &mut Ui,
    p: &ThemePalette,
    text: &mut String,
    width: f32,
    hint: &str,
    monospace: bool,
) -> Response {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, HIT), Sense::hover());
    ui.painter().rect_filled(rect, RADIUS, p.panel);
    let font = if monospace {
        theme::mono()
    } else {
        theme::body()
    };
    let inner = rect.shrink2(egui::vec2(14.0, 4.0));
    let response = ui.put(
        inner,
        egui::TextEdit::singleline(text)
            .frame(false)
            .font(font)
            .text_color(p.body)
            .hint_text(egui::RichText::new(hint).color(p.muted))
            .vertical_align(Align::Center)
            .desired_width(inner.width()),
    );
    let stroke = if response.has_focus() {
        Stroke::new(2.0_f32, p.accent)
    } else if response.hovered() {
        Stroke::new(1.0_f32, p.muted)
    } else {
        Stroke::new(1.0_f32, p.border_strong)
    };
    ui.painter()
        .rect_stroke(rect, RADIUS, stroke, StrokeKind::Inside);
    response
}

/// 横幅いっぱいの 1 px の区切り線。
pub fn hairline(ui: &mut Ui, p: &ThemePalette) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 1.0), Sense::hover());
    ui.painter().hline(
        rect.x_range(),
        rect.center().y,
        Stroke::new(1.0_f32, p.border),
    );
}

/// 指定した幅に収まらない文字列を末尾で省略して 1 行に並べる。
pub fn elided(ui: &Ui, text: &str, font: FontId, color: Color32, width: f32) -> Arc<Galley> {
    let mut job = LayoutJob::single_section(text.to_owned(), TextFormat::simple(font, color));
    job.wrap = TextWrapping::truncate_at_width(width.max(1.0));
    ui.fonts(|fonts| fonts.layout_job(job))
}

/// 折り返し付きの文字列を、色と大きさを指定して置く。
pub fn text(ui: &mut Ui, text: impl Into<String>, font: FontId, color: Color32) -> Response {
    ui.add(egui::Label::new(egui::RichText::new(text).font(font).color(color)).wrap())
}

/// 左端に細い色の線を引いた説明の塊。見出しは控えめな色で、本文は通常の色で示す。
pub fn stripe_block(ui: &mut Ui, p: &ThemePalette, stripe: Color32, label: &str, body: &str) {
    let response = egui::Frame::new()
        .inner_margin(egui::Margin {
            left: 14,
            right: 0,
            top: 2,
            bottom: 2,
        })
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            text(ui, label, theme::caption(), p.muted);
            text(ui, body, theme::body(), p.body);
        })
        .response;
    ui.painter().vline(
        response.rect.left() + 1.0,
        response.rect.y_range(),
        Stroke::new(2.0_f32, stripe),
    );
}

/// 左端に線を引いた通知。エラーや見つからないパスの表示に使う。
pub fn notice(ui: &mut Ui, p: &ThemePalette, stripe: Color32, body: &str, font: FontId) {
    let response = egui::Frame::new()
        .fill(p.panel)
        .corner_radius(RADIUS)
        .inner_margin(egui::Margin {
            left: 18,
            right: 14,
            top: 10,
            bottom: 10,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            text(ui, body, font, p.body);
        })
        .response;
    let rect = response.rect;
    ui.painter().rect_filled(
        Rect::from_min_max(
            rect.left_top(),
            egui::pos2(rect.left() + 3.0, rect.bottom()),
        ),
        CornerRadius {
            nw: RADIUS,
            sw: RADIUS,
            ne: 0,
            se: 0,
        },
        stripe,
    );
}

/// 解説の内容。調整済みの解説があればその文を、なければ定義から分かる情報を並べる。
#[derive(Clone, Debug, Default)]
pub struct HelpContent {
    pub title: String,
    pub key: String,
    pub summary: Option<String>,
    /// 上げる・有効にしたときの影響。見出しと本文の組。
    pub higher: Option<(String, String)>,
    /// 下げる・無効にしたときの影響。見出しと本文の組。
    pub lower: Option<(String, String)>,
    pub caution: Option<(String, String)>,
    /// 解説がない項目の型、既定値、定義元などを見出しと値の組で並べる。
    pub metadata: Vec<(String, String)>,
    /// 解説がないことを伝える文。
    pub note: Option<String>,
}
impl HelpContent {
    /// 画面に出す内容を、見出しと本文の組を 1 行ずつ並べた文字列にする。
    pub fn plain_text(&self) -> String {
        let mut lines = vec![self.title.clone(), self.key.clone()];
        lines.extend(self.summary.clone());
        for (label, body) in [&self.higher, &self.lower, &self.caution]
            .into_iter()
            .flatten()
        {
            lines.push(format!("{label}: {body}"));
        }
        for (label, value) in &self.metadata {
            lines.push(format!("{label}: {value}"));
        }
        lines.extend(self.note.clone());
        lines.join("\n")
    }
}

struct HelpText {
    offset: egui::Pos2,
    galley: Arc<Galley>,
    color: Color32,
}

fn help_line(
    painter: &egui::Painter,
    lines: &mut Vec<HelpText>,
    text: &str,
    font: FontId,
    color: Color32,
    offset: egui::Pos2,
    width: f32,
) -> f32 {
    let galley = painter.layout(text.to_owned(), font, color, width.max(1.0));
    let height = galley.size().y;
    lines.push(HelpText {
        offset,
        galley,
        color,
    });
    height
}

/// 当たり判定を登録せずに解説カードを描画し、クリックとホバーを下の操作部品へ通す。
pub fn paint_help_card(
    ctx: &egui::Context,
    p: &ThemePalette,
    anchor: Rect,
    content: &HelpContent,
) -> Rect {
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Tooltip,
        Id::new("help-hover-card"),
    ));
    let screen = ctx.screen_rect().shrink(16.0);
    let width = 480.0_f32.min((ctx.screen_rect().width() - 32.0).max(0.0));
    let inner = (width - 32.0).max(1.0);
    let mut lines = Vec::new();
    let mut stripes = Vec::new();
    let mut divider = None;
    let mut y = 16.0;
    y += help_line(
        &painter,
        &mut lines,
        &content.title,
        theme::body(),
        p.body,
        egui::pos2(16.0, y),
        inner,
    );
    y += 4.0;
    y += help_line(
        &painter,
        &mut lines,
        &content.key,
        theme::mono_small(),
        p.muted,
        egui::pos2(16.0, y),
        inner,
    );
    if let Some(summary) = &content.summary {
        y += 10.0;
        y += help_line(
            &painter,
            &mut lines,
            summary,
            theme::body(),
            p.body,
            egui::pos2(16.0, y),
            inner,
        );
    }
    let has_guidance =
        content.higher.is_some() || content.lower.is_some() || content.caution.is_some();
    if has_guidance || !content.metadata.is_empty() {
        y += 12.0;
        divider = Some(y);
        y += 13.0;
    }
    for (block, stripe_color) in [
        (&content.higher, p.crimson_tint),
        (&content.lower, p.muted),
        (&content.caution, p.warning),
    ] {
        if let Some((label, body)) = block {
            let top = y;
            let text_width = (inner - 14.0).max(1.0);
            y += help_line(
                &painter,
                &mut lines,
                label,
                theme::caption(),
                p.muted,
                egui::pos2(30.0, y),
                text_width,
            );
            y += 4.0;
            y += help_line(
                &painter,
                &mut lines,
                body,
                theme::body(),
                p.body,
                egui::pos2(30.0, y),
                text_width,
            );
            stripes.push((top, y, stripe_color));
            y += 10.0;
        }
    }
    if !content.metadata.is_empty() {
        let label_width = (inner * 0.34).max(1.0);
        let value_x = 16.0 + label_width + 16.0;
        let value_width = (inner - label_width - 16.0).max(1.0);
        for (label, value) in &content.metadata {
            let label_height = help_line(
                &painter,
                &mut lines,
                label,
                theme::caption(),
                p.muted,
                egui::pos2(16.0, y),
                label_width,
            );
            let value_height = help_line(
                &painter,
                &mut lines,
                value,
                theme::mono_small(),
                p.body,
                egui::pos2(value_x, y),
                value_width,
            );
            y += label_height.max(value_height) + 6.0;
        }
    }
    if let Some(note) = &content.note {
        y += 4.0;
        y += help_line(
            &painter,
            &mut lines,
            note,
            theme::caption(),
            p.muted,
            egui::pos2(16.0, y),
            inner,
        );
    }
    let height = y + 16.0;
    let left = anchor
        .left()
        .clamp(screen.left(), (screen.right() - width).max(screen.left()));
    let below = anchor.bottom() + 6.0;
    let above = anchor.top() - 6.0 - height;
    let top = if below + height <= screen.bottom() {
        below
    } else if above >= screen.top() {
        above
    } else {
        below.clamp(screen.top(), (screen.bottom() - height).max(screen.top()))
    };
    let rect = Rect::from_min_size(egui::pos2(left, top), egui::vec2(width, height));
    painter.add(
        ctx.style()
            .visuals
            .popup_shadow
            .as_shape(rect, CornerRadius::same(6)),
    );
    painter.rect(
        rect,
        CornerRadius::same(6),
        p.elevated,
        Stroke::new(1.0_f32, p.border),
        StrokeKind::Inside,
    );
    if let Some(divider_y) = divider {
        painter.hline(
            (left + 16.0)..=(rect.right() - 16.0),
            top + divider_y,
            Stroke::new(1.0_f32, p.border),
        );
    }
    for (stripe_top, stripe_bottom, color) in stripes {
        painter.rect_filled(
            Rect::from_min_max(
                egui::pos2(left + 16.0, top + stripe_top),
                egui::pos2(left + 18.0, top + stripe_bottom),
            ),
            0.0,
            color,
        );
    }
    for line in lines {
        painter.galley(
            egui::pos2(left + line.offset.x, top + line.offset.y),
            line.galley,
            line.color,
        );
    }
    rect
}

/// 解説を描く。`with_title` が偽のときは表示名とキーを省く（編集ダイアログ用）。
pub fn help_body(ui: &mut Ui, p: &ThemePalette, content: &HelpContent, with_title: bool) {
    ui.spacing_mut().item_spacing.y = 10.0;
    if with_title {
        ui.spacing_mut().item_spacing.y = 4.0;
        text(ui, &content.title, theme::body(), p.body);
        text(ui, &content.key, theme::mono_small(), p.muted);
        ui.spacing_mut().item_spacing.y = 10.0;
    }
    if let Some(summary) = &content.summary {
        text(ui, summary, theme::body(), p.body);
    }
    let has_guidance = content.higher.is_some() || content.lower.is_some();
    if (with_title || content.summary.is_some()) && (has_guidance || !content.metadata.is_empty()) {
        ui.add_space(2.0);
        hairline(ui, p);
        ui.add_space(2.0);
    }
    if let Some((label, body)) = &content.higher {
        stripe_block(ui, p, p.crimson_tint, label, body);
    }
    if let Some((label, body)) = &content.lower {
        stripe_block(ui, p, p.muted, label, body);
    }
    if let Some((label, body)) = &content.caution {
        stripe_block(ui, p, p.warning, label, body);
    }
    if !content.metadata.is_empty() {
        egui::Grid::new(ui.id().with("help-metadata"))
            .num_columns(2)
            .spacing(egui::vec2(16.0, 6.0))
            .show(ui, |ui| {
                for (label, value) in &content.metadata {
                    ui.label(
                        egui::RichText::new(label)
                            .font(theme::caption())
                            .color(p.muted),
                    );
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(value)
                                .font(theme::mono_small())
                                .color(p.body),
                        )
                        .wrap(),
                    );
                    ui.end_row();
                }
            });
    }
    if let Some(note) = &content.note {
        text(ui, note, theme::caption(), p.muted);
    }
}

/// 表の 1 行を、左の見出し列、中央の値の列、右の操作列に分けて描く。
///
/// 右側の 2 列は行の幅から先に確保するため、見出しが長くても操作ボタンの位置は動かない。
/// 画面外の行は前回の高さだけ場所を取り、中身の配置を省く。
/// 戻り値は見出しと値の範囲のホバー判定で、ホバー詳細の表示に使う。
pub fn table_row(
    ui: &mut Ui,
    p: &ThemePalette,
    id: Id,
    label: impl FnOnce(&mut Ui),
    value: impl FnOnce(&mut Ui, Rect),
    actions: impl FnOnce(&mut Ui),
) -> Option<Response> {
    let width = ui.available_width();
    let top = ui.cursor().min;
    let height_id = id.with("row-height");
    if let Some(height) = ui.ctx().data(|data| data.get_temp::<f32>(height_id)) {
        let rect = Rect::from_min_size(top, egui::vec2(width, height));
        if !ui.is_rect_visible(rect) {
            ui.advance_cursor_after_rect(rect);
            return None;
        }
    }
    let wash = ui.painter().add(egui::Shape::Noop);
    let right = top.x + width;
    let actions_left = right - ACTION_W;
    let value_right = actions_left - COLUMN_GAP;
    let value_left = value_right - VALUE_W;
    let label_right = (value_left - 24.0).max(top.x + ROW_PAD_X + 120.0);
    let label_rect = Rect::from_min_max(
        egui::pos2(top.x + ROW_PAD_X, top.y + ROW_PAD_Y),
        egui::pos2(label_right, top.y + ROW_PAD_Y + 10_000.0),
    );
    let mut label_ui = ui.new_child(
        UiBuilder::new()
            .id_salt(id.with("label"))
            .max_rect(label_rect)
            .layout(Layout::top_down(Align::Min)),
    );
    label_ui.spacing_mut().item_spacing.y = 4.0;
    label(&mut label_ui);
    let label_height = label_ui.min_rect().height();
    let height = label_height.max(HIT) + ROW_PAD_Y * 2.0;
    let row = Rect::from_min_size(top, egui::vec2(width, height));
    let value_rect = Rect::from_min_max(
        egui::pos2(value_left, row.top() + ROW_PAD_Y),
        egui::pos2(value_right, row.bottom() - ROW_PAD_Y),
    );
    value(ui, value_rect);
    let actions_rect = Rect::from_min_size(
        egui::pos2(actions_left, row.center().y - HIT / 2.0),
        egui::vec2(ACTION_W, HIT),
    );
    let mut actions_ui = ui.new_child(
        UiBuilder::new()
            .id_salt(id.with("actions"))
            .max_rect(actions_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    actions_ui.spacing_mut().item_spacing.x = ACTION_W - EDIT_W - RESET_W;
    actions(&mut actions_ui);
    // ホバー詳細の判定は見出しと値の列だけに置く。操作の列に重ねると、後から登録した判定が
    // 編集ボタンや初期値ボタンの上に乗り、ボタンを指していても行のホバー詳細が出てしまう。
    let info_rect = Rect::from_min_max(row.min, egui::pos2(actions_left - 4.0, row.max.y));
    let response = ui.interact(info_rect, id.with("detail"), Sense::hover());
    // 行全体には判定を作らず、カーソルだけを行の下へ進める。
    ui.advance_cursor_after_rect(row);
    if ui.rect_contains_pointer(row) {
        ui.painter().set(
            wash,
            egui::Shape::rect_filled(row, CornerRadius::same(RADIUS), p.hover),
        );
    }
    ui.painter().hline(
        row.x_range(),
        row.bottom() - 0.5,
        Stroke::new(1.0_f32, p.border),
    );
    ui.ctx()
        .data_mut(|data| data.insert_temp(height_id, height));
    Some(response)
}

/// 値の列に、等幅の数字を右寄せで置く。収まらない場合は末尾を省略する。
pub fn value_cell(ui: &Ui, rect: Rect, value: &str, color: Color32) {
    let galley = elided(ui, value, theme::mono(), color, rect.width());
    let pos = egui::pos2(
        rect.right() - galley.size().x,
        rect.center().y - galley.size().y / 2.0,
    );
    ui.painter().galley(pos, galley, color);
}

/// 表の見出し行の下などに使う、控えめな小見出し。
pub fn section_label(ui: &mut Ui, p: &ThemePalette, label: &str) {
    ui.add_space(8.0);
    text(ui, label, theme::caption(), p.muted);
}

/// 等幅の文字を枠の中に並べる。ログや設定スクリプトの表示に使う。
pub fn code_box(ui: &mut Ui, p: &ThemePalette, id_salt: &str, body: &str, max_height: f32) {
    egui::Frame::new()
        .fill(p.panel)
        .stroke(Stroke::new(1.0_f32, p.border))
        .corner_radius(RADIUS)
        .inner_margin(egui::Margin::same(14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::ScrollArea::both()
                .id_salt(id_salt)
                .drag_to_scroll(false)
                .max_height(max_height)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(body)
                                .font(theme::mono_small())
                                .color(p.body),
                        )
                        .extend(),
                    );
                });
        });
}
