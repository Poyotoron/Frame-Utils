#![forbid(unsafe_code)]

use fu_core::{
    i18n::{AppConfig, Language},
    schema::Schema,
    traits::{SettingsBackend, SystemBackend},
};
use fu_ui::{AppUi, ScreenData, ThemeMode};
use std::path::PathBuf;

struct DesktopApp {
    ui: AppUi,
}
impl eframe::App for DesktopApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.ui.show(ctx);
        if self.ui.exit_requested() {
            // 終了前に、確定していない一時変更を元に戻す。
            self.ui.dashboard_hidden();
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "起動時に画面へ渡す状態を明示する"
)]
pub fn run(
    backend: Box<dyn SettingsBackend>,
    schema: Schema,
    config_path: PathBuf,
    config: AppConfig,
    language: Language,
    theme: ThemeMode,
    banner: Option<String>,
    data: ScreenData,
    system_backend: Box<dyn SystemBackend>,
) -> anyhow::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1600.0, 1000.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Poyo's Frame Utils",
        options,
        Box::new(move |cc| {
            let mut ui = AppUi::new(
                &cc.egui_ctx,
                backend,
                schema,
                config_path,
                config,
                language,
                theme,
            );
            ui.banner = banner;
            ui.data = data;
            ui.attach_system(system_backend);
            Ok(Box::new(DesktopApp { ui }))
        }),
    )
    .map_err(|error| anyhow::anyhow!("desktop host failed: {error}"))
}
