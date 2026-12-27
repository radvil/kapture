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

/// Default renderer: solid background + ping-pong bar loader animation.
///
/// Colours are derived from the current terminal palette when available
/// (Alacritty `~/.config/alacritty/alacritty.toml`: primary background +
/// indexed/bright accents, decayed toward the background). Falls back to
/// the fixed orange palette when no terminal config is found.
#[derive(Debug, Clone)]
pub struct DefaultLoaderRenderer {
    pub background: (u8, u8, u8, u8),
    pub bar_stops: Vec<(u8, u8, u8)>,
    pub dot_stops: Vec<(u8, u8, u8)>,
}

impl Default for DefaultLoaderRenderer {
    fn default() -> Self {
        Self::from_terminal()
    }
}

impl DefaultLoaderRenderer {
    /// Build from the terminal palette if detectable, else fixed orange.
    pub fn from_terminal() -> Self {
        Self::from_terminal_theme("dark")
    }

    pub fn from_terminal_theme(theme: &str) -> Self {
        let bg = overlay_background_for_theme(theme);
        if let Some(palette) = load_terminal_palette() {
            if std::env::var_os("KAPTURE_OVERLAY_DEBUG").is_some() {
                eprintln!(
                    "[kapture-overlay] terminal palette: bg={:?} head={:?} dot_head={:?}",
                    palette.background, palette.head, palette.dot_head
                );
            }
            let blend = (bg.0, bg.1, bg.2);
            return Self {
                background: bg,
                bar_stops: gradient(
                    palette.head,
                    blend,
                    &[0.0, 0.16, 0.34, 0.52, 0.70, 0.86, 1.0],
                ),
                dot_stops: gradient(palette.dot_head, blend, &[0.0, 0.3, 0.55, 0.8]),
            };
        }
        Self {
            // Fallback when not on Alacritty / config missing or partial.
            background: bg,
            bar_stops: FALLBACK_BAR_STOPS.to_vec(),
            dot_stops: FALLBACK_DOT_STOPS.to_vec(),
        }
    }
}

fn overlay_background_for_theme(theme: &str) -> (u8, u8, u8, u8) {
    match theme.trim().to_ascii_lowercase().as_str() {
        "light" => (0xf1, 0xf1, 0xf1, 255),
        _ => (0x00, 0x00, 0x00, 255),
    }
}

/// Fallback palette used whenever the terminal palette cannot be loaded
/// (not on Alacritty, config missing/unreadable/partial, triggered from a
/// context without `HOME`/`XDG_CONFIG_HOME`, …).
const FALLBACK_BAR_STOPS: [(u8, u8, u8); 7] = [
    (255, 140, 90),
    (225, 110, 65),
    (185, 80, 48),
    (140, 55, 35),
    (100, 42, 30),
    (70, 34, 27),
    (52, 28, 24),
];
const FALLBACK_DOT_STOPS: [(u8, u8, u8); 4] =
    [(225, 115, 72), (165, 80, 50), (115, 58, 40), (85, 45, 34)];

struct TerminalPalette {
    background: (u8, u8, u8),
    head: (u8, u8, u8),
    dot_head: (u8, u8, u8),
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn gradient(from: (u8, u8, u8), to: (u8, u8, u8), ts: &[f32]) -> Vec<(u8, u8, u8)> {
    ts.iter()
        .map(|&t| {
            let mix =
                |a: u8, b: u8| -> u8 { (f32::from(a) + (f32::from(b) - f32::from(a)) * t) as u8 };
            (mix(from.0, to.0), mix(from.1, to.1), mix(from.2, to.2))
        })
        .collect()
}

fn parse_hex_color(value: &str) -> Option<(u8, u8, u8)> {
    let hex = value.trim().trim_matches('"').trim().strip_prefix('#')?;
    if hex.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
    Some((r, g, b))
}

/// Best-effort read of the Alacritty palette (the terminal in use here).
/// Returns `None` when no usable config is found, so callers fall back.
fn load_terminal_palette() -> Option<TerminalPalette> {
    let config_home = std::env::var_os("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".config"))
        })?;
    let path = config_home.join("alacritty").join("alacritty.toml");
    let text = std::fs::read_to_string(path).ok()?;

