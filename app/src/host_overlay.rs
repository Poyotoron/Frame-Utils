//! 非表示 GL ウィンドウ内で画面を描画し、OpenVR へ送信する。

use fu_core::{
    i18n::{AppConfig, Language},
    schema::Schema,
    traits::{OverlayBackend, OverlayEvent, OverlayFrame, SystemBackend},
};
use fu_openvr::SharedOpenVr;
use fu_ui::{AppUi, ScreenData, ThemeMode};
use glow::HasContext;
use glutin::{
    config::ConfigTemplateBuilder,
    context::{ContextAttributesBuilder, PossiblyCurrentContext},
    display::GetGlDisplay,
    prelude::*,
    surface::{Surface, SurfaceAttributesBuilder, WindowSurface},
};
use raw_window_handle::HasWindowHandle;
use std::{
    ffi::CString,
    num::NonZeroU32,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use winit::{
    event::Event,
    event_loop::{ControlFlow, EventLoop},
    window::{Window, WindowAttributes},
};

/// 2.5 m 幅のダッシュボードで文字が粗くならないよう、16:10 の比率のまま解像度を上げる。
const SIZE: (u32, u32) = (1600, 1000);
/// OpenVR のスクロール量は 1 前後の小さな値のため、egui のポイント単位へ拡大する。
const SCROLL_POINTS_PER_UNIT: f32 = 280.0;
/// 表示中はポインターとスクロールへの応答を約 60 Hz で確認する。
const VISIBLE_POLL_INTERVAL: Duration = Duration::from_millis(16);
/// 非表示の間は負荷を抑えるため確認の間隔を広げる。
const HIDDEN_POLL_INTERVAL: Duration = Duration::from_millis(100);

trait OverlayRenderer {
    fn paint(
        &mut self,
        context: &egui::Context,
        ui: &mut AppUi,
        input: egui::RawInput,
        overlay: &mut dyn OverlayBackend,
    ) -> anyhow::Result<()>;
    fn keyboard_closed(&mut self);
}

struct TickState {
    pointer: egui::Pos2,
    pending_input: Vec<egui::Event>,
    last_render: Instant,
    last_visible: bool,
}

fn tick(
    renderer: &mut dyn OverlayRenderer,
    overlay: &mut dyn OverlayBackend,
    context: &egui::Context,
    ui: &mut AppUi,
    state: &mut TickState,
    now: Instant,
) -> anyhow::Result<bool> {
    let events = overlay.poll_events();
    state
        .pending_input
        .extend(map_events(&events, &mut state.pointer));
    if events.iter().any(|event| {
        matches!(
            event,
            OverlayEvent::KeyboardClosed | OverlayEvent::KeyboardDone
        )
    }) {
        renderer.keyboard_closed();
    }
    if events.contains(&OverlayEvent::Quit) {
        ui.dashboard_hidden();
        // ProcessQuit などで応答に失敗しても、終了処理は止めない。
        let _ = overlay.acknowledge_quit();
        return Ok(true);
    }
    if ui.exit_requested() {
        ui.dashboard_hidden();
        return Ok(true);
    }
    let visible = overlay.is_dashboard_visible();
    ui.set_dashboard_visible(visible);
    if state.last_visible && !visible {
        ui.dashboard_hidden();
    }
    let visibility_changed = visible != state.last_visible;
    state.last_visible = visible;
    let worker_changed = ui.poll_worker();
    if should_render(
        visible,
        !state.pending_input.is_empty()
            || !events.is_empty()
            || visibility_changed
            || worker_changed,
        state.last_render,
        now,
    ) {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(SIZE.0 as f32, SIZE.1 as f32),
            )),
            events: std::mem::take(&mut state.pending_input),
            ..Default::default()
        };
        renderer.paint(context, ui, input, overlay)?;
        state.last_render = now;
        if ui.exit_requested() {
            // 終了ボタンが押されたフレームのうちに終了する。OpenVr の破棄で VR_Shutdown が呼ばれ、オーバーレイも消える。
            ui.dashboard_hidden();
            return Ok(true);
        }
    }
    Ok(false)
}

