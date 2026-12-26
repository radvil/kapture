use indicatif::{ProgressBar, ProgressStyle};
use kapture_core::progress::{ProgressEvent, ProgressSink};
use std::io::IsTerminal;
use std::time::Duration;

pub fn colors_enabled() -> bool {
    std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none()
}

pub fn paint(text: &str, code: &str) -> String {
    if colors_enabled() {
        format!("\x1b[{code}m{text}\x1b[0m")
    } else {
        text.to_owned()
    }
}

pub fn green(text: &str) -> String {
    paint(text, "32")
}
pub fn yellow(text: &str) -> String {
    paint(text, "33")
}
pub fn red(text: &str) -> String {
    paint(text, "31")
}

pub fn blue(text: &str) -> String {
    paint(text, "34")
}

pub fn dim(text: &str) -> String {
    paint(text, "2")
}

pub fn bold(text: &str) -> String {
    paint(text, "1")
}

pub fn blue_chip(text: &str) -> String {
    if colors_enabled() {
        format!("\x1b[44;97m {text} \x1b[0m")
    } else {
        text.to_owned()
    }
}

pub fn ok_prefix() -> String {
    green("✓")
}
pub fn warn_prefix() -> String {
    yellow("!")
}
pub fn info_prefix() -> String {
    blue("•")
}

pub struct ApplyProgress {
    spinner: Option<ProgressBar>,
}

impl ApplyProgress {
    pub fn new(message: &str) -> Self {
        Self::with_spinner(message, true)
    }

    pub fn plain(message: &str) -> Self {
        Self::with_spinner(message, false)
    }

    fn with_spinner(message: &str, spinner: bool) -> Self {
        let enabled = std::io::stderr().is_terminal() && std::env::var_os("NO_COLOR").is_none();
        let bar = if spinner && std::io::stderr().is_terminal() {
            let pb = ProgressBar::new_spinner();
            let template = if enabled {
                "{spinner:.cyan} {msg}"
            } else {
                "{msg}"
            };
            pb.set_style(
                ProgressStyle::with_template(template)
                    .unwrap_or_else(|_| ProgressStyle::default_spinner()),
            );
            if enabled {
                pb.enable_steady_tick(Duration::from_millis(80));
            }
            pb.set_message(message.to_owned());
            Some(pb)
        } else {
            eprintln!("{} {message}", info_prefix());
            None
        };
        Self { spinner: bar }
    }

    pub fn step(&self, category: &str, message: &str) {
        let styled_msg =
            if std::io::stderr().is_terminal() && std::env::var_os("NO_COLOR").is_none() {
                format!("\x1b[2m{message}\x1b[0m")
            } else {
                message.to_owned()
            };
        if let Some(pb) = &self.spinner {
            pb.set_message(format!("{category}: {styled_msg}"));
        } else {
            eprintln!("[{category}] {styled_msg}");
        }
    }

    pub fn info(&self, message: &str) {
        if let Some(pb) = &self.spinner {
            pb.println(format!("{} {message}", info_prefix()));
        } else {
            eprintln!("[info] {message}");
        }
    }

    pub fn warn(&self, message: &str) {
        if let Some(pb) = &self.spinner {
            pb.println(format!("{} {message}", warn_prefix()));
        } else {
            eprintln!("[warn] {message}");
        }
    }

    pub fn finish_success(&self, message: &str) {
        if let Some(pb) = &self.spinner {
            pb.finish_with_message(format!("{} {message}", ok_prefix()));
        } else {
            eprintln!("{message}");
        }
    }

    pub fn finish_clear(&self) {
        if let Some(pb) = &self.spinner {
            pb.finish_and_clear();
        }
    }
}

impl ProgressSink for ApplyProgress {
    fn on_progress(&self, event: ProgressEvent) {
        match event {
            ProgressEvent::Info(msg) => self.info(&msg),
            ProgressEvent::Step { category, message } => self.step(&category, &message),
            ProgressEvent::Warning(msg) => self.warn(&msg),
        }
    }
}
