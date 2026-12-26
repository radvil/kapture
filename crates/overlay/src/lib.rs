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

#[derive(Clone)]
pub struct Screenshot {
    pub rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

pub fn capture_screenshot() -> Result<Screenshot, String> {
    let tmp = tempfile::Builder::new()
        .prefix("kapture-overlay-")
        .suffix(".png")
        .tempfile()
        .map_err(|e| format!("temp file failed: {e}"))?;
    let path = tmp.path().to_path_buf();
    let status = std::process::Command::new("spectacle")
        .args(["-a", "-b", "-n", "-o"])
        .arg(&path)
        .status()
        .map_err(|e| format!("failed to run spectacle: {e}"))?;
    if !status.success() {
        return Err(format!("spectacle exited with {status}"));
    }
    let bytes = std::fs::read(&path).map_err(|e| format!("failed to read screenshot: {e}"))?;
    // temp file is removed on drop
    drop(tmp);
    let img =
        image::load_from_memory(&bytes).map_err(|e| format!("failed to decode screenshot: {e}"))?;
    let rgba = img.to_rgba8();
    let (width, height) = rgba.dimensions();
    Ok(Screenshot {
        rgba: rgba.into_raw(),
        width,
        height,
    })
}

fn parse_busctl_string(output: &[u8]) -> Option<String> {
    let s = String::from_utf8_lossy(output).trim().to_owned();
    // busctl --user call ... returns: s "DP-1"
    if let Some(start) = s.find('"') {
        let rest = &s[start + 1..];
        if let Some(end) = rest.rfind('"') {
            let v = rest[..end].to_owned();
            if !v.is_empty() {
                return Some(v);
            }
        }
    }
    None
}

fn parse_gdbus_string(output: &[u8]) -> Option<String> {
    let s = String::from_utf8_lossy(output).trim().to_owned();
    // gdbus returns: ('DP-1',)
    let inner = s.trim_start_matches('(').trim_end_matches(')');
    let inner = inner.trim().trim_end_matches(',');
    let inner = inner.trim();
    let inner = inner
        .strip_prefix('\'')
        .and_then(|v| v.strip_suffix('\''))
        .or_else(|| inner.strip_prefix('"').and_then(|v| v.strip_suffix('"')))?;
    if inner.is_empty() {
        None
    } else {
        Some(inner.to_owned())
    }
}

pub fn active_output_name() -> Option<String> {
    let try_cmd = |program: &str, args: &[&str]| -> Option<String> {
        let out = std::process::Command::new(program)
            .args(args)
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let s = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        if s.is_empty() {
            None
        } else {
            Some(s)
        }
    };

    try_cmd(
        "qdbus",
        &["org.kde.KWin", "/KWin", "org.kde.KWin.activeOutputName"],
    )
    .or_else(|| {
        try_cmd(
            "qdbus6",
            &["org.kde.KWin", "/KWin", "org.kde.KWin.activeOutputName"],
        )
    })
    .or_else(|| {
        let out = std::process::Command::new("busctl")
            .args([
                "--user",
                "call",
                "org.kde.KWin",
                "/KWin",
                "org.kde.KWin",
                "activeOutputName",
            ])
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        parse_busctl_string(&out.stdout)
    })
    .or_else(|| {
        let out = std::process::Command::new("gdbus")
            .args([
                "call",
                "--session",
                "--dest",
                "org.kde.KWin",
                "--object-path",
                "/KWin",
                "--method",
                "org.kde.KWin.activeOutputName",
            ])
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        parse_gdbus_string(&out.stdout)
    })
}

enum Cmd {
    Show {
        ack: mpsc::Sender<Result<(), String>>,
        screenshot: Option<Screenshot>,
        active_output: Option<String>,
    },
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

