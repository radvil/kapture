use crate::adapter::{Adapter, Issue, Outcome};
use crate::error::{CoreError, Result};
use serde_json::{json, Value};
use std::process::Command;

fn kreadconfig(file: &str, group: &str, key: &str) -> Result<Option<String>> {
    let output = Command::new("kreadconfig6")
        .args(["--file", file, "--group", group, "--key", key])
        .output()
        .map_err(|source| CoreError::io("kreadconfig6", source))?;

    if !output.status.success() {
        return Ok(None);
    }

    let value = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if value.is_empty() {
        Ok(None)
    } else {
        Ok(Some(value))
    }
}

fn kwriteconfig(file: &str, group: &str, key: &str, value: &str) -> Result<()> {
    let status = Command::new("kwriteconfig6")
        .args(["--file", file, "--group", group, "--key", key, value])
        .status()
        .map_err(|source| CoreError::io("kwriteconfig6", source))?;
    if status.success() {
        Ok(())
    } else {
        Err(CoreError::io(
            "kwriteconfig6",
            std::io::Error::other(format!("kwriteconfig6 exited with {status}")),
        ))
    }
}

fn validate_non_empty_string(value: &Value, field: &str) -> Vec<Issue> {
    match value.get(field) {
        Some(Value::String(s)) if !s.trim().is_empty() => Vec::new(),
        Some(Value::String(_)) => vec![Issue::new(format!("{field} must not be empty"))],
        Some(_) => vec![Issue::new(format!("{field} must be a string"))],
        None => vec![Issue::new(format!("missing field: {field}"))],
    }
}

fn has_plasma_apply(command: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|paths| {
        std::env::split_paths(&paths).any(|dir| is_executable_file(&dir.join(command)))
    })
}

fn find_command(name: &str, extra_paths: &[&str]) -> Option<String> {
    if has_plasma_apply(name) {
        return Some(name.to_owned());
    }
    for path in extra_paths {
        if is_executable_file(std::path::Path::new(path)) {
            return Some((*path).to_owned());
        }
    }
    None
}

fn is_executable_file(path: &std::path::Path) -> bool {
    std::fs::metadata(path).is_ok_and(|meta| meta.is_file() && is_executable_mode(&meta))
}