    let mut section = String::new();
    let mut background: Option<(u8, u8, u8)> = None;
    let mut normal_red: Option<(u8, u8, u8)> = None;
    let mut bright_red: Option<(u8, u8, u8)> = None;
    let mut indexed: Vec<(u32, (u8, u8, u8))> = Vec::new();
    let mut pending_indexed_color: Option<(u8, u8, u8)> = None;

    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') {
            line.trim_matches(|c| c == '[' || c == ']')
                .trim()
                .clone_into(&mut section);
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let value = value.trim();
        match (section.as_str(), key) {
            ("colors.primary", "background") => background = parse_hex_color(value),
            ("colors.normal", "red") => normal_red = parse_hex_color(value),
            ("colors.bright", "red") => bright_red = parse_hex_color(value),
            ("colors.indexed_colors", "color") => pending_indexed_color = parse_hex_color(value),
            ("colors.indexed_colors", "index") => {
                if let (Some(color), Ok(index)) = (
                    pending_indexed_color,
                    value.trim_matches('"').parse::<u32>(),
                ) {
                    indexed.push((index, color));
                }
            }
            _ => {}
        }
    }

    let background = background?;
    let indexed16 = indexed
        .iter()
        .find(|(index, _)| *index == 16)
        .map(|(_, c)| *c);
    let head = indexed16.or(bright_red).or(normal_red)?;
    // Degenerate config (invisible loader): fall back instead.
    if head == background {
        return None;
    }
    let dot_head = bright_red.or(normal_red).unwrap_or(head);
    Some(TerminalPalette {
        background,
        head,
        dot_head,
    })
}

impl OverlayRenderer for DefaultLoaderRenderer {
    fn draw(&mut self, frame: &mut RenderFrame<'_>) {
        frame.clear(
            self.background.0,
            self.background.1,
            self.background.2,
            self.background.3,
        );
        draw_bar_loader(frame, &self.bar_stops, &self.dot_stops);
    }
}

