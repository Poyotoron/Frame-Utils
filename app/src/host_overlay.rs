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
/// egui が求める再描画の待ち時間のうち、これ以上のものは「予定なし」とみなす。
const MAX_SCHEDULED_REPAINT: Duration = Duration::from_secs(3600);

trait OverlayRenderer {
    fn step(
        &mut self,
        context: &egui::Context,
        ui: &mut AppUi,
        input: egui::RawInput,
        overlay: &mut dyn OverlayBackend,
    ) -> anyhow::Result<Duration>;
    fn present(
        &mut self,
        context: &egui::Context,
        overlay: &mut dyn OverlayBackend,
    ) -> anyhow::Result<()>;
    fn keyboard_closed(&mut self);
}

struct TickState {
    pointer: egui::Pos2,
    pending_input: Vec<egui::Event>,
    last_render: Instant,
    last_visible: bool,
    /// egui に渡す経過時間の起点。
    started: Instant,
    /// egui が求めた次の再描画の時刻。ホバー詳細の待ち時間やアニメーションに使う。
    next_repaint: Option<Instant>,
}
impl TickState {
    fn new(now: Instant) -> Self {
        Self {
            pointer: egui::Pos2::ZERO,
            pending_input: Vec::new(),
            last_render: now - Duration::from_secs(1),
            last_visible: false,
            started: now,
            next_repaint: None,
        }
    }
}

/// 1 フレーム分の入力を作る。時刻を渡さないと、egui はホバー詳細の待ち時間やクリックの長さを正しく測れない。
fn frame_input(events: Vec<egui::Event>, time: f64) -> egui::RawInput {
    egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(SIZE.0 as f32, SIZE.1 as f32),
        )),
        time: Some(time),
        events,
        ..Default::default()
    }
}

/// egui が求めた再描画までの待ち時間を、各ビューポートの最小値として取り出す。要求がなければ `Duration::MAX` を返す。
fn repaint_delay(output: &egui::FullOutput) -> Duration {
    output
        .viewport_output
        .values()
        .map(|viewport| viewport.repaint_delay)
        .min()
        .unwrap_or(Duration::MAX)
}

