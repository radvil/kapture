use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    #[error("I/O error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("JSON error at {path}: {source}")]
    Json {
        path: PathBuf,
        #[source]
        source: serde_json::Error,
    },

    #[error("invalid snapshot name '{name}': use lowercase letters, digits, '-' or '_'")]
    InvalidName { name: String },

    #[error("snapshot not found: {name}")]
    SnapshotNotFound { name: String },

    #[error("snapshot already exists: {name}")]
    SnapshotExists { name: String },

    #[error("snapshot limit reached ({limit}); no unpinned snapshot can be removed automatically")]
    SnapshotLimitReached { limit: u32 },

    #[error("operation lock is already held: {path}")]
    Locked { path: PathBuf },

    #[error("cannot delete source snapshot '{name}' to make room (limit {limit}); choose another unpinned snapshot or cancel")]
    CannotDeleteSource { name: String, limit: u32 },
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
