#![allow(
    dead_code,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::format_push_string,
    clippy::match_same_arms,
    clippy::needless_pass_by_value
)]

use std::io::{IsTerminal, Write};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::thread;
use std::time::Duration;

pub struct TtyLoader {
    stop: Arc<AtomicBool>,
    join: Option<thread::JoinHandle<()>>,
    is_tty: bool,
}

impl TtyLoader {
    pub fn start() -> Self {
        let is_tty = std::io::stderr().is_terminal();
        let stop = Arc::new(AtomicBool::new(false));
        let stop2 = Arc::clone(&stop);
        let join = if is_tty {
            Some(thread::spawn(move || run(stop2)))
        } else {
            // Fallback: plain line once.
            eprintln!("please wait...");
            None
        };
        Self { stop, join, is_tty }
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
        if self.is_tty {
            // Clear line.
            let mut err = std::io::stderr();
            let _ = write!(err, "\r\x1b[2K");
            let _ = err.flush();
        }
    }
}

impl Drop for TtyLoader {
    fn drop(&mut self) {
        self.stop();
    }
}

fn run(stop: Arc<AtomicBool>) {
    let mut tick: usize = 0;
    let frames = 24_usize;
    let mut err = std::io::stderr();
    while !stop.load(Ordering::Relaxed) {
        let line = render_frame(tick, frames);
        let _ = write!(err, "\r\x1b[2K{line}");
        let _ = err.flush();
        tick = (tick + 1) % frames;
        thread::sleep(Duration::from_millis(100));
    }
}

fn render_frame(tick: usize, frames: usize) -> String {
    let use_color = std::env::var_os("NO_COLOR").is_none();

    // 5-cell bar + 3 dots = 8 positions. Animate a bright head sweeping across.
    let total = 8_usize;
    let head = tick % total;

    let mut out = String::new();

    // Bar: 5 full blocks with decay from head position.
    for i in 0..5 {
        let dist = dist_forward(head, i, total);
        let (r, g, b) = bar_color(dist);
        if use_color {
            out.push_str(&format!("\x1b[38;2;{r};{g};{b}m█\x1b[0m"));
        } else {
            out.push(bar_ascii(dist));
        }
    }

    // 3 trailing dots
    for i in 0..3 {
        let idx = 5 + i;
        let dist = dist_forward(head, idx, total);
        let (r, g, b) = dot_color(dist);
        if use_color {
            out.push_str(&format!("\x1b[38;2;{r};{g};{b}m▪\x1b[0m"));
        } else {
            out.push(dot_ascii(dist));
        }
    }

    // gap + label
    out.push_str("  ");
    if use_color {
        // "please" slightly brighter, "wait..." slightly dimmer. Subtle breathing on dots/label.
        let pulse = ((tick as f32 / frames as f32) * std::f32::consts::TAU).sin() * 0.5 + 0.5;
        let please = lerp_gray(185, 220, pulse);
        let wait = lerp_gray(120, 155, pulse);
        out.push_str(&format!(
            "\x1b[38;2;{please};{please};{please}mplease\x1b[0m \x1b[38;2;{wait};{wait};{wait}mwait...\x1b[0m"
        ));
    } else {
        out.push_str("please wait...");
    }

    out
}

fn dist_forward(head: usize, pos: usize, total: usize) -> usize {
    // distance behind head in forward stream (0 = head)
    (head + total - pos) % total
}

fn bar_color(dist: usize) -> (u8, u8, u8) {
    // bright burnt orange/coral at head, then decay.
    match dist {
        0 => (255, 140, 90), // bright burnt orange/coral
        1 => (210, 95, 55),  // rust/terracotta
        2 => (140, 55, 35),  // dark mahogany/brown
        3 => (85, 38, 28),   // deep brown
        4 => (55, 30, 24),   // very dark espresso
        _ => (45, 28, 24),   // resting dark
    }
}

fn dot_color(dist: usize) -> (u8, u8, u8) {
    match dist {
        0 => (220, 110, 70), // lit dot
        1 => (150, 70, 45),
        2 => (95, 48, 34),
        _ => (70, 40, 32), // muted rust/brown
    }
}

fn bar_ascii(dist: usize) -> char {
    match dist {
        0 => '█',
        1 => '▓',
        2 => '▒',
        3 | 4 => '░',
        _ => '░',
    }
}

fn dot_ascii(dist: usize) -> char {
    match dist {
        0 | 1 => '*',
        _ => '.',
    }
}

fn lerp_gray(a: u8, b: u8, t: f32) -> u8 {
    let v = f32::from(a) + (f32::from(b) - f32::from(a)) * t;
    v.clamp(0.0, 255.0) as u8
}
