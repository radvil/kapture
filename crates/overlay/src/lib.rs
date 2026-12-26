use kapture_core::progress::{ProgressEvent, ProgressSink, ShellRestartHook};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    delegate_compositor, delegate_layer, delegate_output, delegate_registry, delegate_shm,
    output::{OutputHandler, OutputState},
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    shell::{
        wlr_layer::{
            Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
            LayerSurfaceConfigure,
        },
        WaylandSurface,
    },
    shm::{slot::SlotPool, Shm, ShmHandler},
};
use std::f32::consts::TAU;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};
use wayland_client::{
    globals::registry_queue_init,
    protocol::{wl_output, wl_shm, wl_surface},
    Connection, QueueHandle,
};

/// Frame passed to a renderer for one output surface.
pub struct RenderFrame<'a> {
    pub width: u32,
    pub height: u32,
    pub elapsed: Duration,
    /// Premultiplied RGBA pixels (tiny-skia format).
    pub pixels: &'a mut [u8],
}

impl RenderFrame<'_> {
    pub fn clear(&mut self, r: u8, g: u8, b: u8, a: u8) {
        let (r, g, b, a) = premultiply(r, g, b, a);
        let (chunks, _) = self.pixels.as_chunks_mut::<4>();
        for px in chunks.iter_mut() {
            px[0] = r;
            px[1] = g;
            px[2] = b;
            px[3] = a;
        }
    }
}

#[allow(clippy::cast_possible_truncation)]
fn premultiply(r: u8, g: u8, b: u8, a: u8) -> (u8, u8, u8, u8) {
    let a16 = u16::from(a);
    let r = ((u16::from(r) * a16 + 127) / 255) as u8;
    let g = ((u16::from(g) * a16 + 127) / 255) as u8;
    let b = ((u16::from(b) * a16 + 127) / 255) as u8;
    (r, g, b, a)
}

/// Pluggable renderer used by the overlay engine.
///
/// Implement this trait to provide a custom overlay look.
pub trait OverlayRenderer: Send + 'static {
    fn draw(&mut self, frame: &mut RenderFrame<'_>);
}

/// Default renderer: darkened solid background + glowing loader animation.
#[derive(Debug, Clone)]
pub struct DefaultLoaderRenderer {
    pub background: (u8, u8, u8, u8),
    pub accent: (u8, u8, u8),
}

impl Default for DefaultLoaderRenderer {
    fn default() -> Self {
        Self {
            // Darker than before, but not pure black.
            background: (18, 18, 20, 255),
            accent: (120, 190, 255),
        }
    }
}

impl OverlayRenderer for DefaultLoaderRenderer {
    fn draw(&mut self, frame: &mut RenderFrame<'_>) {
        frame.clear(
            self.background.0,
            self.background.1,
            self.background.2,
            self.background.3,
        );
        draw_glowing_loader(frame, self.accent);
    }
}