#[cfg(unix)]
fn is_executable_mode(meta: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn is_executable_mode(_meta: &std::fs::Metadata) -> bool {
    true
}

fn run_apply_command(program: &str, args: &[&str]) -> Result<Outcome> {
    let status = Command::new(program)
        .args(args)
        .status()
        .map_err(|source| CoreError::io(program, source))?;
    if status.success() {
        Ok(Outcome::applied(format!("{program} applied successfully")))
    } else {
        Ok(Outcome::failed(format!("{program} exited with {status}")))
    }
}

fn string_field(value: &Value, field: &str) -> Option<String> {
    value
        .get(field)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

// Global theme (look-and-feel)
#[derive(Debug, Default, Clone, Copy)]
pub struct GlobalThemeAdapter;

impl Adapter for GlobalThemeAdapter {
    fn id(&self) -> &'static str {
        "global-theme"
    }

    fn capture(&self) -> Result<Value> {
        let value = kreadconfig("kdeglobals", "KDE", "LookAndFeelPackage")?;
        Ok(json!({
            "file": "kdeglobals",
            "group": "KDE",
            "key": "LookAndFeelPackage",
            "lookAndFeelPackage": value.unwrap_or_else(|| "org.kde.breeze.desktop".to_owned()),
        }))
    }

    fn validate(&self, saved: &Value) -> Vec<Issue> {
        validate_non_empty_string(saved, "lookAndFeelPackage")
    }

    fn apply(&self, saved: &Value) -> Result<Outcome> {
        let Some(value) = string_field(saved, "lookAndFeelPackage") else {
            return Ok(Outcome::failed("missing lookAndFeelPackage".to_owned()));
        };
        if has_plasma_apply("plasma-apply-lookandfeel") {
            return run_apply_command("plasma-apply-lookandfeel", &["-a", &value]);
        }
        kwriteconfig("kdeglobals", "KDE", "LookAndFeelPackage", &value)?;
        Ok(Outcome::applied("wrote LookAndFeelPackage to kdeglobals"))
    }

    fn fallback(&self) -> Value {
        json!({
            "file": "kdeglobals",
            "group": "KDE",
            "key": "LookAndFeelPackage",
            "lookAndFeelPackage": "org.kde.breeze.desktop",
        })
    }
}

// Colors / accent
#[derive(Debug, Default, Clone, Copy)]
pub struct ColorSchemeAdapter;

impl Adapter for ColorSchemeAdapter {
    fn id(&self) -> &'static str {
        "color-scheme"
    }

    fn capture(&self) -> Result<Value> {
        let scheme = kreadconfig("kdeglobals", "General", "ColorScheme")?;
        let accent = kreadconfig("kdeglobals", "General", "AccentColor")?;
        Ok(json!({
            "file": "kdeglobals",
            "group": "General",
            "colorScheme": scheme.unwrap_or_else(|| "BreezeLight".to_owned()),
            "accentColor": accent,
        }))
    }

    fn validate(&self, saved: &Value) -> Vec<Issue> {
        let mut issues = validate_non_empty_string(saved, "colorScheme");
        match saved.get("accentColor") {
            None | Some(Value::Null) => {}
            Some(Value::String(s)) if !s.trim().is_empty() => {}
            Some(Value::String(_)) => {
                issues.push(Issue::new("accentColor must not be empty when set"));
            }
            Some(_) => issues.push(Issue::new("accentColor must be a string or null")),
        }
        issues
    }

    fn apply(&self, saved: &Value) -> Result<Outcome> {
        let Some(scheme) = string_field(saved, "colorScheme") else {
            return Ok(Outcome::failed("missing colorScheme".to_owned()));
        };
        if has_plasma_apply("plasma-apply-colorscheme") {
            return run_apply_command("plasma-apply-colorscheme", &[&scheme]);
        }
        kwriteconfig("kdeglobals", "General", "ColorScheme", &scheme)?;
        if let Some(accent) = string_field(saved, "accentColor") {
            kwriteconfig("kdeglobals", "General", "AccentColor", &accent)?;
        }
        Ok(Outcome::applied(
            "wrote color scheme settings to kdeglobals",
        ))
    }

    fn fallback(&self) -> Value {
        json!({
            "file": "kdeglobals",
            "group": "General",
            "colorScheme": "BreezeLight",
            "accentColor": null,
        })
    }
}

// Application style
#[derive(Debug, Default, Clone, Copy)]
pub struct ApplicationStyleAdapter;

impl Adapter for ApplicationStyleAdapter {
    fn id(&self) -> &'static str {
        "application-style"
    }

    fn capture(&self) -> Result<Value> {
        let widget_style = kreadconfig("kdeglobals", "KDE", "widgetStyle")?;
        Ok(json!({
            "file": "kdeglobals",
            "group": "KDE",
            "key": "widgetStyle",
            "widgetStyle": widget_style.unwrap_or_else(|| "Breeze".to_owned()),
        }))
    }

    fn validate(&self, saved: &Value) -> Vec<Issue> {
        validate_non_empty_string(saved, "widgetStyle")
    }

    fn apply(&self, saved: &Value) -> Result<Outcome> {
        let Some(value) = string_field(saved, "widgetStyle") else {
            return Ok(Outcome::failed("missing widgetStyle".to_owned()));
        };
        kwriteconfig("kdeglobals", "KDE", "widgetStyle", &value)?;
        Ok(Outcome::applied(
            "wrote widgetStyle to kdeglobals (app restart/session may be needed)",
        ))
    }

    fn fallback(&self) -> Value {
        json!({
            "file": "kdeglobals",
            "group": "KDE",
            "key": "widgetStyle",
            "widgetStyle": "Breeze",
        })
    }
}

// Plasma style
#[derive(Debug, Default, Clone, Copy)]
pub struct PlasmaStyleAdapter;