struct GlHost {
    _window: Window,
    _context: PossiblyCurrentContext,
    _surface: Surface<WindowSurface>,
    gl: Arc<glow::Context>,
    painter: egui_glow::Painter,
    texture: glow::NativeTexture,
    framebuffer: glow::NativeFramebuffer,
    keyboard_open: bool,
    rgba_fallback: bool,
}
impl GlHost {
    fn create(event_loop: &EventLoop<()>) -> anyhow::Result<Self> {
        let attributes = WindowAttributes::default()
            .with_title("Poyo's Frame Utils")
            .with_visible(false)
            .with_inner_size(winit::dpi::PhysicalSize::new(SIZE.0, SIZE.1));
        let template = ConfigTemplateBuilder::new().with_alpha_size(8);
        let display = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            glutin_winit::DisplayBuilder::new()
                .with_window_attributes(Some(attributes))
                .build(event_loop, template, |mut configs| {
                    configs.next().expect("GL configuration list is empty")
                })
        }))
        .map_err(|_| anyhow::anyhow!("GL configuration unavailable"))?;
        let (window, config) = display.map_err(|error| anyhow::anyhow!("GL display: {error}"))?;
        let window = window.ok_or_else(|| anyhow::anyhow!("hidden GL window unavailable"))?;
        let handle = window.window_handle()?.as_raw();
        let display = config.display();
        let attributes = ContextAttributesBuilder::new().build(Some(handle));
        // SAFETY: config とウィンドウハンドルは同じディスプレイに属し、呼び出しの間は有効である。
        let context = unsafe { display.create_context(&config, &attributes)? };
        let size = SurfaceAttributesBuilder::<WindowSurface>::new().build(
            handle,
            NonZeroU32::new(SIZE.0).unwrap(),
            NonZeroU32::new(SIZE.1).unwrap(),
        );
        // SAFETY: ウィンドウと config は同じディスプレイに属し、呼び出しの間は有効である。
        let surface = unsafe { display.create_window_surface(&config, &size)? };
        let context = context.make_current(&surface)?;
        // SAFETY: GL コンテキストはカレントであり、読み込んだ関数はコンテキストが存続する間だけ使う。
        let gl = Arc::new(unsafe {
            glow::Context::from_loader_function(|symbol| {
                display.get_proc_address(&CString::new(symbol).expect("GL symbol has no NUL"))
            })
        });
        let painter = egui_glow::Painter::new(gl.clone(), "", None, false)
            .map_err(|error| anyhow::anyhow!("egui GL initialization: {error}"))?;
        // SAFETY: GL コンテキストはカレントであり、生成したテクスチャと FBO は GlHost が保持する。
        let (texture, framebuffer) = unsafe {
            let texture = gl
                .create_texture()
                .map_err(|error| anyhow::anyhow!("texture: {error}"))?;
            gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_MIN_FILTER,
                glow::LINEAR as i32,
            );
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_MAG_FILTER,
                glow::LINEAR as i32,
            );
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::RGBA8 as i32,
                SIZE.0 as i32,
                SIZE.1 as i32,
                0,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(None),
            );
            let framebuffer = gl
                .create_framebuffer()
                .map_err(|error| anyhow::anyhow!("framebuffer: {error}"))?;
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(framebuffer));
            gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(texture),
                0,
            );
            if gl.check_framebuffer_status(glow::FRAMEBUFFER) != glow::FRAMEBUFFER_COMPLETE {
                anyhow::bail!("offscreen framebuffer incomplete");
            }
            (texture, framebuffer)
        };
        Ok(Self {
            _window: window,
            _context: context,
            _surface: surface,
            gl,
            painter,
            texture,
            framebuffer,
            keyboard_open: false,
            rgba_fallback: false,
        })
    }
    fn paint(
        &mut self,
        context: &egui::Context,
        ui: &mut AppUi,
        input: egui::RawInput,
        overlay: &mut dyn OverlayBackend,
    ) -> anyhow::Result<()> {
        let output = context.run(input, |context| ui.show(context));
        if context.wants_keyboard_input() && !self.keyboard_open {
            match overlay.show_keyboard("", 256) {
                Ok(()) => self.keyboard_open = true,
                Err(error) => ui.banner = Some(error.to_string()),
            }
        } else if !context.wants_keyboard_input() {
            self.keyboard_open = false;
        }
        let shapes = context.tessellate(output.shapes, output.pixels_per_point);
        // SAFETY: GL コンテキストはカレントであり、FBO とテクスチャは GlHost が保持する。
        unsafe {
            self.gl
                .bind_framebuffer(glow::FRAMEBUFFER, Some(self.framebuffer));
            self.gl.viewport(0, 0, SIZE.0 as i32, SIZE.1 as i32);
            self.gl.clear_color(0.08, 0.08, 0.10, 1.0);
            self.gl.clear(glow::COLOR_BUFFER_BIT);
        }
        self.painter.paint_and_update_textures(
            [SIZE.0, SIZE.1],
            output.pixels_per_point,
            &shapes,
            &output.textures_delta,
        );
        // SAFETY: GL コンテキストはカレントであり、送信前に描画を完了させる。
        unsafe {
            self.gl.flush();
        }
        if self.rgba_fallback
            || overlay
                .submit(OverlayFrame::GlTexture {
                    id: self.texture.0.get(),
                    width: SIZE.0,
                    height: SIZE.1,
                })
                .is_err()
        {
            self.rgba_fallback = true;
            let mut pixels = vec![0_u8; (SIZE.0 * SIZE.1 * 4) as usize];
            // SAFETY: GL コンテキストはカレントであり、pixels には SIZE.0 * SIZE.1 * 4 バイトの領域が確保されている。
            unsafe {
                self.gl.read_pixels(
                    0,
                    0,
                    SIZE.0 as i32,
                    SIZE.1 as i32,
                    glow::RGBA,
                    glow::UNSIGNED_BYTE,
                    glow::PixelPackData::Slice(Some(&mut pixels)),
                );
            }
            let row_len = (SIZE.0 * 4) as usize;
            for y in 0..(SIZE.1 as usize / 2) {
                let start = y * row_len;
                let opposite = (SIZE.1 as usize - 1 - y) * row_len;
                for x in 0..row_len {
                    pixels.swap(start + x, opposite + x);
                }
            }
            overlay.submit(OverlayFrame::Rgba {
                width: SIZE.0,
                height: SIZE.1,
                pixels,
            })?;
        }
        Ok(())
    }
}
impl OverlayRenderer for GlHost {
    fn paint(
        &mut self,
        context: &egui::Context,
        ui: &mut AppUi,
        input: egui::RawInput,
        overlay: &mut dyn OverlayBackend,
    ) -> anyhow::Result<()> {
        GlHost::paint(self, context, ui, input, overlay)
    }
    fn keyboard_closed(&mut self) {
        self.keyboard_open = false;
    }
}
impl Drop for GlHost {
    fn drop(&mut self) {
        self.painter.destroy();
        // SAFETY: GL コンテキストは、GlHost の各フィールドが破棄されるまでカレントのまま保たれる。
        unsafe {
            self.gl.delete_framebuffer(self.framebuffer);
            self.gl.delete_texture(self.texture);
        }
    }
}

