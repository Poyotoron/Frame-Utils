//! 配色、文字の大きさ、余白などの見た目の基準をまとめる。

use egui::{Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Shadow, Stroke};
use fu_core::i18n::ThemeChoice;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ThemeMode {
    Dark,
    Light,
}
impl From<ThemeChoice> for ThemeMode {
    fn from(value: ThemeChoice) -> Self {
        match value {
            ThemeChoice::Dark => Self::Dark,
            ThemeChoice::Light => Self::Light,
        }
    }
}
impl From<ThemeMode> for ThemeChoice {
    fn from(value: ThemeMode) -> Self {
        match value {
            ThemeMode::Dark => Self::Dark,
            ThemeMode::Light => Self::Light,
        }
    }
}

/// 画面全体で使う色。`background` は最下層の地、`panel` はナビゲーションなどの面、
/// `elevated` はホバー詳細とダイアログの面に使う。
#[derive(Clone, Copy, Debug)]
pub struct ThemePalette {
    pub background: Color32,
    pub panel: Color32,
    pub hover: Color32,
    pub elevated: Color32,
    pub border: Color32,
    pub border_strong: Color32,
    pub body: Color32,
    pub muted: Color32,
    pub accent: Color32,
    pub accent_text: Color32,
    pub accent_wash: Color32,
    pub crimson_tint: Color32,
    pub warning: Color32,
    pub error: Color32,
    pub destructive: Color32,
    pub backdrop: Color32,
    /// スクロールバーの溝。
    pub scroll_track: Color32,
    /// スクロールバーのつまみ。溝とのコントラスト比を 3:1 以上にする。
    pub scroll_handle: Color32,
    /// ポインターを重ねたときのつまみ。
    pub scroll_handle_hover: Color32,
    /// ポインターを重ねた部品の文字色。`scroll_handle_hover` の上でも 4.5:1 以上で読める色にする。
    pub hover_text: Color32,
}
impl ThemePalette {
    /// ダークテーマとライトテーマそれぞれの配色を返す。
    pub fn for_mode(mode: ThemeMode) -> Self {
        match mode {
            ThemeMode::Dark => Self {
                background: Color32::from_rgb(0x0E, 0x10, 0x15),
                panel: Color32::from_rgb(0x14, 0x17, 0x1F),
                hover: Color32::from_rgb(0x1B, 0x1F, 0x2A),
                elevated: Color32::from_rgb(0x18, 0x1C, 0x25),
                border: Color32::from_rgb(0x25, 0x2A, 0x38),
                border_strong: Color32::from_rgb(0x62, 0x6B, 0x83),
                body: Color32::from_rgb(0xF2, 0xF4, 0xF8),
                muted: Color32::from_rgb(0x9B, 0xA4, 0xB5),
                accent: Color32::from_rgb(0xDC, 0x14, 0x3C),
                accent_text: Color32::WHITE,
                accent_wash: Color32::from_rgb(0x2C, 0x17, 0x23),
                crimson_tint: Color32::from_rgb(0xFF, 0x7E, 0x9A),
                warning: Color32::from_rgb(0xF0, 0xB4, 0x4C),
                error: Color32::from_rgb(0xFF, 0x6B, 0x81),
                destructive: Color32::from_rgb(0xB8, 0x4A, 0x12),
                backdrop: Color32::from_black_alpha(150),
                scroll_track: Color32::from_rgb(0x16, 0x1A, 0x24),
                scroll_handle: Color32::from_rgb(0x62, 0x6B, 0x83),
                scroll_handle_hover: Color32::from_rgb(0x69, 0x73, 0x89),
                hover_text: Color32::WHITE,
            },
            ThemeMode::Light => Self {
                background: Color32::from_rgb(0xF5, 0xF6, 0xF8),
                panel: Color32::WHITE,
                hover: Color32::from_rgb(0xED, 0xF0, 0xF5),
                elevated: Color32::WHITE,
                border: Color32::from_rgb(0xDC, 0xE0, 0xE8),
                border_strong: Color32::from_rgb(0x7E, 0x87, 0x99),
                body: Color32::from_rgb(0x17, 0x19, 0x20),
                muted: Color32::from_rgb(0x56, 0x5F, 0x73),
                accent: Color32::from_rgb(0xDC, 0x14, 0x3C),
                accent_text: Color32::WHITE,
                accent_wash: Color32::from_rgb(0xFD, 0xEF, 0xF1),
                crimson_tint: Color32::from_rgb(0x97, 0x09, 0x2C),
                warning: Color32::from_rgb(0x8A, 0x5A, 0x00),
                error: Color32::from_rgb(0xB0, 0x00, 0x20),
                destructive: Color32::from_rgb(0x9A, 0x34, 0x12),
                backdrop: Color32::from_black_alpha(90),
                scroll_track: Color32::from_rgb(0xE4, 0xE8, 0xF0),
                scroll_handle: Color32::from_rgb(0x78, 0x82, 0x9A),
                scroll_handle_hover: Color32::from_rgb(0x6F, 0x78, 0x8B),
                hover_text: Color32::BLACK,
            },
        }
    }
    /// 選んだ配色と、VR で読みやすい文字の大きさや余白を現在の画面に適用する。
    pub fn apply(self, ctx: &egui::Context, mode: ThemeMode) {
        let mut visuals = if mode == ThemeMode::Dark {
            egui::Visuals::dark()
        } else {
            egui::Visuals::light()
        };
        ctx.set_theme(match mode {
            ThemeMode::Dark => egui::Theme::Dark,
            ThemeMode::Light => egui::Theme::Light,
        });
        let radius = CornerRadius::same(RADIUS);
        visuals.panel_fill = self.background;
        visuals.window_fill = self.elevated;
        visuals.window_stroke = Stroke::new(1.0_f32, self.border);
        visuals.window_corner_radius = CornerRadius::same(6);
        visuals.menu_corner_radius = CornerRadius::same(6);
        let shadow = Shadow {
            offset: [0, 8],
            blur: 24,
            spread: 0,
            color: if mode == ThemeMode::Dark {
                Color32::from_black_alpha(110)
            } else {
                Color32::from_black_alpha(28)
            },
        };
        visuals.popup_shadow = shadow;
        visuals.window_shadow = shadow;
        // スクロールバーの溝の色。画面の地と見分けられるよう、少しだけ明度を変える。
        visuals.extreme_bg_color = self.scroll_track;
        visuals.faint_bg_color = self.panel;
        visuals.code_bg_color = self.panel;
        visuals.override_text_color = None;
        visuals.warn_fg_color = self.warning;
        visuals.error_fg_color = self.error;
        visuals.hyperlink_color = self.crimson_tint;
        visuals.text_cursor.stroke = Stroke::new(2.0_f32, self.body);
        visuals.selection.bg_fill = self.accent;
        visuals.selection.stroke = Stroke::new(1.0_f32, self.accent_text);
        let widgets = &mut visuals.widgets;
        // weak_bg_fill はボタンなどの面、bg_fill はスクロールバーのつまみに使われる。
        // つまみは溝との差を、文字は面との差をそれぞれ確保するため、2 つを分けて指定する。
        for (state, weak_fill, fill, stroke, text) in [
            (
                &mut widgets.noninteractive,
                self.panel,
                self.panel,
                self.border,
                self.body,
            ),
            (
                &mut widgets.inactive,
                self.panel,
                self.scroll_handle,
                self.border_strong,
                self.body,
            ),
            (
                &mut widgets.hovered,
                self.hover,
                self.scroll_handle_hover,
                self.muted,
                self.hover_text,
            ),
            (
                &mut widgets.active,
                self.accent,
                self.accent,
                self.accent,
                self.accent_text,
            ),
            (
                &mut widgets.open,
                self.hover,
                self.hover,
                self.border_strong,
                self.body,
            ),
        ] {
            state.bg_fill = fill;
            state.weak_bg_fill = weak_fill;
            state.bg_stroke = Stroke::new(1.0_f32, stroke);
            state.fg_stroke = Stroke::new(1.0_f32, text);
            state.corner_radius = radius;
            state.expansion = 0.0;
        }
        ctx.set_visuals(visuals);
    }
}

