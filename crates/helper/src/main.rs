use serde_json::Value;
use std::fs;
use std::io::{self, Read};
use std::path::Path;
use std::process::ExitCode;

const ETC_CONF: &str = "/etc/plasmalogin.conf";
const VAR_CONF: &str = "/var/lib/plasmalogin/.config/plasmalogin.conf";

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        Some("login-read") => cmd_login_read(),
        Some("login-apply") => cmd_login_apply(),
        Some("help" | "--help") | None => {
            eprintln!("kapture-helper: restricted helper for login-screen operations");
            eprintln!("Commands: login-read | login-apply");
            ExitCode::from(2)
        }
        Some(other) => {
            eprintln!("kapture-helper: unknown command '{other}'");
            ExitCode::from(2)
        }
    }
}

fn cmd_login_read() -> ExitCode {
    let etc = fs::read_to_string(ETC_CONF).unwrap_or_default();
    let var = fs::read_to_string(VAR_CONF).unwrap_or_default();
    let payload = serde_json::json!({"etc": etc, "var": var});
    print!("{payload}");
    ExitCode::SUCCESS
}

fn cmd_login_apply() -> ExitCode {
    let mut input = String::new();
    if let Err(err) = io::stdin().read_to_string(&mut input) {
        eprintln!("kapture-helper: failed to read stdin: {err}");
        return ExitCode::from(1);
    }

    let payload: Value = match serde_json::from_str(&input) {
        Ok(value) => value,
        Err(err) => {
            eprintln!("kapture-helper: invalid JSON payload: {err}");
            return ExitCode::from(1);
        }
    };

    let Some(obj) = payload.as_object() else {
        eprintln!("kapture-helper: payload must be a JSON object");
        return ExitCode::from(1);
    };

    for key in obj.keys() {
        if key != "etc" && key != "var" {
            eprintln!("kapture-helper: unknown field '{key}'");
            return ExitCode::from(1);
        }
    }

    let etc = match obj.get("etc") {
        Some(Value::String(s)) => Some(s.as_str()),
        Some(_) => {
            eprintln!("kapture-helper: 'etc' must be a string");
            return ExitCode::from(1);
        }
        None => None,
    };
    let var = match obj.get("var") {
        Some(Value::String(s)) => Some(s.as_str()),
        Some(_) => {
            eprintln!("kapture-helper: 'var' must be a string");
            return ExitCode::from(1);
        }
        None => None,
    };

    if etc.is_none() && var.is_none() {
        eprintln!("kapture-helper: payload must include 'etc' and/or 'var'");
        return ExitCode::from(1);
    }

    if let Some(content) = etc {
        if let Err(err) = write_allowlisted(Path::new(ETC_CONF), content) {
            eprintln!("kapture-helper: {err}");
            return ExitCode::from(1);
        }
    }
    if let Some(content) = var {
        if let Some(parent) = Path::new(VAR_CONF).parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Err(err) = write_allowlisted(Path::new(VAR_CONF), content) {
            eprintln!("kapture-helper: {err}");
            return ExitCode::from(1);
        }
    }

    ExitCode::SUCCESS
}

fn write_allowlisted(path: &Path, content: &str) -> Result<(), String> {
    // Allow only known paths.
    if path != Path::new(ETC_CONF) && path != Path::new(VAR_CONF) {
        return Err("path not allowlisted".to_owned());
    }
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, content).map_err(|e| format!("write {}: {e}", tmp.display()))?;
    fs::rename(&tmp, path).map_err(|e| format!("rename {}: {e}", path.display()))?;
    Ok(())
}