pub fn map_events(events: &[OverlayEvent], position: &mut egui::Pos2) -> Vec<egui::Event> {
    let mut mapped = Vec::new();
    for event in events {
        match event {
            OverlayEvent::MouseMove { x, y } => {
                *position = egui::pos2(*x, SIZE.1 as f32 - *y);
                mapped.push(egui::Event::PointerMoved(*position));
            }
            OverlayEvent::ButtonDown | OverlayEvent::ButtonUp => {
                mapped.push(egui::Event::PointerButton {
                    pos: *position,
                    button: egui::PointerButton::Primary,
                    pressed: matches!(event, OverlayEvent::ButtonDown),
                    modifiers: egui::Modifiers::default(),
                })
            }
            OverlayEvent::Scroll { x, y } => mapped.push(egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(*x * SCROLL_POINTS_PER_UNIT, *y * SCROLL_POINTS_PER_UNIT),
                modifiers: egui::Modifiers::default(),
            }),
            OverlayEvent::KeyboardCharInput(text) => mapped.push(egui::Event::Text(text.clone())),
            OverlayEvent::KeyboardDone => mapped.push(egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::default(),
            }),
            OverlayEvent::KeyboardClosed => {}
            OverlayEvent::Visibility(_) | OverlayEvent::Quit => {}
        }
    }
    mapped
}

/// 表示中の入力変化と定期更新の時刻から描画要否を決める。
pub fn should_render(visible: bool, dirty: bool, last: Instant, now: Instant) -> bool {
    visible && (dirty || now.duration_since(last) >= Duration::from_millis(500))
}

