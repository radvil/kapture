use crate::adapter::{Adapter, Issue, Outcome};
use crate::error::{CoreError, Result};
use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;
use std::process::Command;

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

fn qdbus_reconfigure() {
    // Best-effort; ignore errors.
    let _ = Command::new("qdbus6")
        .args(["org.kde.KWin", "/KWin", "reconfigure"])
        .status()
        .or_else(|_| {
            Command::new("qdbus")
                .args(["org.kde.KWin", "/KWin", "reconfigure"])
                .status()
        });
}

fn has_command(name: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|paths| {
        std::env::split_paths(&paths).any(|dir| {
            let p = dir.join(name);
            fs::metadata(&p).is_ok_and(|m| m.is_file())
        })
    })
}

fn stop_plasmashell_if_possible() -> bool {
    if !has_command("systemctl") {
        return false;
    }
    Command::new("systemctl")
        .args(["--user", "stop", "plasma-plasmashell.service"])
        .status()
        .is_ok_and(|s| s.success())
}

fn start_plasmashell_if_possible() -> bool {
    if !has_command("systemctl") {
        return false;
    }
    Command::new("systemctl")
        .args(["--user", "start", "plasma-plasmashell.service"])
        .status()
        .is_ok_and(|s| s.success())
}

/// Wallpaper adapter: stores appletsrc wallpaper config section best-effort by snapshotting appletsrc.
/// Note: shares file with panel-layout; panel-layout apply also restores appletsrc.
#[derive(Debug, Default, Clone, Copy)]
pub struct WallpaperAdapter;

impl Adapter for WallpaperAdapter {
    fn id(&self) -> &'static str {
        "wallpaper"
    }
    fn capture(&self) -> Result<Value> {
        let path = config_home().join("plasma-org.kde.plasma.desktop-appletsrc");
        let content = read_file_if_exists(&path)?.unwrap_or_default();
        Ok(json!({
            "file": "plasma-org.kde.plasma.desktop-appletsrc",
            "content": content,
            "note": "full appletsrc snapshot; monitor-specific layout may require re-login/primary fallback"
        }))
    }
    fn validate(&self, saved: &Value) -> Vec<Issue> {
        let mut issues = Vec::new();
        if saved.get("content").and_then(Value::as_str).is_none() {
            issues.push(Issue::new("missing content"));
        }
        if let Some(content) = saved.get("content").and_then(Value::as_str) {
            if content.is_empty() {
                issues.push(Issue::new(
                    "wallpaper config is empty; snapshot may be incomplete",
                ));
            }
        }
        issues
    }
    fn apply(&self, saved: &Value) -> Result<Outcome> {
        let Some(content) = saved.get("content").and_then(Value::as_str) else {
            return Ok(Outcome::failed("missing content".to_owned()));
        };
        if content.is_empty() {
            return Ok(Outcome::failed(
                "wallpaper snapshot content is empty; refusing to overwrite".to_owned(),
            ));
        }
        let path = config_home().join("plasma-org.kde.plasma.desktop-appletsrc");
        let managed = stop_plasmashell_if_possible();
        write_file_atomic(&path, content)?;
        if managed {
            let started = start_plasmashell_if_possible();
            if started {
                return Ok(Outcome::applied(
                    "restored appletsrc wallpaper/layout config and restarted plasmashell"
                        .to_owned(),
                ));
            }
            return Ok(Outcome::failed(
                "restored appletsrc but failed to restart plasmashell; run `systemctl --user start plasma-plasmashell.service`".to_owned(),
            ));
        }
        Ok(Outcome::applied(
            "restored appletsrc wallpaper/layout config; restart plasmashell or re-login to fully apply".to_owned(),
        ))
    }
    fn fallback(&self) -> Value {
        json!({"file":"plasma-org.kde.plasma.desktop-appletsrc","content":"","note":"fallback does not overwrite existing wallpaper config"})
    }
}

/// Panels/docks/widgets/geometry (file-based snapshot of Plasma layout files).
#[derive(Debug, Default, Clone, Copy)]
pub struct PanelLayoutAdapter;

