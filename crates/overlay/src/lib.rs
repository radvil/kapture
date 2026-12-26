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
use std::sync::mpsc;
use std::thread;
use std::time::Duration;
use wayland_client::{
    globals::registry_queue_init,
    protocol::{wl_output, wl_shm, wl_surface},
    Connection, QueueHandle,
};

#[derive(Debug)]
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
        let (tx, rx) = mpsc::channel::<Cmd>();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(), String>>();
        let join = thread::Builder::new()
            .name("kapture-overlay".to_owned())
            .spawn(move || {
                if let Err(e) = run(rx, ready_tx.clone()) {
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
                // Thread did not report ready; treat as failure.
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
    ready_sent: bool,
}

impl App {
    fn new(
        registry_state: RegistryState,
        output_state: OutputState,
        compositor_state: CompositorState,
        shm: Shm,
        layer_shell: LayerShell,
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
            ready_sent: false,
        }
    }

    fn ensure_surfaces(&mut self, qh: &QueueHandle<Self>) {
        // Create surfaces for outputs we don't have yet.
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
        // Remove surfaces for outputs that are gone.
        self.surfaces
            .retain(|(o, _)| self.output_state.outputs().any(|out| &out == o));
    }

    fn draw(&mut self, _qh: &QueueHandle<Self>) {
        if !self.visible {
            return;
        }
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

            // Solid dark overlay (ARGB8888 in native endian; for little-endian this is BGRA bytes).
            // Use a visible dark gray so the cover is obvious during milestone 1 verification.
            let Some(mut pixmap) = tiny_skia::PixmapMut::from_bytes(canvas, width, height) else {
                continue;
            };
            // tiny-skia expects premultiplied RGBA.
            let color = tiny_skia::Color::from_rgba8(46, 46, 46, 255);
            pixmap.fill(color);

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
        // Destroy layer surfaces by dropping them and clearing.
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
        qh: &QueueHandle<Self>,
        layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _serial: u32,
    ) {
        if let Some((_, surface)) = self.surfaces.iter_mut().find(|(_, s)| &s.layer == layer) {
            let (w, h) = configure.new_size;
            // If compositor suggests 0, use a fallback; but usually non-zero when anchored.
            surface.width = if w == 0 { 1920 } else { w };
            surface.height = if h == 0 { 1080 } else { h };
            surface.configured = true;
        }
        self.draw(qh);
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
fn run(rx: mpsc::Receiver<Cmd>, ready_tx: mpsc::Sender<Result<(), String>>) -> Result<(), String> {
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
    );

    // Initial roundtrip to get outputs.
    event_queue
        .roundtrip(&mut app)
        .map_err(|e| format!("wayland roundtrip failed: {e}"))?;
    eprintln!(
        "[kapture-overlay] connected; outputs={}",
        app.output_state.outputs().count()
    );

    // Signal readiness (connection + globals ok). Actual show happens on command.
    ready_tx
        .send(Ok(()))
        .map_err(|_| "overlay readiness channel closed".to_owned())?;
    app.ready_sent = true;

    loop {
        // Process pending commands without blocking.
        while let Ok(cmd) = rx.try_recv() {
            match cmd {
                Cmd::Show(ack) => {
                    app.visible = true;
                    eprintln!(
                        "[kapture-overlay] show: outputs={}",
                        app.output_state.outputs().count()
                    );
                    app.ensure_surfaces(&qh);
                    eprintln!("[kapture-overlay] show: surfaces={}", app.surfaces.len());
                    // Commit surfaces; they'll draw on configure.
                    let rt = event_queue.roundtrip(&mut app);
                    eprintln!(
                        "[kapture-overlay] show: roundtrip={}",
                        match &rt {
                            Ok(_) => "ok".to_owned(),
                            Err(e) => format!("err:{e}"),
                        }
                    );
                    app.draw(&qh);
                    let _ = event_queue.flush();
                    let configured = app.surfaces.iter().filter(|(_, s)| s.configured).count();
                    eprintln!(
                        "[kapture-overlay] show: configured={configured}/{}",
                        app.surfaces.len()
                    );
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
        let _ = event_queue.flush();

        // Avoid blocking reads: roundtrip() is used during explicit show/hide handling.
        // For the static milestone-1 overlay, a short poll loop is sufficient.
        if let Some(guard) = event_queue.prepare_read() {
            drop(guard);
        }
        thread::sleep(Duration::from_millis(16));
        let _ = event_queue.dispatch_pending(&mut app);
    }

    Ok(())
}
