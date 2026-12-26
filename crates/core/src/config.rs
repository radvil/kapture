use serde::{Deserialize, Serialize};

pub const DEFAULT_MAX_SNAPSHOTS: u32 = 10;
pub const DEFAULT_FADE_MS: u64 = 400;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    #[serde(default = "default_max_snapshots")]
    pub max_snapshots: u32,
    #[serde(default = "default_fade_ms")]
    pub fade_in_ms: u64,
    #[serde(default = "default_fade_ms")]
    pub fade_out_ms: u64,
}

fn default_max_snapshots() -> u32 {
    DEFAULT_MAX_SNAPSHOTS
}

fn default_fade_ms() -> u64 {
    DEFAULT_FADE_MS
}

impl Default for Config {
    fn default() -> Self {
        Self {
            max_snapshots: DEFAULT_MAX_SNAPSHOTS,
            fade_in_ms: DEFAULT_FADE_MS,
            fade_out_ms: DEFAULT_FADE_MS,
        }
    }
}
