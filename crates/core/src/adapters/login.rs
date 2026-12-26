use crate::adapter::{Adapter, Issue, Outcome};
use crate::error::{CoreError, Result};
use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

fn config_home() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_else(|| PathBuf::from(".config"))
}

fn read_file_if_exists(path: &PathBuf) -> Result<Option<String>> {
    if !path.exists() {
        return Ok(None);
    }
    fs::read_to_string(path)
        .map(Some)
        .map_err(|source| CoreError::io(path, source))
}

fn write_file_atomic(path: &PathBuf, content: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|source| CoreError::io(parent, source))?;
    }
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, content).map_err(|source| CoreError::io(&tmp, source))?;
    fs::rename(&tmp, path).map_err(|source| CoreError::io(path, source))
}

#[derive(Debug, Default, Clone, Copy)]
pub struct LockScreenAdapter;

impl Adapter for LockScreenAdapter {
    fn id(&self) -> &'static str {
        "lock-screen"
    }
    fn capture(&self) -> Result<Value> {
        let path = config_home().join("kscreenlockerrc");
        let content = read_file_if_exists(&path)?.unwrap_or_default();
        Ok(json!({"file":"kscreenlockerrc","content":content}))
    }
    fn validate(&self, saved: &Value) -> Vec<Issue> {
        let mut issues = Vec::new();
        match saved.get("content").and_then(Value::as_str) {
            None => issues.push(Issue::new("missing content")),
            Some("") => issues.push(Issue::new("lock screen config is empty")),
            Some(_) => {}
        }
        issues
    }
    fn apply(&self, saved: &Value) -> Result<Outcome> {
        let Some(content) = saved.get("content").and_then(Value::as_str) else {
            return Ok(Outcome::failed("missing content".to_owned()));
        };
        if content.is_empty() {
            return Ok(Outcome::failed(
                "lock screen snapshot content is empty; refusing to overwrite".to_owned(),
            ));
        }
        write_file_atomic(&config_home().join("kscreenlockerrc"), content)?;
        Ok(Outcome::applied(
            "restored kscreenlockerrc (lock screen wallpaper/options)".to_owned(),
        ))
    }
    fn fallback(&self) -> Value {
        json!({"file":"kscreenlockerrc","content":""})
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct LoginScreenAdapter;

impl Adapter for LoginScreenAdapter {
    fn id(&self) -> &'static str {
        "login-screen"
    }
    fn capture(&self) -> Result<Value> {
        // Best-effort: read allowlisted files directly when possible.
        let etc = fs::read_to_string("/etc/plasmalogin.conf").unwrap_or_default();
        let var =
            fs::read_to_string("/var/lib/plasmalogin/.config/plasmalogin.conf").unwrap_or_default();
        Ok(json!({
            "etc": etc,
            "var": var,
            "note": "Plasma Login Manager does not support themes; only config/wallpaper-related settings are captured"
        }))
    }
    fn validate(&self, saved: &Value) -> Vec<Issue> {
        let mut issues = Vec::new();
        match saved.get("etc").and_then(Value::as_str) {
            None => issues.push(Issue::new("missing etc")),
            Some("") => issues.push(Issue::new("etc config is empty")),
            Some(_) => {}
        }
        match saved.get("var").and_then(Value::as_str) {
            None => issues.push(Issue::new("missing var")),
            Some("") => issues.push(Issue::new("var config is empty")),
            Some(_) => {}
        }
        issues
    }
    fn apply(&self, saved: &Value) -> Result<Outcome> {
        let Some(etc) = saved.get("etc").and_then(Value::as_str) else {
            return Ok(Outcome::failed("missing etc".to_owned()));
        };
        let Some(var) = saved.get("var").and_then(Value::as_str) else {
            return Ok(Outcome::failed("missing var".to_owned()));
        };
        if etc.is_empty() || var.is_empty() {
            return Ok(Outcome::failed(
                "login screen snapshot is incomplete (empty etc/var); refusing to overwrite"
                    .to_owned(),
            ));
        }

        // Restricted helper via sudo; JSON payload on stdin (no shell interpolation).
        let payload = json!({"etc": etc, "var": var}).to_string();
        let mut child = match Command::new("sudo")
            .args(["kapture-helper", "login-apply"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
        {
            Ok(child) => child,
            Err(err) => {
                return Ok(Outcome::failed(format!(
                    "could not run `sudo kapture-helper login-apply` (login screen not applied): {err}. Ensure sudo and kapture-helper are installed."
                )))
            }
        };

        if let Some(stdin) = child.stdin.as_mut() {
            if let Err(err) = stdin.write_all(payload.as_bytes()) {
                return Ok(Outcome::failed(format!(
                    "failed to send login payload to helper: {err}"
                )));
            }
        }

        let output = match child.wait_with_output() {
            Ok(output) => output,
            Err(err) => return Ok(Outcome::failed(format!("helper wait failed: {err}"))),
        };

        if output.status.success() {
            Ok(Outcome::applied(
                "applied login screen config via restricted helper (sudo kapture-helper login-apply)".to_owned(),
            ))
        } else {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
            let msg = if stderr.is_empty() {
                format!(
                    "sudo/helper refused or failed ({}) while running `sudo kapture-helper login-apply`",
                    output.status
                )
            } else {
                format!(
                    "sudo/helper refused or failed ({}) while running `sudo kapture-helper login-apply`: {}",
                    output.status, stderr
                )
            };
            Ok(Outcome::failed(format!(
                "{msg}. Login screen was not applied; other categories were not rolled back."
            )))
        }
    }
    fn fallback(&self) -> Value {
        json!({"etc":"", "var":"", "note":"fallback does not overwrite login manager config"})
    }
}

pub fn all_login_adapters() -> Vec<Box<dyn Adapter>> {
    vec![Box::new(LockScreenAdapter), Box::new(LoginScreenAdapter)]
}
