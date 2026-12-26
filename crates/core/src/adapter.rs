use crate::error::Result;
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutcomeStatus {
    Applied,
    Fallback,
    Skipped,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub status: OutcomeStatus,
    pub message: String,
}

impl Outcome {
    pub fn applied(message: impl Into<String>) -> Self {
        Self {
            status: OutcomeStatus::Applied,
            message: message.into(),
        }
    }

    pub fn fallback(message: impl Into<String>) -> Self {
        Self {
            status: OutcomeStatus::Fallback,
            message: message.into(),
        }
    }

    pub fn skipped(message: impl Into<String>) -> Self {
        Self {
            status: OutcomeStatus::Skipped,
            message: message.into(),
        }
    }

    pub fn failed(message: impl Into<String>) -> Self {
        Self {
            status: OutcomeStatus::Failed,
            message: message.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    pub message: String,
}

impl Issue {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

pub trait Adapter {
    fn id(&self) -> &'static str;
    fn capture(&self) -> Result<Value>;
    fn validate(&self, saved: &Value) -> Vec<Issue>;
    fn apply(&self, saved: &Value) -> Result<Outcome>;
    fn fallback(&self) -> Value;
    /// Whether applying this adapter may require a plasmashell restart.
    fn requires_plasmashell_restart(&self) -> bool {
        false
    }
}
