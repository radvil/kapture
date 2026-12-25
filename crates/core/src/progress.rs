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