#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]
fn draw_glowing_loader(frame: &mut RenderFrame<'_>, accent: (u8, u8, u8)) {
    let Some(mut pixmap) =
        tiny_skia::PixmapMut::from_bytes(frame.pixels, frame.width, frame.height)
    else {
        return;
    };
    let cx = frame.width as f32 / 2.0;
    let cy = frame.height as f32 / 2.0;
    let radius = (frame.width.min(frame.height) as f32 * 0.045).clamp(28.0, 56.0);
    let stroke_w = (radius * 0.18).clamp(4.0, 8.0);
    let t = frame.elapsed.as_secs_f32();
    let phase = t * 1.8 * std::f32::consts::PI;
    let pulse = (t * 2.4).sin() * 0.5 + 0.5;

    let mut paint = tiny_skia::Paint {
        anti_alias: true,
        ..tiny_skia::Paint::default()
    };

    // Soft glow backdrop
    let mut stroke = tiny_skia::Stroke {
        width: stroke_w * 3.2,
        ..tiny_skia::Stroke::default()
    };
    let glow_alpha = (0.10 + pulse * 0.08).clamp(0.0, 1.0);
    if let Some(color) = tiny_skia::Color::from_rgba(
        f32::from(accent.0) / 255.0,
        f32::from(accent.1) / 255.0,
        f32::from(accent.2) / 255.0,
        glow_alpha,
    ) {
        paint.set_color(color);
        if let Some(path) = arc_path(cx, cy, radius, phase, phase + TAU * 0.72) {
            pixmap.stroke_path(
                &path,
                &paint,
                &stroke,
                tiny_skia::Transform::identity(),
                None,
            );
        }
    }

    // Main arc
    stroke.width = stroke_w;
    if let Some(color) = tiny_skia::Color::from_rgba(
        f32::from(accent.0) / 255.0,
        f32::from(accent.1) / 255.0,
        f32::from(accent.2) / 255.0,
        0.92,
    ) {
        paint.set_color(color);
        if let Some(path) = arc_path(cx, cy, radius, phase, phase + TAU * 0.72) {
            pixmap.stroke_path(
                &path,
                &paint,
                &stroke,
                tiny_skia::Transform::identity(),
                None,
            );
        }
    }

    // Trailing dots
    for i in 0..3 {
        let a = phase - (i as f32 + 1.0) * 0.35;
        let x = cx + radius * a.cos();
        let y = cy + radius * a.sin();
        let alpha = (0.55 - i as f32 * 0.15).max(0.15);
        if let Some(color) = tiny_skia::Color::from_rgba(
            f32::from(accent.0) / 255.0,
            f32::from(accent.1) / 255.0,
            f32::from(accent.2) / 255.0,
            alpha,
        ) {
            paint.set_color(color);
            let dot_r = stroke_w * (0.45 - i as f32 * 0.06).max(0.12);
            if let Some(circle) = tiny_skia::PathBuilder::from_circle(x, y, dot_r) {
                pixmap.fill_path(
                    &circle,
                    &paint,
                    tiny_skia::FillRule::Winding,
                    tiny_skia::Transform::identity(),
                    None,
                );
            }
        }
    }

    // Center pulse glow
    let center_alpha = (0.07 + pulse * 0.07).clamp(0.0, 1.0);
    if let Some(color) = tiny_skia::Color::from_rgba(
        f32::from(accent.0) / 255.0,
        f32::from(accent.1) / 255.0,
        f32::from(accent.2) / 255.0,
        center_alpha,
    ) {
        paint.set_color(color);
        if let Some(circle) = tiny_skia::PathBuilder::from_circle(cx, cy, radius * 0.35) {
            pixmap.fill_path(
                &circle,
                &paint,
                tiny_skia::FillRule::Winding,
                tiny_skia::Transform::identity(),
                None,
            );
        }
    }
}

#[allow(clippy::many_single_char_names, clippy::cast_precision_loss)]
fn arc_path(cx: f32, cy: f32, r: f32, start: f32, end: f32) -> Option<tiny_skia::Path> {
    let steps = 64_u16;
    let mut pb = tiny_skia::PathBuilder::new();
    for i in 0..=steps {
        let t = f32::from(i) / f32::from(steps);
        let a = start + (end - start) * t;
        let x = cx + r * a.cos();
        let y = cy + r * a.sin();
        if i == 0 {
            pb.move_to(x, y);
        } else {
            pb.line_to(x, y);
        }
    }
    pb.finish()
}

enum Cmd {
    Show(mpsc::Sender<Result<(), String>>),
    Hide,
    Quit,
}

pub struct OverlayHandle {
    tx: mpsc::Sender<Cmd>,
    join: Option<thread::JoinHandle<()>>,
}

impl OverlayHandle {
    pub fn start() -> Result<Self, String> {
        Self::start_with_renderer(DefaultLoaderRenderer::default())
    }

