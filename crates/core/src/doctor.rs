use std::env;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Overall status for a single doctor check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckStatus {
    Ok,
    Warning,
    Missing,
}

/// A single environment or dependency check result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckResult {
    pub name: String,
    pub status: CheckStatus,
    pub details: String,
}

impl CheckResult {
    fn ok(name: impl Into<String>, details: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            status: CheckStatus::Ok,
            details: details.into(),
        }
    }

    fn warning(name: impl Into<String>, details: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            status: CheckStatus::Warning,
            details: details.into(),
        }
    }

    fn missing(name: impl Into<String>, details: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            status: CheckStatus::Missing,
            details: details.into(),
        }
    }
}

/// Report produced by [`run_doctor`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DoctorReport {
    pub checks: Vec<CheckResult>,
}

impl DoctorReport {
    /// Returns true when no check is missing.
    pub fn is_ready(&self) -> bool {
        !self
            .checks
            .iter()
            .any(|check| check.status == CheckStatus::Missing)
    }
}

/// Runs environment checks needed by kapture.
pub fn run_doctor() -> DoctorReport {
    let mut checks = Vec::new();
    checks.push(check_plasma_version());
    checks.extend(check_required_commands());
    checks.extend(check_login_manager());
    DoctorReport { checks }
}

fn check_plasma_version() -> CheckResult {
    let name = "Plasma version";
    let Some(path) = find_command("plasmashell") else {
        return CheckResult::missing(name, "plasmashell not found in PATH");
    };

    match Command::new(path).arg("--version").output() {
        Ok(output) if output.status.success() => {
            let text = combined_output(&output.stdout, &output.stderr);
            let version = parse_plasma_version(&text).unwrap_or_else(|| text.trim().to_owned());
            if version.is_empty() {
                CheckResult::warning(name, "plasmashell --version returned no version text")
            } else {
                CheckResult::ok(name, version)
            }
        }
        Ok(output) => {
            let text = combined_output(&output.stdout, &output.stderr);
            let details = if text.trim().is_empty() {
                format!("plasmashell --version exited with {}", output.status)
            } else {
                format!(
                    "plasmashell --version exited with {}: {}",
                    output.status,
                    text.trim()
                )
            };
            CheckResult::warning(name, details)
        }
        Err(err) => {
            CheckResult::warning(name, format!("failed to run plasmashell --version: {err}"))
        }
    }
}

fn parse_plasma_version(output: &str) -> Option<String> {
    let line = output
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())?;
    // Common format: "plasmashell 6.3.4"
    let version = line
        .split_whitespace()
        .find(|part| part.chars().next().is_some_and(|c| c.is_ascii_digit()))?;
    Some(format!("Plasma {version}"))
}

fn check_required_commands() -> Vec<CheckResult> {
    const REQUIRED: &[&str] = &[
        "plasmashell",
        "kreadconfig6",
        "kwriteconfig6",
        "plasma-apply-lookandfeel",
        "plasma-apply-colorscheme",
        "plasma-apply-desktoptheme",
        "plasma-apply-cursortheme",
        "plasma-apply-wallpaperimage",
        "systemctl",
        "kpackagetool6",
    ];

    let mut results = Vec::new();
    for command in REQUIRED {
        results.push(check_command(command));
    }

    // qdbus can be named qdbus6 or qdbus depending on distro.
    results.push(check_qdbus());
    results
}

fn check_command(command: &str) -> CheckResult {
    match find_command(command) {
        Some(path) => CheckResult::ok(format!("command: {command}"), path.display().to_string()),
        None => CheckResult::missing(
            format!("command: {command}"),
            "not found in PATH (required for snapshot capture/apply workflows)",
        ),
    }
}

fn check_qdbus() -> CheckResult {
    for command in ["qdbus6", "qdbus"] {
        if let Some(path) = find_command(command) {
            return CheckResult::ok("command: qdbus6/qdbus", path.display().to_string());
        }
    }
    CheckResult::missing(
        "command: qdbus6/qdbus",
        "neither qdbus6 nor qdbus was found in PATH (required for D-Bus/KWin operations)",
    )
}

fn check_login_manager() -> Vec<CheckResult> {
    let mut results = Vec::new();

    match find_command("plasmalogin") {
        Some(path) => results.push(CheckResult::ok(
            "login manager: plasmalogin",
            path.display().to_string(),
        )),
        None => results.push(CheckResult::warning(
            "login manager: plasmalogin",
            "plasmalogin binary not found in PATH (login-screen apply requires Plasma Login Manager)",
        )),
    }

    let etc = Path::new("/etc/plasmalogin.conf");
    results.push(check_path("login manager: /etc/plasmalogin.conf", etc));

    let var_dir = Path::new("/var/lib/plasmalogin");
    results.push(check_path("login manager: /var/lib/plasmalogin", var_dir));

    results
}

fn check_path(name: &str, path: &Path) -> CheckResult {
    match fs::metadata(path) {
        Ok(meta) => {
            let kind = if meta.is_dir() {
                "directory"
            } else if meta.is_file() {
                "file"
            } else {
                "path"
            };
            CheckResult::ok(name, format!("{kind} exists: {}", path.display()))
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => CheckResult::warning(
            name,
            format!(
                "not found: {} (may appear after Plasma Login Manager is configured)",
                path.display()
            ),
        ),
        Err(err) => {
            CheckResult::warning(name, format!("could not inspect {}: {err}", path.display()))
        }
    }
}

fn find_command(command: &str) -> Option<PathBuf> {
    let path_var = env::var_os("PATH")?;
    find_command_in_paths(command, env::split_paths(&path_var))
}

fn find_command_in_paths<I, P>(command: &str, paths: I) -> Option<PathBuf>
where
    I: IntoIterator<Item = P>,
    P: AsRef<Path>,
{
    let command = OsStr::new(command);
    paths.into_iter().find_map(|dir| {
        let candidate = dir.as_ref().join(command);
        is_executable_file(&candidate).then_some(candidate)
    })
}

fn is_executable_file(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|meta| meta.is_file() && is_executable(&meta))
}

#[cfg(unix)]
fn is_executable(meta: &fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn is_executable(_meta: &fs::Metadata) -> bool {
    true
}

fn combined_output(stdout: &[u8], stderr: &[u8]) -> String {
    let stdout = String::from_utf8_lossy(stdout);
    let stderr = String::from_utf8_lossy(stderr);
    if stdout.trim().is_empty() {
        stderr.into_owned()
    } else if stderr.trim().is_empty() {
        stdout.into_owned()
    } else {
        format!("{}\n{}", stdout.trim(), stderr.trim())
    }
}
