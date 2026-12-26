use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    #[error("I/O error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("failed to parse JSON at {path}: {source}. Check that the file is valid JSON and not partially written.")]
    Json {
        path: PathBuf,
        #[source]
        source: serde_json::Error,
    },

    #[error("invalid snapshot name '{name}': use lowercase letters, digits, '-' or '_' (example: my-setup_1)")]
    InvalidName { name: String },

    #[error("snapshot not found: '{name}'. Run `kapture list` to see available snapshots.")]
    SnapshotNotFound { name: String },

    #[error("snapshot already exists: '{name}'. Choose a different name, or use `kapture update {name}` / remove it first.")]
    SnapshotExists { name: String },

    #[error("snapshot limit reached ({limit}); no unpinned snapshot can be removed automatically. Remove/unpin a snapshot or increase maxSnapshots in config.")]
    SnapshotLimitReached { limit: u32 },

    #[error("operation lock is already held: {path}. Another kapture process may be running; if not, remove the stale lock file.")]
    Locked { path: PathBuf },

    #[error("cannot delete source snapshot '{name}' to make room (limit {limit}) because it is the snapshot being applied. Skip saving or cancel.")]
    CannotDeleteSource { name: String, limit: u32 },

    #[error("{0}")]
    Message(String),
}

pub type Result<T> = std::result::Result<T, CoreError>;

impl CoreError {
    pub fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::Io {
            path: path.into(),
            source,
        }
    }

    pub fn json(path: impl Into<PathBuf>, source: serde_json::Error) -> Self {
        Self::Json {
            path: path.into(),
            source,
        }
    }
}
