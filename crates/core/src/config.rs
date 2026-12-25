use serde::{Deserialize, Serialize};

pub const DEFAULT_MAX_SNAPSHOTS: u32 = 10;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    #[serde(default = "default_max_snapshots")]
    pub max_snapshots: u32,
}

fn default_max_snapshots() -> u32 {
    DEFAULT_MAX_SNAPSHOTS
}

impl Default for Config {
    fn default() -> Self {
        Self {
            max_snapshots: DEFAULT_MAX_SNAPSHOTS,
        }
    }
}
