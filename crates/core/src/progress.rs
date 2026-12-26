#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProgressEvent {
    Info(String),
    Step { category: String, message: String },
    Warning(String),
}

pub trait ProgressSink {
    fn on_progress(&self, event: ProgressEvent);
}

#[derive(Debug, Default, Clone, Copy)]
pub struct NoopProgress;

impl ProgressSink for NoopProgress {
    fn on_progress(&self, _event: ProgressEvent) {}
}

/// Frontend-provided prompt/confirmation hook (used by save/apply flows in later milestones).
pub trait Prompter {
    fn confirm(&self, message: &str) -> bool;
}

#[derive(Debug, Default, Clone, Copy)]
pub struct DenyPrompter;

impl Prompter for DenyPrompter {
    fn confirm(&self, _message: &str) -> bool {
        false
    }
}

/// Hook used by apply/reset around a plasmashell restart window (e.g. overlay).
pub trait ShellRestartHook {
    /// Called before stopping plasmashell. Blocks until ready.
    /// Returns true when active and `end()` must be called.
    fn begin(&self, progress: &dyn ProgressSink) -> bool;
    /// Called after plasmashell restart/recovery finishes.
    fn end(&self, progress: &dyn ProgressSink);
}

#[derive(Debug, Default, Clone, Copy)]
pub struct NoopShellRestartHook;

impl ShellRestartHook for NoopShellRestartHook {
    fn begin(&self, _progress: &dyn ProgressSink) -> bool {
        false
    }
    fn end(&self, _progress: &dyn ProgressSink) {}
}