impl Adapter for PlasmaStyleAdapter {
    fn id(&self) -> &'static str {
        "plasma-style"
    }

    fn capture(&self) -> Result<Value> {
        let name = kreadconfig("plasmarc", "Theme", "name")?;
        Ok(json!({
            "file": "plasmarc",
            "group": "Theme",
            "key": "name",
            "name": name.unwrap_or_else(|| "default".to_owned()),
        }))
    }

    fn validate(&self, saved: &Value) -> Vec<Issue> {
        validate_non_empty_string(saved, "name")
    }

    fn apply(&self, saved: &Value) -> Result<Outcome> {
        let Some(name) = string_field(saved, "name") else {
            return Ok(Outcome::failed("missing name".to_owned()));
        };
        if has_plasma_apply("plasma-apply-desktoptheme") {
            return run_apply_command("plasma-apply-desktoptheme", &[&name]);
        }
        kwriteconfig("plasmarc", "Theme", "name", &name)?;
        Ok(Outcome::applied("wrote Plasma theme name to plasmarc"))
    }

    fn fallback(&self) -> Value {
        json!({
            "file": "plasmarc",
            "group": "Theme",
            "key": "name",
            "name": "default",
        })
    }
}

// Icons
#[derive(Debug, Default, Clone, Copy)]
pub struct IconsAdapter;

impl Adapter for IconsAdapter {
    fn id(&self) -> &'static str {
        "icons"
    }

    fn capture(&self) -> Result<Value> {
        let theme = kreadconfig("kdeglobals", "Icons", "Theme")?;
        Ok(json!({
            "file": "kdeglobals",
            "group": "Icons",
            "key": "Theme",
            "theme": theme.unwrap_or_else(|| "breeze".to_owned()),
        }))
    }

    fn validate(&self, saved: &Value) -> Vec<Issue> {
        validate_non_empty_string(saved, "theme")
    }

    fn apply(&self, saved: &Value) -> Result<Outcome> {
        let Some(theme) = string_field(saved, "theme") else {
            return Ok(Outcome::failed("missing theme".to_owned()));
        };
        // plasma-changeicons is often installed outside PATH (libexec/lib).
        if let Some(cmd) = find_command(
            "plasma-changeicons",
            &[
                "/usr/lib/plasma-changeicons",
                "/usr/libexec/plasma-changeicons",
                "/usr/lib64/plasma-changeicons",
                "/usr/lib64/libexec/plasma-changeicons",
            ],
        ) {
            return run_apply_command(&cmd, &[&theme]);
        }
        kwriteconfig("kdeglobals", "Icons", "Theme", &theme)?;
        // Best-effort: notify KIconLoader/KDE settings daemon via dbus where available.
        let _ = Command::new("qdbus6")
            .args([
                "org.kde.KIconLoader",
                "/KIconLoader",
                "org.kde.KIconLoader.reconfigure",
            ])
            .status();
        let _ = Command::new("dbus-send")
            .args([
                "--type=signal",
                "/KGlobalSettings",
                "org.kde.KGlobalSettings.notifyChange",
                "int32:4",
                "int32:0",
            ])
            .status();
        Ok(Outcome::applied(
            "wrote icon theme to kdeglobals and sent best-effort reload signals (log out/in may be needed if icons do not refresh)".to_owned(),
        ))
    }

    fn fallback(&self) -> Value {
        json!({
            "file": "kdeglobals",
            "group": "Icons",
            "key": "Theme",
            "theme": "breeze",
        })
    }
}

// Cursors
#[derive(Debug, Default, Clone, Copy)]
pub struct CursorThemeAdapter;

impl Adapter for CursorThemeAdapter {
    fn id(&self) -> &'static str {
        "cursor-theme"
    }

    fn capture(&self) -> Result<Value> {
        let theme = kreadconfig("kcminputrc", "Mouse", "cursorTheme")?;
        let size = kreadconfig("kcminputrc", "Mouse", "cursorSize")?;
        Ok(json!({
            "file": "kcminputrc",
            "group": "Mouse",
            "cursorTheme": theme.unwrap_or_else(|| "breeze_cursors".to_owned()),
            "cursorSize": size.and_then(|v| v.parse::<u32>().ok()).unwrap_or(24),
        }))
    }

    fn validate(&self, saved: &Value) -> Vec<Issue> {
        let mut issues = validate_non_empty_string(saved, "cursorTheme");
        match saved.get("cursorSize") {
            Some(Value::Number(n)) if n.as_u64().is_some() => {}
            Some(_) => issues.push(Issue::new("cursorSize must be a number")),
            None => issues.push(Issue::new("missing field: cursorSize")),
        }
        issues
    }

    fn apply(&self, saved: &Value) -> Result<Outcome> {
        let Some(theme) = string_field(saved, "cursorTheme") else {
            return Ok(Outcome::failed("missing cursorTheme".to_owned()));
        };
        let size = saved
            .get("cursorSize")
            .and_then(Value::as_u64)
            .unwrap_or(24)
            .to_string();
        if has_plasma_apply("plasma-apply-cursortheme") {
            return run_apply_command("plasma-apply-cursortheme", &[&theme, "--size", &size]);
        }
        kwriteconfig("kcminputrc", "Mouse", "cursorTheme", &theme)?;
        kwriteconfig("kcminputrc", "Mouse", "cursorSize", &size)?;
        Ok(Outcome::applied(
            "wrote cursor theme settings to kcminputrc",
        ))
    }

    fn fallback(&self) -> Value {
        json!({
            "file": "kcminputrc",
            "group": "Mouse",
            "cursorTheme": "breeze_cursors",
            "cursorSize": 24,
        })
    }
}