    pub fn start_with_renderer<R: OverlayRenderer>(renderer: R) -> Result<Self, String> {
        let (tx, rx) = mpsc::channel::<Cmd>();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(), String>>();
        let join = thread::Builder::new()
            .name("kapture-overlay".to_owned())
            .spawn(move || {
                if let Err(e) = run(rx, ready_tx.clone(), Box::new(renderer)) {
                    let _ = ready_tx.send(Err(e));
                }
            })
            .map_err(|e| format!("failed to spawn overlay thread: {e}"))?;
        match ready_rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(())) => Ok(Self {
                tx,
                join: Some(join),
            }),
            Ok(Err(e)) => {
                let _ = join.join();
                Err(e)
            }
            Err(_) => {
                let _ = tx.send(Cmd::Quit);
                let _ = join.join();
                Err("overlay thread did not become ready".to_owned())
            }
        }
    }

    pub fn show(&self) -> Result<(), String> {
        let (ack_tx, ack_rx) = mpsc::channel();
        self.tx
            .send(Cmd::Show(ack_tx))
            .map_err(|_| "overlay thread is not running".to_owned())?;
        match ack_rx.recv_timeout(Duration::from_secs(5)) {
            Ok(r) => r,
            Err(_) => Err("overlay did not acknowledge show".to_owned()),
        }
    }

    pub fn hide(&self) {
        let _ = self.tx.send(Cmd::Hide);
    }

    pub fn shutdown(&mut self) {
        let _ = self.tx.send(Cmd::Quit);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

impl Drop for OverlayHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

pub struct OverlayShellHook {
    handle: std::sync::Mutex<Option<OverlayHandle>>,
}

impl OverlayShellHook {
    pub fn new() -> Self {
        Self {
            handle: std::sync::Mutex::new(None),
        }
    }
}

impl Default for OverlayShellHook {
    fn default() -> Self {
        Self::new()
    }
}

impl ShellRestartHook for OverlayShellHook {
    fn begin(&self, progress: &dyn ProgressSink) -> bool {
        match OverlayHandle::start() {
            Ok(handle) => match handle.show() {
                Ok(()) => {
                    if let Ok(mut guard) = self.handle.lock() {
                        *guard = Some(handle);
                    }
                    true
                }
                Err(e) => {
                    progress.on_progress(ProgressEvent::Warning(format!(
                        "overlay could not be shown, continuing without it: {e}"
                    )));
                    false
                }
            },
            Err(e) => {
                progress.on_progress(ProgressEvent::Warning(format!(
                    "overlay unavailable, continuing without it: {e}"
                )));
                false
            }
        }
    }

    fn end(&self, _progress: &dyn ProgressSink) {
        if let Ok(mut guard) = self.handle.lock() {
            if let Some(mut handle) = guard.take() {
                handle.hide();
                handle.shutdown();
            }
        }
    }
}

impl Drop for OverlayShellHook {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.handle.lock() {
            if let Some(mut handle) = guard.take() {
                handle.hide();
                handle.shutdown();
            }
        }
    }
}

struct SurfaceState {
    layer: LayerSurface,
    pool: Option<SlotPool>,
    width: u32,
    height: u32,
    configured: bool,
}

struct App {
    registry_state: RegistryState,
    output_state: OutputState,
    compositor_state: CompositorState,
    shm: Shm,
    layer_shell: LayerShell,
    surfaces: Vec<(wl_output::WlOutput, SurfaceState)>,
    exit: bool,
    visible: bool,
    start_time: Instant,
    renderer: Box<dyn OverlayRenderer>,
}

impl App {
    fn new(
        registry_state: RegistryState,
        output_state: OutputState,
        compositor_state: CompositorState,
        shm: Shm,
        layer_shell: LayerShell,
        renderer: Box<dyn OverlayRenderer>,
    ) -> Self {
        Self {
            registry_state,
            output_state,
            compositor_state,
            shm,
            layer_shell,
            surfaces: Vec::new(),
            exit: false,
            visible: false,
            start_time: Instant::now(),
            renderer,
        }
    }

