use crate::config::Config;
use crate::error::{CoreError, Result};
use crate::lock::FileLock;
use crate::snapshot::{is_valid_name, Snapshot};
use crate::state::AppState;
use directories::ProjectDirs;
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use tempfile::NamedTempFile;

#[derive(Debug, Clone)]
pub struct Paths {
    pub config_file: PathBuf,
    pub snapshots_dir: PathBuf,
    pub state_file: PathBuf,
    pub lock_file: PathBuf,
}

impl Paths {
    pub fn discover() -> Result<Self> {
        let dirs = ProjectDirs::from("", "", "kapture").ok_or_else(|| {
            CoreError::io(
                PathBuf::from("<home>"),
                std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "could not resolve home directory",
                ),
            )
        })?;

        let config_dir = dirs.config_dir().to_path_buf();
        let data_dir = dirs.data_dir().to_path_buf();
        let state_dir = dirs
            .state_dir()
            .map_or_else(|| data_dir.join("state"), Path::to_path_buf);

        Ok(Self {
            config_file: config_dir.join("config.json"),
            snapshots_dir: data_dir.join("snapshots"),
            state_file: state_dir.join("state.json"),
            lock_file: state_dir.join("kapture.lock"),
        })
    }

    pub fn snapshot_file(&self, name: &str) -> Result<PathBuf> {
        validate_name(name)?;
        Ok(self.snapshots_dir.join(format!("{name}.json")))
    }
}

pub struct Store {
    paths: Paths,
}

impl Store {
    pub fn new(paths: Paths) -> Self {
        Self { paths }
    }

    pub fn discover() -> Result<Self> {
        Ok(Self::new(Paths::discover()?))
    }

    pub fn paths(&self) -> &Paths {
        &self.paths
    }

    pub fn acquire_lock(&self) -> Result<FileLock> {
        FileLock::acquire(&self.paths.lock_file)
    }

    pub fn load_config(&self) -> Result<Config> {
        read_json_or_default(&self.paths.config_file)
    }

    pub fn save_config(&self, _lock: &FileLock, config: &Config) -> Result<()> {
        write_json_atomic(&self.paths.config_file, config)
    }

    pub fn load_state(&self) -> Result<AppState> {
        read_json_or_default(&self.paths.state_file)
    }

    pub fn save_state(&self, _lock: &FileLock, state: &AppState) -> Result<()> {
        write_json_atomic(&self.paths.state_file, state)
    }

    pub fn load_snapshot(&self, name: &str) -> Result<Snapshot> {
        let path = self.paths.snapshot_file(name)?;
        if !path.exists() {
            return Err(CoreError::SnapshotNotFound {
                name: name.to_owned(),
            });
        }
        read_json(&path)
    }

    pub fn save_snapshot(&self, _lock: &FileLock, snapshot: &Snapshot) -> Result<()> {
        validate_name(&snapshot.name)?;
        let path = self.paths.snapshot_file(&snapshot.name)?;
        write_json_atomic(&path, snapshot)
    }

    pub fn delete_snapshot(&self, _lock: &FileLock, name: &str) -> Result<()> {
        let path = self.paths.snapshot_file(name)?;
        if !path.exists() {
            return Err(CoreError::SnapshotNotFound {
                name: name.to_owned(),
            });
        }
        fs::remove_file(&path).map_err(|source| CoreError::io(&path, source))
    }

    pub fn list_snapshots(&self) -> Result<Vec<Snapshot>> {
        if !self.paths.snapshots_dir.exists() {
            return Ok(Vec::new());
        }

        let mut snapshots = Vec::new();
        let entries = fs::read_dir(&self.paths.snapshots_dir)
            .map_err(|source| CoreError::io(&self.paths.snapshots_dir, source))?;
        for entry in entries {
            let entry = entry.map_err(|source| CoreError::io(&self.paths.snapshots_dir, source))?;
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
                continue;
            }
            let snapshot: Snapshot = read_json(&path)?;
            snapshots.push(snapshot);
        }
        snapshots.sort_by(|a, b| a.created_at.cmp(&b.created_at).then(a.name.cmp(&b.name)));
        Ok(snapshots)
    }

    pub fn snapshot_exists(&self, name: &str) -> Result<bool> {
        let path = self.paths.snapshot_file(name)?;
        Ok(path.exists())
    }
}

fn validate_name(name: &str) -> Result<()> {
    if is_valid_name(name) {
        Ok(())
    } else {
        Err(CoreError::InvalidName {
            name: name.to_owned(),
        })
    }
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let bytes = fs::read(path).map_err(|source| CoreError::io(path, source))?;
    serde_json::from_slice(&bytes).map_err(|source| CoreError::json(path, source))
}

fn read_json_or_default<T: DeserializeOwned + Default>(path: &Path) -> Result<T> {
    if !path.exists() {
        return Ok(T::default());
    }
    read_json(path)
}

fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let parent = path.parent().ok_or_else(|| {
        CoreError::io(
            path,
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "path has no parent directory",
            ),
        )
    })?;
    fs::create_dir_all(parent).map_err(|source| CoreError::io(parent, source))?;

    let mut tmp = NamedTempFile::new_in(parent).map_err(|source| CoreError::io(parent, source))?;
    serde_json::to_writer_pretty(&mut tmp, value)
        .map_err(|source| CoreError::json(path, source))?;
    tmp.write_all(b"\n")
        .map_err(|source| CoreError::io(path, source))?;
    tmp.as_file()
        .sync_all()
        .map_err(|source| CoreError::io(path, source))?;
    tmp.persist(path)
        .map_err(|err| CoreError::io(path, err.error))?;
    Ok(())
}