#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::many_single_char_names,
    clippy::similar_names,
    clippy::too_many_lines
)]
fn draw_bar_loader(
    frame: &mut RenderFrame<'_>,
    bar_stops: &[(u8, u8, u8)],
    dot_stops: &[(u8, u8, u8)],
) {
    // 9-slot track, two 5-block groups (big gradient bars + small
    // trailing blocks) following the hand-made sequence in
    // docs/animation-sequence.txt. One continuous conveyor: no parked
    // dwell, no in-place edge pause. Each step is one slot movement.
    //
    // Cycle (46 steps: 19 leftward + 8 pause + 19 rightward):
    //   right end: smalls shrink -> bigs grow in from right
    //   travel left: bigs slide left, smalls fill in behind
    //   exit left:  bigs slide off the left edge, smalls slide to fill
    //   left end:   smalls shrink -> bigs grow in from left
    //   pause:      hold after left disappear before traveling back right
    //   travel right / exit right: mirror
    const SLOTS: usize = 9;
    const CLUSTER: usize = 5;
    const STEP_MS: f32 = 45.0;
    const SHRINK_STEPS: f32 = 5.0;
    const GROW_STEPS: f32 = 5.0;
    const TRAVEL_STEPS: f32 = 4.0;
    const EXIT_STEPS: f32 = 5.0;
    const HALF: f32 = SHRINK_STEPS + GROW_STEPS + TRAVEL_STEPS + EXIT_STEPS; // 19
                                                                             // Pause after cluster disappears to the left, before traveling back right.
                                                                             // Duration = travel-right time + travel-left time.
    const LEFT_PAUSE_STEPS: f32 = TRAVEL_STEPS + TRAVEL_STEPS; // 8
    const CYCLE_STEPS: f32 = HALF + LEFT_PAUSE_STEPS + HALF; // 46

    let Some(mut pixmap) =
        tiny_skia::PixmapMut::from_bytes(frame.pixels, frame.width, frame.height)
    else {
        return;
    };

    let min_dim = frame.width.min(frame.height) as f32;
    let block_h = (min_dim * 0.01375).clamp(6.0, 16.0);
    let pitch = block_h * 1.25;
    let seam = (pitch * 0.08).max(2.0);
    let small = block_h * 0.34;

    let total_w = SLOTS as f32 * pitch - seam;
    let start_x = ((frame.width as f32 - total_w) / 2.0).max(0.0);
    let cy = frame.height as f32 / 2.0;
    let bar_y = cy - block_h / 2.0;

    let cycle_ms = CYCLE_STEPS * STEP_MS;
    let t = (frame.elapsed.as_millis() as f32) % cycle_ms;
    // Quantize to whole steps for a frame-stepped (discrete) feel.
    let p = (t / STEP_MS).floor(); // step index [0, 38)

    let (big_start, big_len, small_start, small_len, moving_right) = if p < HALF {
        phase_state(p, false)
    } else {
        let p2 = p - HALF; // rightward half + left-side pause
        if p2 < SHRINK_STEPS {
            // Smalls shrink at left end until fully gone.
            phase_state(p2, true)
        } else if p2 < SHRINK_STEPS + LEFT_PAUSE_STEPS {
            // Hold on empty track before building back to travel right.
            phase_state(SHRINK_STEPS, true)
        } else {
            // Grow bigs at left, travel right, exit right.
            phase_state(p2 - LEFT_PAUSE_STEPS, true)
        }
    };

    let mut paint = tiny_skia::Paint {
        anti_alias: false,
        ..tiny_skia::Paint::default()
    };

    // Soft glow behind the leading big block.
    let big_alpha_at = |i: usize| -> f32 { slot_alpha(i as f32, big_start, big_len) };
    let lead_idx = leading_index(big_start, big_len, moving_right);
    if let Some(li) = lead_idx {
        let a = big_alpha_at(li);
        if a > 0.0 {
            let lead_center_x = start_x + (li as f32 + 0.5) * pitch;
            let glow_pad = block_h * 0.35;
            let glow_color = bar_stops.first().copied().unwrap_or((255, 140, 90));
            if let Some(color) = tiny_skia::Color::from_rgba(
                f32::from(glow_color.0) / 255.0,
                f32::from(glow_color.1) / 255.0,
                f32::from(glow_color.2) / 255.0,
                0.14 * a,
            ) {
                let mut glow_paint = tiny_skia::Paint {
                    anti_alias: true,
                    ..tiny_skia::Paint::default()
                };
                glow_paint.set_color(color);
                if let Some(rect) = tiny_skia::Rect::from_xywh(
                    lead_center_x - pitch / 2.0 - glow_pad,
                    bar_y - glow_pad,
                    pitch + glow_pad * 2.0,
                    block_h + glow_pad * 2.0,
                ) {
                    pixmap.fill_rect(rect, &glow_paint, tiny_skia::Transform::identity(), None);
                }
            }
        }
    }

    // Bottom layer: small blocks.
    let rest_color = dot_stops.last().copied().unwrap_or((100, 74, 76));
    for i in 0..SLOTS {
        let a = slot_alpha(i as f32, small_start, small_len);
        if a <= 0.0 {
            continue;
        }
        if let Some(color) = tiny_skia::Color::from_rgba(
            f32::from(rest_color.0) / 255.0,
            f32::from(rest_color.1) / 255.0,
            f32::from(rest_color.2) / 255.0,
            a,
        ) {
            paint.set_color(color);
            let x = start_x + i as f32 * pitch + (pitch - small) / 2.0;
            let y = cy - small / 2.0;
            if let Some(rect) = tiny_skia::Rect::from_xywh(
                x.round(),
                y.round(),
                small.round().max(1.0),
                small.round().max(1.0),
            ) {
                pixmap.fill_rect(rect, &paint, tiny_skia::Transform::identity(), None);
            }
        }
    }

    // Top layer: big gradient cluster.
    for i in 0..SLOTS {
        let a = slot_alpha(i as f32, big_start, big_len);
        if a <= 0.0 {
            continue;
        }
        let center = i as f32 + 0.5;
        let dist = if moving_right {
            (big_start + CLUSTER as f32) - center
        } else {
            center - big_start
        };
        let (r, g, b) = lerp_color(bar_stops, dist.max(0.0));
        if let Some(color) = tiny_skia::Color::from_rgba(
            f32::from(r) / 255.0,
            f32::from(g) / 255.0,
            f32::from(b) / 255.0,
            a,
        ) {
            paint.set_color(color);
            let x0 = (start_x + i as f32 * pitch + seam / 2.0).round();
            let x1 = (start_x + (i as f32 + 1.0) * pitch - seam / 2.0).round();
            if let Some(rect) =
                tiny_skia::Rect::from_xywh(x0, bar_y.round(), (x1 - x0).max(1.0), block_h.round())
            {
                pixmap.fill_rect(rect, &paint, tiny_skia::Transform::identity(), None);
            }
        }
    }
}