    fn ensure_surfaces(&mut self, qh: &QueueHandle<Self>) {
        let outputs: Vec<_> = self.output_state.outputs().collect();
        for output in outputs {
            if self.surfaces.iter().any(|(o, _)| o == &output) {
                continue;
            }
            let surface = self.compositor_state.create_surface(qh);
            let layer = self.layer_shell.create_layer_surface(
                qh,
                surface,
                Layer::Overlay,
                Some("kapture-apply-overlay"),
                Some(&output),
            );
            layer.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
            layer.set_exclusive_zone(-1);
            layer.set_keyboard_interactivity(KeyboardInteractivity::None);
            layer.set_size(0, 0);
            layer.commit();
            self.surfaces.push((
                output,
                SurfaceState {
                    layer,
                    pool: None,
                    width: 0,
                    height: 0,
                    configured: false,
                },
            ));
        }
        self.surfaces
            .retain(|(o, _)| self.output_state.outputs().any(|out| &out == o));
    }

    fn draw(&mut self) {
        if !self.visible {
            return;
        }
        let elapsed = self.start_time.elapsed();
        for (_, surface) in &mut self.surfaces {
            if !surface.configured || surface.width == 0 || surface.height == 0 {
                continue;
            }
            let width = surface.width;
            let height = surface.height;
            let width_i32 = i32::try_from(width).unwrap_or(i32::MAX);
            let height_i32 = i32::try_from(height).unwrap_or(i32::MAX);
            let stride = width_i32.saturating_mul(4);
            let Ok(stride_usize) = usize::try_from(stride) else {
                continue;
            };
            let Some(size) =
                stride_usize.checked_mul(usize::try_from(height).unwrap_or(usize::MAX))
            else {
                continue;
            };
            let pool = match surface.pool.as_mut() {
                Some(pool) if pool.len() >= size => pool,
                _ => {
                    let Ok(pool) = SlotPool::new(size, &self.shm) else {
                        return;
                    };
                    surface.pool = Some(pool);
                    let Some(pool) = surface.pool.as_mut() else {
                        return;
                    };
                    pool
                }
            };
            let Ok((buffer, canvas)) =
                pool.create_buffer(width_i32, height_i32, stride, wl_shm::Format::Argb8888)
            else {
                continue;
            };

            let mut frame = RenderFrame {
                width,
                height,
                elapsed,
                pixels: canvas,
            };
            self.renderer.draw(&mut frame);
            // tiny-skia/our renderer writes premultiplied RGBA; Argb8888 on little-endian is BGRA.
            for px in frame.pixels.as_chunks_mut::<4>().0.iter_mut() {
                px.swap(0, 2);
            }

            buffer.attach_to(surface.layer.wl_surface()).ok();
            surface
                .layer
                .wl_surface()
                .damage_buffer(0, 0, width_i32, height_i32);
            surface.layer.commit();
        }
    }

    fn hide_surfaces(&mut self) {
        self.visible = false;
        self.surfaces.clear();
    }
}

impl CompositorHandler for App {
    fn scale_factor_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _new_factor: i32,
    ) {
    }

    fn transform_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _new_transform: wl_output::Transform,
    ) {
    }

    fn frame(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _time: u32,
    ) {
    }

    fn surface_enter(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _output: &wl_output::WlOutput,
    ) {
    }

    fn surface_leave(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _output: &wl_output::WlOutput,
    ) {
    }
}

impl OutputHandler for App {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }

    fn new_output(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        _output: wl_output::WlOutput,
    ) {
        if self.visible {
            self.ensure_surfaces(qh);
        }
    }

    fn update_output(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        _output: wl_output::WlOutput,
    ) {
        if self.visible {
            self.ensure_surfaces(qh);
        }
    }

    fn output_destroyed(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        _output: wl_output::WlOutput,
    ) {
        if self.visible {
            self.ensure_surfaces(qh);
        }
    }
}