// Splash screen
#[derive(Debug, Default, Clone, Copy)]
pub struct SplashScreenAdapter;

impl Adapter for SplashScreenAdapter {
    fn id(&self) -> &'static str {
        "splash-screen"
    }

    fn capture(&self) -> Result<Value> {
        let theme = kreadconfig("ksplashrc", "KSplash", "Theme")?;
        Ok(json!({
            "file": "ksplashrc",
            "group": "KSplash",
            "key": "Theme",
            "theme": theme.unwrap_or_else(|| "org.kde.breeze.desktop".to_owned()),
        }))
    }

    fn validate(&self, saved: &Value) -> Vec<Issue> {
        validate_non_empty_string(saved, "theme")
    }

    fn apply(&self, saved: &Value) -> Result<Outcome> {
        let Some(theme) = string_field(saved, "theme") else {
            return Ok(Outcome::failed("missing theme".to_owned()));
        };
        kwriteconfig("ksplashrc", "KSplash", "Theme", &theme)?;
        Ok(Outcome::applied("wrote splash theme to ksplashrc"))
    }

    fn fallback(&self) -> Value {
        json!({
            "file": "ksplashrc",
            "group": "KSplash",
            "key": "Theme",
            "theme": "org.kde.breeze.desktop",
        })
    }
}

// System sounds
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemSoundsAdapter;

impl Adapter for SystemSoundsAdapter {
    fn id(&self) -> &'static str {
        "system-sounds"
    }

    fn capture(&self) -> Result<Value> {
        let theme = kreadconfig("kdeglobals", "Sounds", "Theme")?;
        Ok(json!({
            "file": "kdeglobals",
            "group": "Sounds",
            "key": "Theme",
            "theme": theme.unwrap_or_else(|| "ocean".to_owned()),
        }))
    }

    fn validate(&self, saved: &Value) -> Vec<Issue> {
        validate_non_empty_string(saved, "theme")
    }

    fn apply(&self, saved: &Value) -> Result<Outcome> {
        let Some(theme) = string_field(saved, "theme") else {
            return Ok(Outcome::failed("missing theme".to_owned()));
        };
        kwriteconfig("kdeglobals", "Sounds", "Theme", &theme)?;
        Ok(Outcome::applied("wrote system sound theme to kdeglobals"))
    }

    fn fallback(&self) -> Value {
        json!({
            "file": "kdeglobals",
            "group": "Sounds",
            "key": "Theme",
            "theme": "ocean",
        })
    }
}

// Fonts
#[derive(Debug, Default, Clone, Copy)]
pub struct FontsAdapter;