impl Adapter for PanelLayoutAdapter {
    fn id(&self) -> &'static str {
        "panel-layout"
    }
    fn capture(&self) -> Result<Value> {
        let appletsrc = config_home().join("plasma-org.kde.plasma.desktop-appletsrc");
        let plasmashellrc = config_home().join("plasmashellrc");
        Ok(json!({
            "appletsrc": read_file_if_exists(&appletsrc)?.unwrap_or_default(),
            "plasmashellrc": read_file_if_exists(&plasmashellrc)?.unwrap_or_default(),
            "note": "file snapshot; disconnected monitors may fall back to primary after shell restart"
        }))
    }
    fn validate(&self, saved: &Value) -> Vec<Issue> {
        let mut issues = Vec::new();
        if saved.get("appletsrc").and_then(Value::as_str).is_none() {
            issues.push(Issue::new("missing appletsrc"));
        }
        if saved.get("plasmashellrc").and_then(Value::as_str).is_none() {
            issues.push(Issue::new("missing plasmashellrc"));
        }
        if saved.get("appletsrc").and_then(Value::as_str) == Some("") {
            issues.push(Issue::new("appletsrc content is empty"));
        }
        issues
    }
    fn apply(&self, saved: &Value) -> Result<Outcome> {
        let Some(appletsrc) = saved.get("appletsrc").and_then(Value::as_str) else {
            return Ok(Outcome::failed("missing appletsrc".to_owned()));
        };
        let Some(plasmashellrc) = saved.get("plasmashellrc").and_then(Value::as_str) else {
            return Ok(Outcome::failed("missing plasmashellrc".to_owned()));
        };
        if appletsrc.is_empty() {
            return Ok(Outcome::failed(
                "panel-layout appletsrc is empty; refusing to overwrite".to_owned(),
            ));
        }
        let managed = stop_plasmashell_if_possible();
        write_file_atomic(
            &config_home().join("plasma-org.kde.plasma.desktop-appletsrc"),
            appletsrc,
        )?;
        write_file_atomic(&config_home().join("plasmashellrc"), plasmashellrc)?;
        if managed {
            let started = start_plasmashell_if_possible();
            if started {
                return Ok(Outcome::applied(
                    "restored panel/layout config files and restarted plasmashell (disconnected monitors fall back to primary on reload)".to_owned(),
                ));
            }
            return Ok(Outcome::failed(
                "restored panel/layout config files but failed to restart plasmashell; run `systemctl --user start plasma-plasmashell.service`".to_owned(),
            ));
        }
        Ok(Outcome::applied(
            "restored panel/layout config files; restart plasmashell or re-login to fully apply (disconnected monitors fall back to primary on reload)".to_owned(),
        ))
    }
    fn fallback(&self) -> Value {
        json!({"appletsrc":"", "plasmashellrc":"", "note":"fallback does not overwrite existing panel layout"})
    }
}

/// `KWin` effects and related options.
#[derive(Debug, Default, Clone, Copy)]
pub struct KwinEffectsAdapter;

impl Adapter for KwinEffectsAdapter {
    fn id(&self) -> &'static str {
        "kwin-effects"
    }
    fn capture(&self) -> Result<Value> {
        let path = config_home().join("kwinrc");
        let content = read_file_if_exists(&path)?.unwrap_or_default();
        Ok(json!({"file":"kwinrc","content":content}))
    }
    fn validate(&self, saved: &Value) -> Vec<Issue> {
        let mut issues = Vec::new();
        if saved.get("content").and_then(Value::as_str).is_none() {
            issues.push(Issue::new("missing content"));
        }
        if saved.get("content").and_then(Value::as_str) == Some("") {
            issues.push(Issue::new("kwinrc content is empty"));
        }
        issues
    }
    fn apply(&self, saved: &Value) -> Result<Outcome> {
        let Some(content) = saved.get("content").and_then(Value::as_str) else {
            return Ok(Outcome::failed("missing content".to_owned()));
        };
        if content.is_empty() {
            return Ok(Outcome::failed(
                "kwinrc snapshot content is empty; refusing to overwrite".to_owned(),
            ));
        }
        write_file_atomic(&config_home().join("kwinrc"), content)?;
        qdbus_reconfigure();
        Ok(Outcome::applied(
            "restored kwinrc and requested KWin reconfigure".to_owned(),
        ))
    }
    fn fallback(&self) -> Value {
        json!({"file":"kwinrc","content":""})
    }
}

/// Window rules.
#[derive(Debug, Default, Clone, Copy)]
pub struct WindowRulesAdapter;

impl Adapter for WindowRulesAdapter {
    fn id(&self) -> &'static str {
        "window-rules"
    }
    fn capture(&self) -> Result<Value> {
        let path = config_home().join("kwinrulesrc");
        let content = read_file_if_exists(&path)?.unwrap_or_default();
        Ok(json!({"file":"kwinrulesrc","content":content}))
    }
    fn validate(&self, saved: &Value) -> Vec<Issue> {
        let mut issues = Vec::new();
        if saved.get("content").and_then(Value::as_str).is_none() {
            issues.push(Issue::new("missing content"));
        }
        if saved.get("content").and_then(Value::as_str) == Some("") {
            issues.push(Issue::new("window rules content is empty"));
        }
        issues
    }
    fn apply(&self, saved: &Value) -> Result<Outcome> {
        let Some(content) = saved.get("content").and_then(Value::as_str) else {
            return Ok(Outcome::failed("missing content".to_owned()));
        };
        write_file_atomic(&config_home().join("kwinrulesrc"), content)?;
        qdbus_reconfigure();
        Ok(Outcome::applied(
            "restored kwinrulesrc and requested KWin reconfigure".to_owned(),
        ))
    }
    fn fallback(&self) -> Value {
        json!({"file":"kwinrulesrc","content":""})
    }
}

pub fn all_layout_adapters() -> Vec<Box<dyn Adapter>> {
    vec![
        Box::new(WallpaperAdapter),
        Box::new(PanelLayoutAdapter),
        Box::new(KwinEffectsAdapter),
        Box::new(WindowRulesAdapter),
    ]
}