/// Compute (`big_start`, `big_len`, `small_start`, `small_len`, `moving_right`)
/// for one half-cycle. `rightward` selects the mirror half.
fn phase_state(p: f32, rightward: bool) -> (f32, f32, f32, f32, bool) {
    const SLOTS: f32 = 9.0;
    const CLUSTER: f32 = 5.0;
    const SHRINK: f32 = 5.0;
    const GROW: f32 = 5.0;
    const TRAVEL: f32 = 4.0;
    const EXIT: f32 = 5.0;

    let (bs, bl, ss, sl, moving_right) = if p < SHRINK {
        // Smalls at right end shrink from their left side: (4,5)->(9,0)
        let k = p / SHRINK;
        let start = 4.0 + 5.0 * k;
        let len = 5.0 * (1.0 - k);
        (-1.0, 0.0, start, len, false)
    } else if p < SHRINK + GROW {
        // Bigs grow in from right edge (slot 8 first), will travel left.
        let k = (p - SHRINK) / GROW;
        let len = 5.0 * k;
        let start = SLOTS - len;
        (start, len, -1.0, 0.0, false)
    } else if p < SHRINK + GROW + TRAVEL {
        // Travel left: bigs slide left by 4 slots, smalls fill behind.
        let k = (p - SHRINK - GROW) / TRAVEL;
        let big_start = 4.0 - 4.0 * k;
        let small_start = big_start + CLUSTER;
        let small_len = (SLOTS - small_start).clamp(0.0, CLUSTER);
        (big_start, CLUSTER, small_start, small_len, false)
    } else {
        // Exit left: whole formation keeps sliding left.
        // k=0: bigs 0..5, smalls 5..9 (len 4)
        // k=1: bigs -5..0, smalls 0..5 (len 5)
        let k = (p - SHRINK - GROW - TRAVEL) / EXIT;
        let big_start = -5.0 * k;
        let small_start = 5.0 - 5.0 * k;
        let small_len = if k < 0.2 { 4.0 + 5.0 * k } else { 5.0 };
        let small_len = small_len.min(SLOTS - small_start).max(0.0);
        (big_start, CLUSTER, small_start, small_len, false)
    };

    if !rightward {
        return (bs, bl, ss, sl, moving_right);
    }

    // Mirror horizontally: slot i -> (SLOTS-1 - i).
    let mirror = |start: f32, len: f32| -> (f32, f32) { (SLOTS - start - len, len) };
    let (bs2, bl2) = mirror(bs, bl);
    let (ss2, sl2) = mirror(ss, sl);
    (bs2, bl2, ss2, sl2, true)
}

/// Alpha for a slot index against a continuous range [start, start+len).
fn slot_alpha(slot: f32, start: f32, len: f32) -> f32 {
    if len <= 0.0 {
        return 0.0;
    }
    let end = start + len;
    let left = (slot + 1.0 - start).clamp(0.0, 1.0);
    let right = (end - slot).clamp(0.0, 1.0);
    (left * right).clamp(0.0, 1.0)
}