impl Adapter for FontsAdapter {
    fn id(&self) -> &'static str {
        "fonts"
    }

    fn capture(&self) -> Result<Value> {
        let general = kreadconfig("kdeglobals", "General", "font")?;
        let fixed = kreadconfig("kdeglobals", "General", "fixed")?;
        let small = kreadconfig("kdeglobals", "General", "smallestReadableFont")?;
        let toolbar = kreadconfig("kdeglobals", "General", "toolBarFont")?;
        let menu = kreadconfig("kdeglobals", "General", "menuFont")?;
        let window_title = kreadconfig("kdeglobals", "WM", "activeFont")?;
        Ok(json!({
            "file": "kdeglobals",
            "general": general.unwrap_or_else(|| "Noto Sans,10,-1,5,400,0,0,0,0,0,0,0,0,0,0,1".to_owned()),
            "fixed": fixed.unwrap_or_else(|| "Hack,10,-1,5,400,0,0,0,0,0,0,0,0,0,0,1".to_owned()),
            "small": small.unwrap_or_else(|| "Noto Sans,8,-1,5,400,0,0,0,0,0,0,0,0,0,0,1".to_owned()),
            "toolBar": toolbar.unwrap_or_else(|| "Noto Sans,10,-1,5,400,0,0,0,0,0,0,0,0,0,0,1".to_owned()),
            "menu": menu.unwrap_or_else(|| "Noto Sans,10,-1,5,400,0,0,0,0,0,0,0,0,0,0,1".to_owned()),
            "windowTitle": window_title.unwrap_or_else(|| "Noto Sans,10,-1,5,400,0,0,0,0,0,0,0,0,0,0,1".to_owned()),
        }))
    }

    fn validate(&self, saved: &Value) -> Vec<Issue> {
        let mut issues = Vec::new();
        for field in [
            "general",
            "fixed",
            "small",
            "toolBar",
            "menu",
            "windowTitle",
        ] {
            issues.extend(validate_non_empty_string(saved, field));
        }
        issues
    }

    fn apply(&self, saved: &Value) -> Result<Outcome> {
        let mut missing = Vec::new();
        let get = |field: &str, missing: &mut Vec<String>| -> Option<String> {
            let value = string_field(saved, field);
            if value.is_none() {
                missing.push(field.to_owned());
            }
            value
        };

        let general = get("general", &mut missing);
        let fixed = get("fixed", &mut missing);
        let small = get("small", &mut missing);
        let toolbar = get("toolBar", &mut missing);
        let menu = get("menu", &mut missing);
        let window_title = get("windowTitle", &mut missing);

        if !missing.is_empty() {
            return Ok(Outcome::failed(format!(
                "missing fields: {}",
                missing.join(", ")
            )));
        }

        let (
            Some(general),
            Some(fixed),
            Some(small),
            Some(toolbar),
            Some(menu),
            Some(window_title),
        ) = (general, fixed, small, toolbar, menu, window_title)
        else {
            return Ok(Outcome::failed("missing font fields".to_owned()));
        };

        kwriteconfig("kdeglobals", "General", "font", &general)?;
        kwriteconfig("kdeglobals", "General", "fixed", &fixed)?;
        kwriteconfig("kdeglobals", "General", "smallestReadableFont", &small)?;
        kwriteconfig("kdeglobals", "General", "toolBarFont", &toolbar)?;
        kwriteconfig("kdeglobals", "General", "menuFont", &menu)?;
        kwriteconfig("kdeglobals", "WM", "activeFont", &window_title)?;
        Ok(Outcome::applied("wrote font settings to kdeglobals"))
    }

    fn fallback(&self) -> Value {
        json!({
            "file": "kdeglobals",
            "general": "Noto Sans,10,-1,5,400,0,0,0,0,0,0,0,0,0,0,1",
            "fixed": "Hack,10,-1,5,400,0,0,0,0,0,0,0,0,0,0,1",
            "small": "Noto Sans,8,-1,5,400,0,0,0,0,0,0,0,0,0,0,1",
            "toolBar": "Noto Sans,10,-1,5,400,0,0,0,0,0,0,0,0,0,0,1",
            "menu": "Noto Sans,10,-1,5,400,0,0,0,0,0,0,0,0,0,0,1",
            "windowTitle": "Noto Sans,10,-1,5,400,0,0,0,0,0,0,0,0,0,0,1",
        })
    }
}

/// Returns all built-in appearance adapters in apply-safe order (global theme first).
pub fn all_appearance_adapters() -> Vec<Box<dyn Adapter>> {
    vec![
        Box::new(GlobalThemeAdapter),
        Box::new(ColorSchemeAdapter),
        Box::new(ApplicationStyleAdapter),
        Box::new(PlasmaStyleAdapter),
        Box::new(IconsAdapter),
        Box::new(CursorThemeAdapter),
        Box::new(SplashScreenAdapter),
        Box::new(SystemSoundsAdapter),
        Box::new(FontsAdapter),
    ]
}