#[allow(deprecated)]
#[expect(
    clippy::too_many_arguments,
    reason = "起動時に画面へ渡す状態を明示する"
)]
pub fn run(
    runtime: SharedOpenVr,
    schema: Schema,
    config_path: PathBuf,
    config: AppConfig,
    language: Language,
    theme: ThemeMode,
    data: ScreenData,
    system_backend: &mut Option<Box<dyn SystemBackend>>,
) -> anyhow::Result<()> {
    let event_loop = EventLoop::new()?;
    let mut host = GlHost::create(&event_loop)?;
    // GL の準備に失敗したときは、呼び出し側がデスクトップ表示で同じ端末機能を使えるように残しておく。
    let system_backend = system_backend
        .take()
        .ok_or_else(|| anyhow::anyhow!("system backend unavailable"))?;
    let context = egui::Context::default();
    let mut ui = AppUi::new(
        &context,
        Box::new(runtime.clone()),
        schema,
        config_path,
        config,
        language,
        theme,
    );
    ui.data = data;
    ui.attach_system(system_backend);
    let mut overlay = runtime;
    overlay.create_dashboard("poyo.frameutils", "Poyo's Frame Utils", SIZE)?;
    let icon = include_bytes!("../../assets/icon.rgba");
    if let Err(error) = overlay.set_thumbnail_rgba(64, 64, icon) {
        ui.banner = Some(error.to_string());
    }
    let error = Arc::new(Mutex::new(None::<String>));
    let error_output = error.clone();
    let mut state = TickState {
        pointer: egui::Pos2::ZERO,
        pending_input: Vec::new(),
        last_render: Instant::now() - Duration::from_secs(1),
        last_visible: false,
    };
    event_loop.run(move |event, target| {
        let interval = if state.last_visible {
            VISIBLE_POLL_INTERVAL
        } else {
            HIDDEN_POLL_INTERVAL
        };
        target.set_control_flow(ControlFlow::WaitUntil(Instant::now() + interval));
        if let Event::AboutToWait = event {
            match tick(
                &mut host,
                &mut overlay,
                &context,
                &mut ui,
                &mut state,
                Instant::now(),
            ) {
                Ok(true) => target.exit(),
                Ok(false) => {}
                Err(err) => {
                    if let Ok(mut output) = error_output.lock() {
                        *output = Some(err.to_string());
                    }
                    target.exit();
                }
            }
        }
    })?;
    if let Some(error) = error.lock().ok().and_then(|mut error| error.take()) {
        anyhow::bail!("{error}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    struct TestRenderer {
        frames: usize,
        events: Vec<egui::Event>,
        keyboard_closes: usize,
    }
    impl OverlayRenderer for TestRenderer {
        fn paint(
            &mut self,
            _context: &egui::Context,
            _ui: &mut AppUi,
            input: egui::RawInput,
            overlay: &mut dyn OverlayBackend,
        ) -> anyhow::Result<()> {
            self.frames += 1;
            self.events.extend(input.events);
            overlay.submit(OverlayFrame::Rgba {
                width: 1,
                height: 1,
                pixels: vec![0; 4],
            })?;
            Ok(())
        }
        fn keyboard_closed(&mut self) {
            self.keyboard_closes += 1;
        }
    }
    #[test]
    fn mock_host_drains_input_renders_only_when_visible_and_quits_promptly() {
        let context = egui::Context::default();
        let mut ui = AppUi::new(
            &context,
            Box::new(fu_mock::MockSettings::default()),
            Schema::default(),
            PathBuf::from("config.toml"),
            AppConfig::default(),
            Language::En,
            ThemeMode::Dark,
        );
        let mut overlay = fu_mock::MockOverlay::default();
        let mut renderer = TestRenderer {
            frames: 0,
            events: Vec::new(),
            keyboard_closes: 0,
        };
        let now = Instant::now();
        let mut state = TickState {
            pointer: egui::Pos2::ZERO,
            pending_input: Vec::new(),
            last_render: now - Duration::from_secs(1),
            last_visible: false,
        };
        overlay.events.extend([
            OverlayEvent::MouseMove { x: 12.0, y: 24.0 },
            OverlayEvent::ButtonDown,
            OverlayEvent::Scroll { x: 0.0, y: 2.0 },
            OverlayEvent::KeyboardCharInput("a".into()),
        ]);
        assert!(!tick(
            &mut renderer,
            &mut overlay,
            &context,
            &mut ui,
            &mut state,
            now
        )
        .unwrap());
        assert_eq!(renderer.frames, 1);
        assert_eq!(state.pointer, egui::pos2(12.0, SIZE.1 as f32 - 24.0));
        assert_eq!(renderer.events.len(), 4);
        assert!(!tick(
            &mut renderer,
            &mut overlay,
            &context,
            &mut ui,
            &mut state,
            now + Duration::from_millis(1)
        )
        .unwrap());
        assert_eq!(renderer.frames, 1);
        overlay.visible = false;
        overlay
            .events
            .push_back(OverlayEvent::Scroll { x: 0.0, y: 1.0 });
        assert!(!tick(
            &mut renderer,
            &mut overlay,
            &context,
            &mut ui,
            &mut state,
            now + Duration::from_millis(2)
        )
        .unwrap());
        assert_eq!(renderer.frames, 1);
        assert_eq!(state.pending_input.len(), 1);
        overlay.visible = true;
        assert!(!tick(
            &mut renderer,
            &mut overlay,
            &context,
            &mut ui,
            &mut state,
            now + Duration::from_millis(3)
        )
        .unwrap());
        assert_eq!(renderer.frames, 2);
        assert_eq!(renderer.events.len(), 5);
        overlay.visible = false;
        overlay.events.push_back(OverlayEvent::Quit);
        let start = Instant::now();
        assert!(tick(
            &mut renderer,
            &mut overlay,
            &context,
            &mut ui,
            &mut state,
            now + Duration::from_millis(4)
        )
        .unwrap());
        assert!(start.elapsed() < Duration::from_secs(2));
        assert_eq!(overlay.counters.lock().unwrap().quit_acknowledgements, 1);
    }
    struct ExitClickRenderer;
    impl OverlayRenderer for ExitClickRenderer {
        fn paint(
            &mut self,
            _context: &egui::Context,
            ui: &mut AppUi,
            _input: egui::RawInput,
            _overlay: &mut dyn OverlayBackend,
        ) -> anyhow::Result<()> {
            // 描画中に終了ボタンが押された場合を再現する。
            ui.request_exit();
            Ok(())
        }
        fn keyboard_closed(&mut self) {}
    }
    fn exit_test_ui(context: &egui::Context) -> AppUi {
        AppUi::new(
            context,
            Box::new(fu_mock::MockSettings::default()),
            Schema::default(),
            PathBuf::from("config.toml"),
            AppConfig::default(),
            Language::En,
            ThemeMode::Dark,
        )
    }
    fn exit_test_state(now: Instant) -> TickState {
        TickState {
            pointer: egui::Pos2::ZERO,
            pending_input: Vec::new(),
            last_render: now - Duration::from_secs(1),
            last_visible: false,
        }
    }
    #[test]
    fn exit_request_makes_tick_exit() {
        let context = egui::Context::default();
        let now = Instant::now();
        let mut overlay = fu_mock::MockOverlay::default();

        // 前のフレームで終了ボタンが押されていた場合。
        let mut ui = exit_test_ui(&context);
        ui.request_exit();
        assert!(ui.exit_requested());
        let mut renderer = TestRenderer {
            frames: 0,
            events: Vec::new(),
            keyboard_closes: 0,
        };
        let mut state = exit_test_state(now);
        assert!(tick(
            &mut renderer,
            &mut overlay,
            &context,
            &mut ui,
            &mut state,
            now
        )
        .unwrap());
        assert_eq!(renderer.frames, 0);

        // 描画中に終了ボタンが押された場合。
        let mut ui = exit_test_ui(&context);
        let mut state = exit_test_state(now);
        assert!(!ui.exit_requested());
        assert!(tick(
            &mut ExitClickRenderer,
            &mut overlay,
            &context,
            &mut ui,
            &mut state,
            now
        )
        .unwrap());
    }
    #[test]
    fn render_requires_visibility_and_change() {
        let now = Instant::now();
        assert!(should_render(true, true, now - Duration::from_secs(1), now));
        assert!(!should_render(
            false,
            true,
            now - Duration::from_secs(1),
            now
        ));
        assert!(should_render(
            true,
            false,
            now - Duration::from_secs(1),
            now
        ));
        assert!(should_render(true, true, now, now));
    }
    #[test]
    fn maps_input_events() {
        let mut pos = egui::Pos2::ZERO;
        let events = map_events(
            &[
                OverlayEvent::MouseMove { x: 12.0, y: 24.0 },
                OverlayEvent::ButtonDown,
                OverlayEvent::Scroll { x: 0.0, y: 2.0 },
                OverlayEvent::KeyboardCharInput("a".into()),
            ],
            &mut pos,
        );
        assert_eq!(events.len(), 4);
        assert_eq!(SIZE, (1600, 1000));
        assert_eq!(pos, egui::pos2(12.0, 1000.0 - 24.0));
        assert!(matches!(
            &events[2],
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta,
                ..
            } if *delta == egui::vec2(0.0, 2.0 * 280.0)
        ));
    }
}