/// 次にイベントループを起こす時刻。表示中は、egui が求めた再描画の時刻がそれより早ければそちらに合わせる。
fn next_wake(state: &TickState, now: Instant) -> Instant {
    if !state.last_visible {
        return now + HIDDEN_POLL_INTERVAL;
    }
    let poll = now + VISIBLE_POLL_INTERVAL;
    state
        .next_repaint
        .map_or(poll, |due| poll.min(due.max(now)))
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
    // ホバー詳細の待ち時間などで egui が再描画を求めた時刻を過ぎたら、入力がなくても描画する。
    let scheduled_due = state.next_repaint.is_some_and(|due| now >= due);
    if should_render(
        visible,
        !state.pending_input.is_empty()
            || !events.is_empty()
            || visibility_changed
            || worker_changed
            || scheduled_due,
        state.last_render,
        now,
    ) {
        let time = now.saturating_duration_since(state.started).as_secs_f64();
        let batches = split_input_batches(std::mem::take(&mut state.pending_input));
        let mut delay = Duration::MAX;
        for batch in batches {
            delay = delay.min(renderer.step(context, ui, frame_input(batch, time), overlay)?);
            if ui.exit_requested() {
                break;
            }
        }
        if delay.is_zero() && !ui.exit_requested() {
            // クリックで画面やダイアログが切り替わると、egui はすぐの再描画を求める。
            // 次の入力を待たずにもう 1 回描画し、1 回のクリックで結果を OpenVR に届ける。
            delay = renderer.step(context, ui, frame_input(Vec::new(), time), overlay)?;
        }
        state.last_render = now;
        state.next_repaint = (delay < MAX_SCHEDULED_REPAINT).then(|| now + delay);
        if ui.exit_requested() {
            // 終了ボタンが押されたフレームのうちに終了する。OpenVr の破棄で VR_Shutdown が呼ばれ、オーバーレイも消える。
            ui.dashboard_hidden();
            return Ok(true);
        }
        renderer.present(context, overlay)?;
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
    pending_textures: egui::TexturesDelta,
    last_output: Option<(Vec<egui::epaint::ClippedShape>, f32)>,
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
            pending_textures: egui::TexturesDelta::default(),
            last_output: None,
        })
    }
    fn step(
        &mut self,
        context: &egui::Context,
        ui: &mut AppUi,
        input: egui::RawInput,
        overlay: &mut dyn OverlayBackend,
    ) -> anyhow::Result<Duration> {
        let output = context.run(input, |context| ui.show(context));
        let delay = repaint_delay(&output);
        if context.wants_keyboard_input() && !self.keyboard_open {
            match overlay.show_keyboard("", 256) {
                Ok(()) => self.keyboard_open = true,
                Err(error) => ui.banner = Some(error.to_string()),
            }
        } else if !context.wants_keyboard_input() {
            self.keyboard_open = false;
        }
        self.pending_textures.append(output.textures_delta);
        self.last_output = Some((output.shapes, output.pixels_per_point));
        Ok(delay)
    }
    fn present(
        &mut self,
        context: &egui::Context,
        overlay: &mut dyn OverlayBackend,
    ) -> anyhow::Result<()> {
        let Some((shapes, pixels_per_point)) = self.last_output.take() else {
            return Ok(());
        };
        let shapes = context.tessellate(shapes, pixels_per_point);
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
            pixels_per_point,
            &shapes,
            &std::mem::take(&mut self.pending_textures),
        );
        // SAFETY: GL コンテキストはカレントであり、送信前に描画を完了させる。
        unsafe {
            self.gl.finish();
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
    fn step(
        &mut self,
        context: &egui::Context,
        ui: &mut AppUi,
        input: egui::RawInput,
        overlay: &mut dyn OverlayBackend,
    ) -> anyhow::Result<Duration> {
        GlHost::step(self, context, ui, input, overlay)
    }
    fn present(
        &mut self,
        context: &egui::Context,
        overlay: &mut dyn OverlayBackend,
    ) -> anyhow::Result<()> {
        GlHost::present(self, context, overlay)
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
                if let Some(moved_at) = overlay_point_allow_origin(*x, *y) {
                    *position = moved_at;
                    mapped.push(egui::Event::PointerMoved(*position));
                }
            }
            OverlayEvent::ButtonDown { x, y } | OverlayEvent::ButtonUp { x, y } => {
                // 押した位置が届いていれば、移動イベントを待たずにその位置へポインターを動かしてから押す。
                if let Some(pressed_at) = overlay_point(*x, *y) {
                    if pressed_at != *position {
                        *position = pressed_at;
                        mapped.push(egui::Event::PointerMoved(pressed_at));
                    }
                }
                mapped.push(egui::Event::PointerButton {
                    pos: *position,
                    button: egui::PointerButton::Primary,
                    pressed: matches!(event, OverlayEvent::ButtonDown { .. }),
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

/// ボタンのイベントに付いた OpenVR の座標（左下が原点）を egui の座標に直す。
/// 有限でない値、原点ちょうどの値（座標のないイベント）、画面外の値は使わない。
fn overlay_point(x: f32, y: f32) -> Option<egui::Pos2> {
    (x != 0.0 || y != 0.0)
        .then(|| overlay_point_allow_origin(x, y))
        .flatten()
}

fn overlay_point_allow_origin(x: f32, y: f32) -> Option<egui::Pos2> {
    (x.is_finite()
        && y.is_finite()
        && (0.0..=SIZE.0 as f32).contains(&x)
        && (0.0..=SIZE.1 as f32).contains(&y))
    .then(|| egui::pos2(x, SIZE.1 as f32 - y))
}

pub fn split_input_batches(events: Vec<egui::Event>) -> Vec<Vec<egui::Event>> {
    let mut batches = Vec::new();
    let mut batch = Vec::new();
    for event in events {
        let is_button = matches!(event, egui::Event::PointerButton { .. });
        batch.push(event);
        if is_button {
            batches.push(std::mem::take(&mut batch));
        }
    }
    if !batch.is_empty() || batches.is_empty() {
        batches.push(batch);
    }
    batches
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
    let mut state = TickState::new(Instant::now());
    event_loop.run(move |event, target| {
        target.set_control_flow(ControlFlow::WaitUntil(next_wake(&state, Instant::now())));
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
                // 描画で決まった次の再描画の時刻に合わせて、待ち時間を決め直す。
                Ok(false) => target
                    .set_control_flow(ControlFlow::WaitUntil(next_wake(&state, Instant::now()))),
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
    use fu_ui::Screen;
    #[derive(Default)]
    struct TestRenderer {
        frames: usize,
        events: Vec<egui::Event>,
        keyboard_closes: usize,
        /// 描画ごとに返す再描画の待ち時間。空なら要求なしとして扱う。
        delays: std::collections::VecDeque<Duration>,
        /// 描画ごとに受け取った時刻と入力イベントの数。
        inputs: Vec<(Option<f64>, usize)>,
    }
    impl OverlayRenderer for TestRenderer {
        fn step(
            &mut self,
            _context: &egui::Context,
            _ui: &mut AppUi,
            input: egui::RawInput,
            _overlay: &mut dyn OverlayBackend,
        ) -> anyhow::Result<Duration> {
            self.frames += 1;
            self.inputs.push((input.time, input.events.len()));
            self.events.extend(input.events);
            Ok(self.delays.pop_front().unwrap_or(Duration::MAX))
        }
        fn present(
            &mut self,
            _context: &egui::Context,
            overlay: &mut dyn OverlayBackend,
        ) -> anyhow::Result<()> {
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
        let mut renderer = TestRenderer::default();
        let now = Instant::now();
        let mut state = TickState::new(now);
        overlay.events.extend([
            OverlayEvent::MouseMove { x: 12.0, y: 24.0 },
            OverlayEvent::ButtonDown { x: 12.0, y: 24.0 },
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
        assert_eq!(renderer.frames, 2);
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
        assert_eq!(renderer.frames, 2);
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
        assert_eq!(renderer.frames, 2);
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
        assert_eq!(renderer.frames, 3);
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
        fn step(
            &mut self,
            _context: &egui::Context,
            ui: &mut AppUi,
            _input: egui::RawInput,
            _overlay: &mut dyn OverlayBackend,
        ) -> anyhow::Result<Duration> {
            // 描画中に終了ボタンが押された場合を再現する。
            ui.request_exit();
            Ok(Duration::ZERO)
        }
        fn present(
            &mut self,
            _context: &egui::Context,
            _overlay: &mut dyn OverlayBackend,
        ) -> anyhow::Result<()> {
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
        TickState::new(now)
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
        let mut renderer = TestRenderer::default();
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
    /// 起動直後に届く動作情報を先に受け取り、以降の描画回数の判定に混ざらないようにする。
    fn drain_initial_telemetry(ui: &mut AppUi) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !ui.poll_worker() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    #[test]
    fn zero_repaint_delay_paints_again_and_timed_repaint_fires_when_due() {
        let context = egui::Context::default();
        let mut ui = exit_test_ui(&context);
        drain_initial_telemetry(&mut ui);
        let mut overlay = fu_mock::MockOverlay::default();
        let mut renderer = TestRenderer::default();
        // 離す入力のパスで即時の再描画を求め、追加パスで 80 ms 後の再描画を予定する。
        renderer
            .delays
            .extend([Duration::MAX, Duration::ZERO, Duration::from_millis(80)]);
        let now = Instant::now();
        let mut state = TickState::new(now);
        overlay.events.extend([
            OverlayEvent::MouseMove { x: 100.0, y: 900.0 },
            OverlayEvent::ButtonDown { x: 100.0, y: 900.0 },
            OverlayEvent::ButtonUp { x: 100.0, y: 900.0 },
        ]);
        let tick_at = |renderer: &mut TestRenderer,
                       overlay: &mut fu_mock::MockOverlay,
                       ui: &mut AppUi,
                       state: &mut TickState,
                       offset: u64| {
            tick(
                renderer,
                overlay,
                &context,
                ui,
                state,
                now + Duration::from_millis(offset),
            )
            .unwrap()
        };
        assert!(!tick_at(
            &mut renderer,
            &mut overlay,
            &mut ui,
            &mut state,
            0
        ));
        assert_eq!(renderer.frames, 3);
        assert_eq!(renderer.inputs[0], (Some(0.0), 2));
        assert_eq!(renderer.inputs[1], (Some(0.0), 1));
        assert_eq!(renderer.inputs[2], (Some(0.0), 0));
        assert_eq!(state.next_repaint, Some(now + Duration::from_millis(80)));

        // 予定の時刻より前は、入力がなければ描画しない。
        assert!(!tick_at(
            &mut renderer,
            &mut overlay,
            &mut ui,
            &mut state,
            40
        ));
        assert_eq!(renderer.frames, 3);

        // 予定の時刻を過ぎたら、入力がなくても描画し、経過時間を渡す。
        assert!(!tick_at(
            &mut renderer,
            &mut overlay,
            &mut ui,
            &mut state,
            80
        ));
        assert_eq!(renderer.frames, 4);
        let (time, events) = renderer.inputs[3];
        assert_eq!(events, 0);
        assert!((time.unwrap() - 0.08).abs() < 1e-9);
        // 再描画の要求がなければ予定を消し、次の入力まで描画しない。
        assert_eq!(state.next_repaint, None);
        assert!(!tick_at(
            &mut renderer,
            &mut overlay,
            &mut ui,
            &mut state,
            120
        ));
        assert_eq!(renderer.frames, 4);
    }
    #[test]
    fn wake_time_follows_scheduled_repaint_only_while_visible() {
        let now = Instant::now();
        let mut state = TickState::new(now);
        state.next_repaint = Some(now + Duration::from_millis(5));
        assert_eq!(next_wake(&state, now), now + HIDDEN_POLL_INTERVAL);
        state.last_visible = true;
        assert_eq!(next_wake(&state, now), now + Duration::from_millis(5));
        state.next_repaint = Some(now + Duration::from_secs(10));
        assert_eq!(next_wake(&state, now), now + VISIBLE_POLL_INTERVAL);
        // 過ぎた予定は今すぐ起こす。
        state.next_repaint = Some(now);
        assert_eq!(
            next_wake(&state, now + Duration::from_millis(3)),
            now + Duration::from_millis(3)
        );
    }
    #[test]
    fn button_events_press_at_their_own_position() {
        let mut pos = egui::pos2(10.0, 10.0);
        // 移動イベントがなくても、押した位置へポインターを動かしてから押す。
        let events = map_events(
            &[
                OverlayEvent::ButtonDown { x: 200.0, y: 300.0 },
                OverlayEvent::ButtonUp { x: 200.0, y: 300.0 },
            ],
            &mut pos,
        );
        let target = egui::pos2(200.0, SIZE.1 as f32 - 300.0);
        assert_eq!(pos, target);
        assert_eq!(events.len(), 3);
        assert_eq!(events[0], egui::Event::PointerMoved(target));
        assert!(matches!(
            events[1],
            egui::Event::PointerButton { pos, pressed: true, .. } if pos == target
        ));
        assert!(matches!(
            events[2],
            egui::Event::PointerButton { pos, pressed: false, .. } if pos == target
        ));
        // 座標がない、または使えない値なら直前の位置で押す。
        for (x, y) in [
            (0.0, 0.0),
            (f32::NAN, 10.0),
            (10.0, f32::INFINITY),
            (-5.0, 10.0),
            (10.0, SIZE.1 as f32 + 1.0),
        ] {
            let events = map_events(&[OverlayEvent::ButtonDown { x, y }], &mut pos);
            assert_eq!(pos, target);
            assert_eq!(events.len(), 1);
            assert!(matches!(
                events[0],
                egui::Event::PointerButton { pos, pressed: true, .. } if pos == target
            ));
        }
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
                OverlayEvent::ButtonDown { x: 12.0, y: 24.0 },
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
    #[test]
    fn split_input_batches_keep_button_positions_separate() {
        let pos = egui::pos2(100.0, 200.0);
        assert_eq!(split_input_batches(Vec::new()), vec![Vec::new()]);
        let events = vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::default(),
            },
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::default(),
            },
            egui::Event::PointerMoved(egui::pos2(500.0, 500.0)),
        ];
        let batches = split_input_batches(events.clone());
        assert_eq!(
            batches.iter().map(Vec::len).collect::<Vec<_>>(),
            vec![2, 1, 1]
        );
        assert_eq!(batches.into_iter().flatten().collect::<Vec<_>>(), events);
        let button_only = split_input_batches(vec![events[1].clone()]);
        assert_eq!(button_only.len(), 1);
        assert_eq!(button_only[0].len(), 1);
    }
    #[test]
    fn mouse_move_rejects_invalid_coordinates_but_accepts_origin() {
        let start = egui::pos2(40.0, 50.0);
        for (x, y) in [
            (-1.0, 20.0),
            (20.0, -1.0),
            (SIZE.0 as f32 + 1.0, 20.0),
            (20.0, SIZE.1 as f32 + 1.0),
            (f32::NAN, 10.0),
            (10.0, f32::INFINITY),
        ] {
            let mut position = start;
            assert!(map_events(&[OverlayEvent::MouseMove { x, y }], &mut position).is_empty());
            assert_eq!(position, start);
        }
        let mut position = start;
        assert_eq!(
            map_events(&[OverlayEvent::MouseMove { x: 0.0, y: 0.0 }], &mut position),
            vec![egui::Event::PointerMoved(egui::pos2(0.0, SIZE.1 as f32))]
        );
    }
    #[derive(Default)]
    struct RealUiRenderer {
        passes: usize,
        presents: usize,
    }
    impl OverlayRenderer for RealUiRenderer {
        fn step(
            &mut self,
            context: &egui::Context,
            ui: &mut AppUi,
            input: egui::RawInput,
            _overlay: &mut dyn OverlayBackend,
        ) -> anyhow::Result<Duration> {
            self.passes += 1;
            let output = context.run(input, |context| ui.show(context));
            Ok(repaint_delay(&output))
        }
        fn present(
            &mut self,
            _context: &egui::Context,
            _overlay: &mut dyn OverlayBackend,
        ) -> anyhow::Result<()> {
            self.presents += 1;
            Ok(())
        }
        fn keyboard_closed(&mut self) {}
    }
    fn real_click_fixture() -> (
        egui::Context,
        AppUi,
        fu_mock::MockOverlay,
        RealUiRenderer,
        TickState,
        Instant,
    ) {
        let context = egui::Context::default();
        let ui = exit_test_ui(&context);
        let overlay = fu_mock::MockOverlay::default();
        let renderer = RealUiRenderer::default();
        let now = Instant::now();
        (context, ui, overlay, renderer, TickState::new(now), now)
    }
    fn real_tick(
        context: &egui::Context,
        ui: &mut AppUi,
        overlay: &mut fu_mock::MockOverlay,
        renderer: &mut RealUiRenderer,
        state: &mut TickState,
        at: (Instant, u64),
        events: impl IntoIterator<Item = OverlayEvent>,
    ) {
        overlay.events.extend(events);
        assert!(!tick(
            renderer,
            overlay,
            context,
            ui,
            state,
            at.0 + Duration::from_millis(at.1)
        )
        .unwrap());
    }
    #[test]
    fn same_tick_button_click_survives_trailing_move() {
        let (context, mut ui, mut overlay, mut renderer, mut state, now) = real_click_fixture();
        real_tick(
            &context,
            &mut ui,
            &mut overlay,
            &mut renderer,
            &mut state,
            (now, 0),
            [],
        );
        real_tick(
            &context,
            &mut ui,
            &mut overlay,
            &mut renderer,
            &mut state,
            (now, 10),
            [
                OverlayEvent::MouseMove { x: 100.0, y: 808.0 },
                OverlayEvent::ButtonDown { x: 100.0, y: 808.0 },
                OverlayEvent::ButtonUp { x: 100.0, y: 808.0 },
                OverlayEvent::MouseMove { x: 400.0, y: 400.0 },
            ],
        );
        assert_eq!(ui.screen, Screen::SteamVr);
        assert_eq!(renderer.presents, 2);
        assert!(renderer.passes >= 4);
    }
    #[test]
    fn next_tick_release_accepts_forty_point_drift() {
        let (context, mut ui, mut overlay, mut renderer, mut state, now) = real_click_fixture();
        real_tick(
            &context,
            &mut ui,
            &mut overlay,
            &mut renderer,
            &mut state,
            (now, 0),
            [],
        );
        real_tick(
            &context,
            &mut ui,
            &mut overlay,
            &mut renderer,
            &mut state,
            (now, 10),
            [
                OverlayEvent::ButtonDown { x: 100.0, y: 808.0 },
                OverlayEvent::MouseMove { x: 140.0, y: 808.0 },
            ],
        );
        real_tick(
            &context,
            &mut ui,
            &mut overlay,
            &mut renderer,
            &mut state,
            (now, 30),
            [OverlayEvent::ButtonUp { x: 140.0, y: 808.0 }],
        );
        assert_eq!(ui.screen, Screen::SteamVr);
    }
    #[test]
    fn invalid_move_between_buttons_does_not_cancel_click() {
        let (context, mut ui, mut overlay, mut renderer, mut state, now) = real_click_fixture();
        real_tick(
            &context,
            &mut ui,
            &mut overlay,
            &mut renderer,
            &mut state,
            (now, 0),
            [],
        );
        real_tick(
            &context,
            &mut ui,
            &mut overlay,
            &mut renderer,
            &mut state,
            (now, 10),
            [
                OverlayEvent::ButtonDown { x: 100.0, y: 808.0 },
                OverlayEvent::MouseMove { x: -1.0, y: 808.0 },
                OverlayEvent::ButtonUp { x: 100.0, y: 808.0 },
            ],
        );
        assert_eq!(ui.screen, Screen::SteamVr);
    }
}