impl LayerShellHandler for App {
    fn closed(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, layer: &LayerSurface) {
        self.surfaces.retain(|(_, s)| s.layer != *layer);
    }

    fn configure(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _serial: u32,
    ) {
        if let Some((_, surface)) = self.surfaces.iter_mut().find(|(_, s)| &s.layer == layer) {
            let (w, h) = configure.new_size;
            surface.width = if w == 0 { 1920 } else { w };
            surface.height = if h == 0 { 1080 } else { h };
            surface.configured = true;
        }
    }
}

impl ShmHandler for App {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for App {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![OutputState];
}

delegate_compositor!(App);
delegate_output!(App);
delegate_shm!(App);
delegate_layer!(App);
delegate_registry!(App);

#[allow(clippy::needless_pass_by_value)]
fn run(
    rx: mpsc::Receiver<Cmd>,
    ready_tx: mpsc::Sender<Result<(), String>>,
    renderer: Box<dyn OverlayRenderer>,
) -> Result<(), String> {
    let conn = Connection::connect_to_env().map_err(|e| format!("wayland connect failed: {e}"))?;
    let (globals, mut event_queue) = registry_queue_init::<App>(&conn)
        .map_err(|e| format!("wayland registry init failed: {e}"))?;
    let qh = event_queue.handle();

    let compositor_state = CompositorState::bind(&globals, &qh)
        .map_err(|e| format!("wl_compositor not available: {e}"))?;
    let layer_shell =
        LayerShell::bind(&globals, &qh).map_err(|e| format!("layer-shell not available: {e}"))?;
    let shm = Shm::bind(&globals, &qh).map_err(|e| format!("wl_shm not available: {e}"))?;

    let mut app = App::new(
        RegistryState::new(&globals),
        OutputState::new(&globals, &qh),
        compositor_state,
        shm,
        layer_shell,
        renderer,
    );

    event_queue
        .roundtrip(&mut app)
        .map_err(|e| format!("wayland roundtrip failed: {e}"))?;

    ready_tx
        .send(Ok(()))
        .map_err(|_| "overlay readiness channel closed".to_owned())?;

    loop {
        while let Ok(cmd) = rx.try_recv() {
            match cmd {
                Cmd::Show(ack) => {
                    app.visible = true;
                    app.start_time = Instant::now();
                    app.ensure_surfaces(&qh);
                    let _ = event_queue.roundtrip(&mut app);
                    app.draw();
                    let _ = event_queue.flush();
                    if app.surfaces.is_empty() {
                        let _ = ack.send(Err("no Wayland outputs found for overlay".to_owned()));
                    } else if !app.surfaces.iter().any(|(_, s)| s.configured) {
                        let _ = ack.send(Err(
                            "overlay surfaces were created but not configured by compositor"
                                .to_owned(),
                        ));
                    } else {
                        let _ = ack.send(Ok(()));
                    }
                }
                Cmd::Hide => {
                    app.hide_surfaces();
                    let _ = event_queue.roundtrip(&mut app);
                }
                Cmd::Quit => {
                    app.exit = true;
                }
            }
        }
        if app.exit {
            break;
        }

        event_queue
            .dispatch_pending(&mut app)
            .map_err(|e| format!("wayland dispatch failed: {e}"))?;
        if app.visible {
            app.draw();
        }
        let _ = event_queue.flush();

        // Read queued Wayland events when available, then sleep to keep animation responsive.
        if let Some(guard) = event_queue.prepare_read() {
            match guard.read() {
                Ok(_) => {}
                Err(wayland_client::backend::WaylandError::Io(ref err))
                    if err.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(err) => {
                    eprintln!("[kapture-overlay] wayland read error: {err}");
                    break;
                }
            }
        }
        let _ = event_queue.dispatch_pending(&mut app);
        thread::sleep(Duration::from_millis(16));
    }

    Ok(())
}
