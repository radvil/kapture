use crate::error::{CoreError, Result};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

/// Advisory process lock using atomic lock-file creation with stale-PID recovery.
#[derive(Debug)]
pub struct FileLock {
    path: PathBuf,
}

impl FileLock {
    pub fn acquire(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref().to_path_buf();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|source| CoreError::io(parent, source))?;
        }

        match try_create_lock(&path) {
            Ok(lock) => Ok(lock),
            Err(CoreError::Locked { .. }) if is_stale_lock(&path) => {
                // Best-effort stale lock recovery (crashed process). Remove and retry once.
                let _ = fs::remove_file(&path);
                try_create_lock(&path)
            }
            Err(err) => Err(err),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for FileLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

fn try_create_lock(path: &Path) -> Result<FileLock> {
    match OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(mut file) => {
            let pid = std::process::id();
            let _ = writeln!(file, "pid={pid}");
            Ok(FileLock {
                path: path.to_path_buf(),
            })
        }
        Err(source) if source.kind() == std::io::ErrorKind::AlreadyExists => {
            Err(CoreError::Locked {
                path: path.to_path_buf(),
            })
        }
        Err(source) => Err(CoreError::io(path, source)),
    }
}

fn is_stale_lock(path: &Path) -> bool {
    let Ok(contents) = fs::read_to_string(path) else {
        return false;
    };
    let Some(pid) = parse_pid(&contents) else {
        return false;
    };
    !pid_is_running(pid)
}

fn parse_pid(contents: &str) -> Option<u32> {
    contents
        .lines()
        .find_map(|line| line.trim().strip_prefix("pid="))
        .and_then(|value| value.trim().parse::<u32>().ok())
}

fn pid_is_running(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}