fn leading_index(start: f32, len: f32, moving_right: bool) -> Option<usize> {
    if len <= 0.0 {
        return None;
    }
    let s = start.floor();
    let e = (start + len - 0.001).floor();
    let visible_start = s.clamp(0.0, 8.0);
    let visible_end = e.clamp(0.0, 8.0);
    if visible_start > visible_end {
        return None;
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let idx = if moving_right {
        visible_end as usize
    } else {
        visible_start as usize
    };
    Some(idx)
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]
fn lerp_color(stops: &[(u8, u8, u8)], dist: f32) -> (u8, u8, u8) {
    let Some(&rest) = stops.last() else {
        return (0, 0, 0);
    };
    if dist >= (stops.len() - 1) as f32 {
        return rest;
    }
    let lo = dist.floor() as usize;
    let hi = (lo + 1).min(stops.len() - 1);
    let t = dist.fract();
    let mix = |a: u8, b: u8| -> u8 { (f32::from(a) + (f32::from(b) - f32::from(a)) * t) as u8 };
    (
        mix(stops[lo].0, stops[hi].0),
        mix(stops[lo].1, stops[hi].1),
        mix(stops[lo].2, stops[hi].2),
    )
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

    pub fn start_with_fades(fade_in: Duration, fade_out: Duration) -> Result<Self, String> {
        Self::start_with_renderer_and_fades(DefaultLoaderRenderer::default(), fade_in, fade_out)
    }

    pub fn start_with_renderer<R: OverlayRenderer>(renderer: R) -> Result<Self, String> {
        Self::start_with_renderer_and_fades(renderer, DEFAULT_FADE_IN, DEFAULT_FADE_OUT)
    }

    pub fn start_with_renderer_and_fades<R: OverlayRenderer>(
        renderer: R,
        fade_in: Duration,
        fade_out: Duration,
    ) -> Result<Self, String> {
        let (tx, rx) = mpsc::channel::<Cmd>();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(), String>>();
        let join = thread::Builder::new()
            .name("kapture-overlay".to_owned())
            .spawn(move || {
                if let Err(e) = run(rx, ready_tx.clone(), Box::new(renderer), fade_in, fade_out) {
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
    fade_in: Duration,
    fade_out: Duration,
    overlay_theme: String,
}

impl OverlayShellHook {
    pub fn new() -> Self {
        Self::with_fades(DEFAULT_FADE_IN, DEFAULT_FADE_OUT)
    }

    pub fn with_fades(fade_in: Duration, fade_out: Duration) -> Self {
        Self::with_theme(fade_in, fade_out, "dark".to_owned())
    }

    pub fn with_theme(fade_in: Duration, fade_out: Duration, overlay_theme: String) -> Self {
        Self {
            handle: std::sync::Mutex::new(None),
            fade_in: clamp_fade(fade_in),
            fade_out: clamp_fade(fade_out),
            overlay_theme,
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
        match OverlayHandle::start_with_renderer_and_fades(
            DefaultLoaderRenderer::from_terminal_theme(&self.overlay_theme),
            self.fade_in,
            self.fade_out,
        ) {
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

/// Default fade-in and fade-out durations when none are configured.
const DEFAULT_FADE_IN: Duration = Duration::from_millis(250);
const DEFAULT_FADE_OUT: Duration = Duration::from_millis(250);
/// Upper bound applied to configured fade durations.
const MAX_FADE: Duration = Duration::from_millis(2000);

fn clamp_fade(duration: Duration) -> Duration {
    duration.min(MAX_FADE)
}

fn smoothstep(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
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
    fading_out: bool,
    fade_out_start: Instant,
    fade_in: Duration,
    fade_out: Duration,
    pending_ack: Option<mpsc::Sender<Result<(), String>>>,
    renderer: Box<dyn OverlayRenderer>,
}

impl App {
    #[allow(clippy::too_many_arguments)]
    fn new(
        registry_state: RegistryState,
        output_state: OutputState,
        compositor_state: CompositorState,
        shm: Shm,
        layer_shell: LayerShell,
        renderer: Box<dyn OverlayRenderer>,
        fade_in: Duration,
        fade_out: Duration,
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
            fading_out: false,
            fade_out_start: Instant::now(),
            fade_in: clamp_fade(fade_in),
            fade_out: clamp_fade(fade_out),
            pending_ack: None,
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

    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_precision_loss,
        clippy::cast_sign_loss
    )]
    fn draw(&mut self) {
        if !self.visible {
            return;
        }
        let fade = self.fade_factor();
        if fade <= 0.0 {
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
            // The fade scale is folded into this existing swap pass (no extra
            // full-frame pass); at factor 1.0 (Hold) this stays swap-only.
            if fade >= 0.999 {
                for px in frame.pixels.as_chunks_mut::<4>().0.iter_mut() {
                    px.swap(0, 2);
                }
            } else {
                let scale = (fade * 255.0).round() as u16;
                for px in frame.pixels.as_chunks_mut::<4>().0.iter_mut() {
                    px.swap(0, 2);
                    for channel in px.iter_mut() {
                        *channel = ((u16::from(*channel) * scale + 127) / 255) as u8;
                    }
                }
            }

            buffer.attach_to(surface.layer.wl_surface()).ok();
            surface
                .layer
                .wl_surface()
                .damage_buffer(0, 0, width_i32, height_i32);
            surface.layer.commit();
        }
    }

    fn fade_factor(&self) -> f32 {
        if !self.visible {
            return 0.0;
        }
        if self.fading_out {
            let t = self.fade_out_start.elapsed().as_secs_f32() / self.fade_out.as_secs_f32();
            1.0 - smoothstep(t)
        } else {
            smoothstep(self.start_time.elapsed().as_secs_f32() / self.fade_in.as_secs_f32())
        }
    }

    fn begin_fade_out(&mut self) {
        if !self.visible || self.fading_out {
            return;
        }
        self.fading_out = true;
        self.fade_out_start = Instant::now();
        if let Some(ack) = self.pending_ack.take() {
            let _ = ack.send(Err("overlay hidden before fade-in completed".to_owned()));
        }
    }

    fn update_fades(&mut self) {
        if self.fading_out && self.fade_out_start.elapsed() >= self.fade_out {
            self.hide_surfaces();
        }
        if self.pending_ack.is_some() && self.start_time.elapsed() >= self.fade_in {
            if let Some(ack) = self.pending_ack.take() {
                let _ = ack.send(Ok(()));
            }
        }
    }

    fn hide_surfaces(&mut self) {
        self.visible = false;
        self.fading_out = false;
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
    fade_in: Duration,
    fade_out: Duration,
) -> Result<(), String> {
    let conn = Connection::connect_to_env().map_err(|e| format!("wayland connect failed: {e}"))?;
    // Keep Wayland reads non-blocking so the animation loop can tick.
    {
        use std::os::fd::AsFd as _;
        let backend = conn.backend();
        let fd = backend.poll_fd();
        if let Ok(flags) = rustix::fs::fcntl_getfl(fd.as_fd()) {
            let _ = rustix::fs::fcntl_setfl(fd.as_fd(), flags | rustix::fs::OFlags::NONBLOCK);
        }
    }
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
        fade_in,
        fade_out,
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
                    app.fading_out = false;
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
                        // Ack only after fade-in completes (see update_fades),
                        // so callers start their work once fully opaque.
                        app.pending_ack = Some(ack);
                    }
                }
                Cmd::Hide => {
                    app.begin_fade_out();
                }
                Cmd::Quit => {
                    app.exit = true;
                    app.begin_fade_out();
                }
            }
        }
        app.update_fades();
        if app.exit && !app.visible {
            break;
        }

        event_queue
            .dispatch_pending(&mut app)
            .map_err(|e| format!("wayland dispatch failed: {e}"))?;
        if app.visible {
            app.draw();
        }
        let _ = event_queue.flush();

        // Drain Wayland events without blocking (fd is set O_NONBLOCK) so the
        // animation keeps ticking.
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