/// 角の丸み。面ごとに使い分けず、操作部品はすべてこの値にそろえる。
pub const RADIUS: u8 = 5;
/// 操作部品の最小の高さ。コントローラーで押しやすい大きさにする。
pub const HIT: f32 = 64.0;

pub fn heading() -> FontId {
    FontId::proportional(28.0)
}
pub fn title() -> FontId {
    FontId::proportional(24.0)
}
pub fn body() -> FontId {
    FontId::proportional(22.0)
}
pub fn caption() -> FontId {
    FontId::proportional(18.0)
}
pub fn small() -> FontId {
    FontId::proportional(16.0)
}
pub fn mono() -> FontId {
    FontId::monospace(19.0)
}
pub fn mono_small() -> FontId {
    FontId::monospace(16.0)
}
pub fn mono_large() -> FontId {
    FontId::monospace(40.0)
}

/// 文字、余白、スクロールバー、ホバー詳細の出方を VR 向けに設定する。
pub fn install_style(ctx: &egui::Context) {
    ctx.all_styles_mut(|style| {
        style.spacing.item_spacing = egui::vec2(12.0, 12.0);
        style.spacing.button_padding = egui::vec2(20.0, 12.0);
        style.spacing.interact_size = egui::vec2(HIT, HIT);
        style.spacing.menu_margin = egui::Margin::same(16);
        style.spacing.window_margin = egui::Margin::same(24);
        style.spacing.tooltip_width = 480.0;
        style.spacing.combo_height = 520.0;
        style.spacing.icon_width = 22.0;
        style.spacing.icon_width_inner = 12.0;
        // スクロールバーは専用の幅を確保し、右端の操作ボタンに重ならないようにする。
        // つまみは widgets.*.bg_fill で塗り、溝（extreme_bg_color）との差で見分けられるようにする。
        style.spacing.scroll = egui::style::ScrollStyle {
            floating: false,
            bar_width: 18.0,
            handle_min_length: 56.0,
            bar_inner_margin: 6.0,
            bar_outer_margin: 2.0,
            foreground_color: false,
            ..egui::style::ScrollStyle::solid()
        };
        // VR のポインターは静止しにくいため、動いていてもホバー詳細を出す。
        // 待ち時間は短くし、ポインターを向けてすぐに詳細が出るようにする。
        style.interaction.show_tooltips_only_when_still = false;
        style.interaction.tooltip_delay = 0.08;
        style.interaction.selectable_labels = false;
        for (text_style, font) in [
            (egui::TextStyle::Heading, heading()),
            (egui::TextStyle::Body, body()),
            (egui::TextStyle::Button, body()),
            (egui::TextStyle::Monospace, mono()),
            (egui::TextStyle::Small, small()),
        ] {
            style.text_styles.insert(text_style, font);
        }
    });
    // VR のポインターは押す間にも少し揺れ、トリガーを押している時間も長くなりやすい。
    // 1 回の押下がドラッグや長押しと判定されてクリックを取りこぼさないよう、許容幅を広げる。
    ctx.options_mut(|options| {
        options.input_options.max_click_dist = CLICK_SLOP;
        options.input_options.max_click_duration = CLICK_MAX_SECONDS;
    });
}