    pub fn show(
        &self,
        screenshot: Option<Screenshot>,
        active_output: Option<String>,
    ) -> Result<(), String> {
        let (ack_tx, ack_rx) = mpsc::channel();
        self.tx
            .send(Cmd::Show {
                ack: ack_tx,
                screenshot,
                active_output,
            })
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
        let screenshot = match capture_screenshot() {
            Ok(s) => Some(s),
            Err(e) => {
                progress.on_progress(ProgressEvent::Warning(format!(
                    "overlay screenshot unavailable, using solid fallback: {e}"
                )));
                None
            }
        };
        let active = active_output_name();
        if let Some(name) = &active {
            progress.on_progress(ProgressEvent::Info(format!(
                "overlay active output: {name}"
            )));
        }
        match OverlayHandle::start() {
            Ok(handle) => match handle.show(screenshot, active) {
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
    screenshot: Option<Screenshot>,
    active_output: Option<String>,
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
            screenshot: None,
            active_output: None,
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

    #[allow(clippy::cast_possible_truncation)]
    fn blit_screenshot(
        pixmap: &mut tiny_skia::PixmapMut<'_>,
        shot: &Screenshot,
        src_x: i32,
        src_y: i32,
        width: u32,
        height: u32,
    ) -> bool {
        let shot_w = i64::from(shot.width);
        let shot_h = i64::from(shot.height);
        let sx = i64::from(src_x);
        let sy = i64::from(src_y);
        let w = i64::from(width);
        let h = i64::from(height);
        if sx < 0 || sy < 0 || sx + w > shot_w || sy + h > shot_h {
            eprintln!(
            "[kapture-overlay] screenshot crop out of bounds: src=({src_x},{src_y}) size={width}x{height} shot={}x{}",
            shot.width, shot.height
        );
            return false;
        }
        let dst = pixmap.data_mut();
        let src = &shot.rgba;
        for row in 0..height {
            let src_row = usize::try_from(sy).unwrap_or(0) + row as usize;
            let src_col = usize::try_from(sx).unwrap_or(0);
            let src_off = (src_row * shot.width as usize + src_col) * 4;
            let dst_off = (row as usize * width as usize) * 4;
            let row_bytes = width as usize * 4;
            let Some(src_slice) = src.get(src_off..src_off + row_bytes) else {
                return false;
            };
            let Some(dst_slice) = dst.get_mut(dst_off..dst_off + row_bytes) else {
                return false;
            };
            let (src_chunks, _) = src_slice.as_chunks::<4>();
            let (dst_chunks, _) = dst_slice.as_chunks_mut::<4>();
            for (s, d) in src_chunks.iter().zip(dst_chunks.iter_mut()) {
                let a = u16::from(s[3]);
                d[0] = ((u16::from(s[0]) * a + 127) / 255) as u8;
                d[1] = ((u16::from(s[1]) * a + 127) / 255) as u8;
                d[2] = ((u16::from(s[2]) * a + 127) / 255) as u8;
                d[3] = s[3];
            }
        }
        true
    }

    fn draw(&mut self, _qh: &QueueHandle<Self>) {
        if !self.visible {
            return;
        }
        for (output, surface) in &mut self.surfaces {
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

            let Some(mut pixmap) = tiny_skia::PixmapMut::from_bytes(canvas, width, height) else {
                continue;
            };

            let mut used_screenshot = false;
            if let (Some(shot), Some(active)) = (&self.screenshot, &self.active_output) {
                if let Some(info) = self.output_state.info(output) {
                    let name_match = info.name.as_deref() == Some(active.as_str());
                    if name_match {
                        if let (Some((lx, ly)), Some((lw, lh))) =
                            (info.logical_position, info.logical_size)
                        {
                            let scale = info.scale_factor.max(1);
                            let px = lx.saturating_mul(scale);
                            let py = ly.saturating_mul(scale);
                            let pw = lw.saturating_mul(scale);
                            let ph = lh.saturating_mul(scale);
                            let transform_ok =
                                matches!(info.transform, wl_output::Transform::Normal);
                            if transform_ok && pw == width_i32 && ph == height_i32 {
                                used_screenshot =
                                    Self::blit_screenshot(&mut pixmap, shot, px, py, width, height);
                                if used_screenshot {
                                    eprintln!("[kapture-overlay] output '{active}': screenshot");
                                } else {
                                    eprintln!(
                                        "[kapture-overlay] output '{active}': screenshot crop failed, using solid fallback"
                                    );
                                }
                            } else {
                                eprintln!(
                                    "[kapture-overlay] output '{active}': geometry/transform mismatch (pw={pw} ph={ph} bw={width_i32} bh={height_i32} scale={scale} transform={:?}), using solid fallback",
                                    info.transform
                                );
                            }
                        }
                    }
                }
            }

            if !used_screenshot {
                let color = tiny_skia::Color::from_rgba8(46, 46, 46, 255);
                pixmap.fill(color);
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

    loop {
        // Process pending commands without blocking.
        while let Ok(cmd) = rx.try_recv() {
            match cmd {
                Cmd::Show {
                    ack,
                    screenshot,
                    active_output,
                } => {
                    app.visible = true;
                    app.screenshot = screenshot;
                    app.active_output = active_output;
                    eprintln!(
                        "[kapture-overlay] show: outputs={} active={:?} screenshot={}",
                        app.output_state.outputs().count(),
                        app.active_output,
                        app.screenshot.as_ref().map_or_else(
                            || "none".to_owned(),
                            |s| format!("{}x{}", s.width, s.height)
                        )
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