/// クリックとみなす、押してから離すまでのポインターの移動量の上限（ポイント）。
pub const CLICK_SLOP: f32 = 64.0;
/// クリックとみなす、押してから離すまでの時間の上限（秒）。
pub const CLICK_MAX_SECONDS: f64 = 2.0;

/// 本文は M PLUS 1p、キーと数値は等幅の Hack（日本語は M PLUS 1p で補う）で表示する。
pub fn register_font(ctx: &egui::Context) {
    static FONT: &[u8] = include_bytes!("../../../assets/fonts/MPLUS1p-Regular.ttf");
    let mut fonts = FontDefinitions::default();
    fonts
        .font_data
        .insert("mplus".into(), FontData::from_static(FONT).into());
    fonts
        .families
        .entry(FontFamily::Proportional)
        .or_default()
        .insert(0, "mplus".into());
    fonts
        .families
        .entry(FontFamily::Monospace)
        .or_default()
        .push("mplus".into());
    ctx.set_fonts(fonts);
}

/// WCAG 2.x の相対輝度から 2 色のコントラスト比を求める。
pub fn contrast_ratio(a: Color32, b: Color32) -> f64 {
    fn luminance(c: Color32) -> f64 {
        let channels = [c.r(), c.g(), c.b()].map(|channel| {
            let value = channel as f64 / 255.0;
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        });
        0.2126 * channels[0] + 0.7152 * channels[1] + 0.0722 * channels[2]
    }
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}
