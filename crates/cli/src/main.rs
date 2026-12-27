mod loader;
mod ui;

use clap::{CommandFactory, Parser, Subcommand};
use clap_complete::Shell;
use inquire::{Confirm, Select};
use kapture_core::doctor::{self, CheckStatus, DoctorReport};
use kapture_core::ops::{self, ApplyReport, LimitAction, LimitPrompter, SaveOutcome};
use kapture_core::storage::Store;
use std::io;
use std::process::ExitCode;

#[derive(Parser, Debug)]
#[command(name = "kapture", version, about = "KDE desktop snapshot tool")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Check Plasma version, required commands, and login manager availability.
    Doctor,
    /// Save the current setup as a named snapshot.
    Save {
        /// Snapshot name (lowercase letters, digits, '-' or '_')
        name: String,
        /// Description
        #[arg(short = 'd', long)]
        description: Option<String>,
    },
    /// List snapshots.
    List,
    /// Show snapshot details.
    Show {
        name: String,
        /// Print raw JSON
        #[arg(long)]
        json: bool,
    },
    /// Remove a snapshot.
    Remove { name: String },
    /// Update a snapshot with the current setup (keeps name and creation date).
    Update { name: String },
    /// Apply a snapshot.
    Apply {
        name: String,
        /// Print planned changes only
        #[arg(long)]
        dry_run: bool,
        /// Skip the GUI overlay/loader
        #[arg(long)]
        no_overlay: bool,
        /// Skip categories by id (repeatable, comma-separated)
        #[arg(long = "skip", value_delimiter = ',', action = clap::ArgAction::Append)]
        skip: Vec<String>,
        /// Skip interactive prompts and proceed
        #[arg(short = 'y', long = "yes")]
        yes: bool,
        /// Overlay theme: dark or light
        #[arg(long)]
        theme: Option<String>,
    },
    /// Pin a snapshot.
    Pin { name: String },
    /// Unpin a snapshot.
    Unpin { name: String },
    /// Rename a snapshot.
    Rename { old: String, new: String },
    /// Copy a snapshot.
    Copy { name: String, new: String },
    /// Show last applied snapshot and whether setup changed since.
    Status,
    /// Show differences from current setup or another snapshot.
    Diff { name: String, other: Option<String> },
    /// Check snapshot resources/values without applying.
    Check { name: String },
    /// Reset to KDE defaults for all categories.
    Reset {
        /// Skip the GUI overlay/loader
        #[arg(long)]
        no_overlay: bool,
        /// Overlay theme: dark or light
        #[arg(long)]
        theme: Option<String>,
    },
    /// Update kapture itself to the latest release.
    Upgrade {
        /// Only check whether a newer version exists
        #[arg(long)]
        check: bool,
    },
    /// Show the apply overlay for a duration (debug).
    ShowLoader {
        /// Duration in seconds (max 10)
        #[arg(long)]
        duration: f64,
        /// Fade-in duration in milliseconds (overrides config fadeInMs)
        #[arg(long)]
        fade_in_ms: Option<u64>,
        /// Fade-out duration in milliseconds (overrides config fadeOutMs)
        #[arg(long)]
        fade_out_ms: Option<u64>,
        /// Overlay theme: dark or light
        #[arg(long)]
        theme: Option<String>,
    },
    /// Generate shell completion script.
    Completions {
        /// Shell to generate completions for
        shell: Shell,
    },
}

struct CliPrompter;

impl LimitPrompter for CliPrompter {
    fn confirm_delete_oldest(&self, oldest_name: &str, new_name: &str) -> LimitAction {
        let prompt = format!(
            "Snapshot limit reached. Delete oldest unpinned snapshot '{oldest_name}' to save '{new_name}'?"
        );
        let ok = Confirm::new(&prompt)
            .with_default(false)
            .prompt()
            .unwrap_or(false);
        if ok {
            LimitAction::DeleteOldestUnpinned
        } else {
            LimitAction::Cancel
        }
    }
}

// Progress rendering lives in ui::ApplyProgress.

fn main() -> ExitCode {
    let cli = Cli::parse();
    let result = match cli.command {
        Command::Doctor => {
            run_doctor();
            Ok(())
        }
        Command::Save { name, description } => run_save(&name, description),
        Command::List => run_list(),
        Command::Show { name, json } => run_show(&name, json),
        Command::Remove { name } => run_remove(&name),
        Command::Update { name } => run_update(&name),
        Command::Apply {
            name,
            dry_run,
            no_overlay,
            skip,
            yes,
            theme,
        } => run_apply(&name, dry_run, no_overlay, &skip, yes, theme.as_deref()),
        Command::Pin { name } => run_pin(&name, true),
        Command::Unpin { name } => run_pin(&name, false),
        Command::Rename { old, new } => run_rename(&old, &new),
        Command::Copy { name, new } => run_copy(&name, &new),
        Command::Status => run_status(),
        Command::Diff { name, other } => run_diff(&name, other.as_deref()),
        Command::Check { name } => run_check(&name),
        Command::Reset { no_overlay, theme } => run_reset(no_overlay, theme.as_deref()),
        Command::Upgrade { check } => run_upgrade(check),
        Command::ShowLoader {
            duration,
            fade_in_ms,
            fade_out_ms,
            theme,
        } => run_show_loader(duration, fade_in_ms, fade_out_ms, theme.as_deref()),
        Command::Completions { shell } => {
            run_completions(shell);
            Ok(())
        }
    };

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("Error: {err}");
            ExitCode::from(1)
        }
    }
}

fn run_doctor() {
    let report = doctor::run_doctor();
    print_report(&report);
}

fn overlay_settings(store: &Store) -> (std::time::Duration, std::time::Duration, String) {
    let cfg = store.load_config().unwrap_or_default();
    (
        std::time::Duration::from_millis(cfg.fade_in_ms),
        std::time::Duration::from_millis(cfg.fade_out_ms),
        cfg.overlay_theme,
    )
}

fn run_show_loader(
    duration: f64,
    fade_in_ms: Option<u64>,
    fade_out_ms: Option<u64>,
    theme: Option<&str>,
) -> Result<(), kapture_core::error::CoreError> {
    if !duration.is_finite() || duration <= 0.0 {
        return Err(kapture_core::error::CoreError::Message(
            "Duration must be a positive number of seconds (example: --duration 5)".to_owned(),
        ));
    }
    let duration = duration.min(10.0);
    println!("{} Starting overlay...", ui::info_prefix());
    let (mut fade_in, mut fade_out, mut overlay_theme) = match store() {
        Ok(store) => overlay_settings(&store),
        Err(_) => (
            std::time::Duration::from_millis(kapture_core::config::DEFAULT_FADE_MS),
            std::time::Duration::from_millis(kapture_core::config::DEFAULT_FADE_MS),
            kapture_core::config::DEFAULT_OVERLAY_THEME.to_owned(),
        ),
    };
    if let Some(t) = theme {
        t.clone_into(&mut overlay_theme);
    }
    if let Some(ms) = fade_in_ms {
        fade_in = std::time::Duration::from_millis(ms);
    }
    if let Some(ms) = fade_out_ms {
        fade_out = std::time::Duration::from_millis(ms);
    }
    let handle = kapture_overlay::OverlayHandle::start_with_renderer_and_fades(
        kapture_overlay::DefaultLoaderRenderer::from_terminal_theme(&overlay_theme),
        fade_in,
        fade_out,
    )
    .map_err(|e| kapture_core::error::CoreError::Message(format!("overlay start failed: {e}")))?;
    handle.show().map_err(|e| {
        kapture_core::error::CoreError::Message(format!("overlay show failed: {e}"))
    })?;
    let mut loader = crate::loader::TtyLoader::start();
    std::thread::sleep(std::time::Duration::from_secs_f64(duration));
    loader.stop();
    println!("{} Hiding overlay...", ui::info_prefix());
    handle.hide();
    drop(handle);
    println!("{} Overlay finished.", ui::green("✓"));
    Ok(())
}

fn run_upgrade(check_only: bool) -> Result<(), kapture_core::error::CoreError> {
    use kapture_core::error::CoreError;

    let repo = std::env::var("KAPTURE_GITHUB_REPO").unwrap_or_else(|_| "radvil/kapture".to_owned());
    let latest_url = std::env::var("KAPTURE_LATEST_RELEASE_URL")
        .unwrap_or_else(|_| format!("https://api.github.com/repos/{repo}/releases/latest"));
    let current = env!("CARGO_PKG_VERSION");

    println!(
        "{} Checking for the latest kapture release...",
        ui::info_prefix()
    );
    let latest = fetch_latest_version(&latest_url)?;
    let install_dir = self_update_install_dir()?;

    if version_cmp(&latest, current) != std::cmp::Ordering::Greater {
        println!(
            "{} kapture {current} is up to date (latest: {latest}).",
            ui::green("✓")
        );
        return Ok(());
    }
    println!("New version available: {current} -> {latest}");
    if check_only {
        println!("Run 'kapture upgrade' to install it.");
        return Ok(());
    }

    for tool in ["curl", "tar", "sha256sum"] {
        if which(tool).is_none() {
            return Err(CoreError::Message(format!(
                "`{tool}` is required for upgrade but was not found in PATH"
            )));
        }
    }

    let asset = format!("kapture-{latest}-x86_64-unknown-linux-musl");
    let base_url = std::env::var("KAPTURE_DOWNLOAD_BASE_URL")
        .unwrap_or_else(|_| format!("https://github.com/{repo}/releases/download/v{latest}"));

    let work = UpgradeTempDir::new()?;
    println!("{} Downloading {asset}...", ui::info_prefix());
    download(
        &format!("{base_url}/{asset}.tar.gz"),
        &work.path.join(format!("{asset}.tar.gz")),
    )?;
    download(
        &format!("{base_url}/{asset}.tar.gz.sha256"),
        &work.path.join(format!("{asset}.tar.gz.sha256")),
    )?;

    println!("{} Verifying checksum...", ui::info_prefix());
    let check = std::process::Command::new("sha256sum")
        .arg("-c")
        .arg(format!("{asset}.tar.gz.sha256"))
        .current_dir(&work.path)
        .status()
        .map_err(|e| CoreError::Message(format!("failed to run sha256sum: {e}")))?;
    if !check.success() {
        return Err(CoreError::Message(
            "checksum verification failed; refusing to upgrade".to_owned(),
        ));
    }

    let extract_dir = work.path.join("extract");
    std::fs::create_dir_all(&extract_dir)
        .map_err(|e| CoreError::Message(format!("failed to create extract dir: {e}")))?;
    let tar_status = std::process::Command::new("tar")
        .args(["-xzf"])
        .arg(work.path.join(format!("{asset}.tar.gz")))
        .arg("-C")
        .arg(&extract_dir)
        .status()
        .map_err(|e| CoreError::Message(format!("failed to run tar: {e}")))?;
    if !tar_status.success() {
        return Err(CoreError::Message(
            "failed to extract release tarball".to_owned(),
        ));
    }
    let src_dir = extract_dir.join(&asset);

    println!(
        "{} Installing binaries to {}...",
        ui::info_prefix(),
        install_dir.display()
    );
    install_binary(&src_dir.join("kapture"), &install_dir.join("kapture"))?;
    install_binary(
        &src_dir.join("kapture-helper"),
        &install_dir.join("kapture-helper"),
    )?;

    let completion_failures = refresh_completions(&install_dir.join("kapture"));
    if completion_failures.is_empty() {
        println!("{} Upgraded kapture to {latest}.", ui::green("✓"));
        Ok(())
    } else {
        Err(CoreError::Message(format!(
            "kapture {latest} was installed, but shell completions could not be refreshed for: {}",
            completion_failures.join(", ")
        )))
    }
}

fn self_update_install_dir() -> Result<std::path::PathBuf, kapture_core::error::CoreError> {
    use kapture_core::error::CoreError;
    let exe = std::env::current_exe()
        .map_err(|e| CoreError::Message(format!("cannot locate current executable: {e}")))?;
    let Some(install_dir) = exe.parent().map(std::path::Path::to_path_buf) else {
        return Err(CoreError::Message(
            "cannot locate current executable directory".to_owned(),
        ));
    };
    if install_dir.components().any(|c| c.as_os_str() == ".cargo") {
        return Err(CoreError::Message(
            "kapture was installed via Cargo; rebuild from source instead of self-updating"
                .to_owned(),
        ));
    }
    Ok(install_dir)
}

struct UpgradeTempDir {
    path: std::path::PathBuf,
}

impl UpgradeTempDir {
    fn new() -> Result<Self, kapture_core::error::CoreError> {
        let path = std::env::temp_dir().join(format!("kapture-upgrade-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).map_err(|e| {
            kapture_core::error::CoreError::Message(format!("failed to create temp dir: {e}"))
        })?;
        Ok(Self { path })
    }
}

impl Drop for UpgradeTempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn which(tool: &str) -> Option<std::path::PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    std::env::split_paths(&path_var)
        .map(|dir| dir.join(tool))
        .find(|candidate| candidate.is_file())
}

fn fetch_latest_version(url: &str) -> Result<String, kapture_core::error::CoreError> {
    use kapture_core::error::CoreError;
    let output = std::process::Command::new("curl")
        .args(["-fsSL", url])
        .output()
        .map_err(|e| CoreError::Message(format!("failed to run curl: {e}")))?;
    if !output.status.success() {
        return Err(CoreError::Message(format!(
            "failed to look up the latest release from {url}"
        )));
    }
    let value: serde_json::Value = serde_json::from_slice(&output.stdout)
        .map_err(|e| CoreError::Message(format!("failed to parse release response: {e}")))?;
    let tag = value
        .get("tag_name")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| CoreError::Message("release response has no tag_name".to_owned()))?;
    let version = tag.strip_prefix('v').unwrap_or(tag).trim().to_owned();
    if version.is_empty()
        || !version
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
    {
        return Err(CoreError::Message(format!("unexpected release tag: {tag}")));
    }
    Ok(version)
}

fn version_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let parse = |s: &str| -> Vec<u64> {
        s.split('.')
            .map(|part| part.parse::<u64>().unwrap_or(0))
            .collect()
    };
    let (mut va, mut vb) = (parse(a), parse(b));
    let len = va.len().max(vb.len());
    va.resize(len, 0);
    vb.resize(len, 0);
    va.cmp(&vb)
}

fn download(url: &str, dest: &std::path::Path) -> Result<(), kapture_core::error::CoreError> {
    use kapture_core::error::CoreError;
    let status = std::process::Command::new("curl")
        .args(["-fsSL", "-o"])
        .arg(dest)
        .arg(url)
        .status()
        .map_err(|e| CoreError::Message(format!("failed to run curl: {e}")))?;
    if !status.success() {
        return Err(CoreError::Message(format!("failed to download {url}")));
    }
    Ok(())
}

fn install_binary(
    src: &std::path::Path,
    dst: &std::path::Path,
) -> Result<(), kapture_core::error::CoreError> {
    use kapture_core::error::CoreError;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let parent = dst.parent().unwrap_or(std::path::Path::new("."));
        let test_file = parent.join(".kapture-write-test");
        let writable = match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&test_file)
        {
            Ok(file) => {
                drop(file);
                let _ = std::fs::remove_file(&test_file);
                true
            }
            Err(_) => false,
        };
        if writable {
            let tmp_dst = dst.with_extension("new");
            std::fs::copy(src, &tmp_dst).map_err(|e| {
                CoreError::Message(format!("failed to install {}: {e}", dst.display()))
            })?;
            std::fs::set_permissions(&tmp_dst, std::fs::Permissions::from_mode(0o755)).map_err(
                |e| CoreError::Message(format!("failed to install {}: {e}", dst.display())),
            )?;
            std::fs::rename(&tmp_dst, dst).map_err(|e| {
                CoreError::Message(format!("failed to install {}: {e}", dst.display()))
            })?;
            return Ok(());
        }
    }
    let status = std::process::Command::new("sudo")
        .args(["install", "-o", "root", "-g", "root", "-m", "0755"])
        .arg(src)
        .arg(dst)
        .status()
        .map_err(|e| CoreError::Message(format!("failed to run sudo install: {e}")))?;
    if !status.success() {
        return Err(CoreError::Message(format!(
            "failed to install {} (sudo refused or failed)",
            dst.display()
        )));
    }
    Ok(())
}

fn refresh_completions(installed_kapture: &std::path::Path) -> Vec<&'static str> {
    let Some(home) = std::env::var_os("HOME") else {
        eprintln!(
            "{} Could not refresh completions: HOME is not set.",
            ui::warn_prefix()
        );
        return vec!["bash", "fish"];
    };
    let home = std::path::PathBuf::from(home);
    let data_home = std::env::var_os("XDG_DATA_HOME")
        .map_or_else(|| home.join(".local/share"), std::path::PathBuf::from);
    let config_home = std::env::var_os("XDG_CONFIG_HOME")
        .map_or_else(|| home.join(".config"), std::path::PathBuf::from);
    let targets = [
        (
            "bash",
            data_home.join("bash-completion/completions/kapture"),
        ),
        ("fish", config_home.join("fish/completions/kapture.fish")),
    ];
    let mut failures = Vec::new();
    for (shell, dest) in targets {
        let refreshed = (|| -> bool {
            if let Some(parent) = dest.parent() {
                if std::fs::create_dir_all(parent).is_err() {
                    return false;
                }
            }
            let Ok(output) = std::process::Command::new(installed_kapture)
                .args(["completions", shell])
                .output()
            else {
                return false;
            };
            output.status.success() && std::fs::write(&dest, output.stdout).is_ok()
        })();
        if !refreshed {
            eprintln!(
                "{} Could not refresh {} completion at {}",
                ui::warn_prefix(),
                shell,
                dest.display()
            );
            failures.push(shell);
        }
    }
    failures
}

fn run_completions(shell: Shell) {
    let mut cmd = Cli::command();
    clap_complete::generate(shell, &mut cmd, "kapture", &mut io::stdout());
}

fn print_report(report: &DoctorReport) {
    println!("{}", ui::bold("kapture doctor"));
    println!();

    let mut ok_count = 0usize;
    let mut warning_count = 0usize;
    let mut missing_count = 0usize;

    for check in &report.checks {
        let marker = match check.status {
            CheckStatus::Ok => {
                ok_count += 1;
                ui::green(&format!("{:<7}", "[ok]"))
            }
            CheckStatus::Warning => {
                warning_count += 1;
                ui::yellow(&format!("{:<7}", "[warn]"))
            }
            CheckStatus::Missing => {
                missing_count += 1;
                ui::red(&format!("{:<7}", "[miss]"))
            }
        };

        println!("{} {:<34} {}", marker, check.name, check.details);
    }

    println!();
    println!(
        "{}",
        ui::dim(&format!(
            "Summary: {ok_count} ok, {warning_count} warning(s), {missing_count} missing"
        ))
    );

    if report.is_ready() {
        println!(
            "{} ready for basic kapture workflows.",
            ui::green("Status:")
        );
    } else {
        println!(
            "{} missing required dependencies; install/fix missing items before using kapture.",
            ui::red("Status:")
        );
    }
}

fn store() -> Result<Store, kapture_core::error::CoreError> {
    Store::discover()
}

fn run_save(name: &str, description: Option<String>) -> Result<(), kapture_core::error::CoreError> {
    let store = store()?;
    let (existing, _) = ops::list_snapshots(&store)?;
    let cfg = store.load_config()?;
    if u32::try_from(existing.len()).unwrap_or(u32::MAX) >= cfg.max_snapshots
        && !ops::has_unpinned(&existing)
    {
        println!(
            "Cannot save: all snapshots are pinned and the limit ({}) is reached. No changes made.",
            cfg.max_snapshots
        );
        return Ok(());
    }
    let progress = ui::ApplyProgress::plain("Capturing current setup...");
    let result = ops::save_snapshot(&store, name, description, false, &CliPrompter, &progress);
    match result {
        Ok(outcome) => {
            progress.finish_success("Snapshot captured");
            print_save_outcome(&outcome);
            Ok(())
        }
        Err(kapture_core::error::CoreError::SnapshotLimitReached { limit }) => {
            progress.finish_clear();
            println!(
                "{} Snapshot limit reached ({limit}). No changes made.",
                ui::yellow("!")
            );
            Ok(())
        }
        Err(err) => {
            progress.finish_clear();
            Err(err)
        }
    }
}

fn print_save_outcome(outcome: &SaveOutcome) {
    println!(
        "{} Saved snapshot '{}'.",
        ui::green("✓"),
        outcome.saved.name
    );
    if let Some(desc) = &outcome.saved.description {
        println!("  Description: {desc}");
    }
    println!(
        "  Created: {}",
        format_date_short(&outcome.saved.created_at)
    );
    println!(
        "  {}",
        ui::dim(&format!("Categories: {}", outcome.saved.categories.len()))
    );
    if let Some(oldest) = &outcome.removed_oldest {
        println!(
            "  {} Removed oldest unpinned snapshot: {oldest}",
            ui::yellow("!")
        );
    }
}

fn format_date_short(value: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(value).map_or_else(
        |_| {
            if value.len() > 16 {
                value.chars().take(16).collect()
            } else {
                value.to_owned()
            }
        },
        |dt| {
            dt.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        },
    )
}

fn clamp_desc(value: Option<&str>, max: usize) -> String {
    let s = value.unwrap_or("");
    let char_count = s.chars().count();
    if char_count <= max {
        return s.to_owned();
    }
    let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn run_list() -> Result<(), kapture_core::error::CoreError> {
    let store = store()?;
    let (snapshots, last_applied) = ops::list_snapshots(&store)?;
    if snapshots.is_empty() {
        println!(
            "{} No snapshots yet. Use `kapture save <name>` to create one.",
            ui::info_prefix()
        );
        return Ok(());
    }

    println!(
        "{:<22} {:<8} {:<18} {:<18} DESCRIPTION",
        "NAME", "PIN", "CREATED", "UPDATED"
    );
    for s in snapshots {
        let is_last = last_applied.as_deref() == Some(s.name.as_str());
        let name_plain = format!("{:<22}", s.name);
        let use_chip = is_last && ui::colors_enabled();
        let name_colored = if use_chip {
            ui::blue_chip(&s.name)
        } else {
            ui::blue(&name_plain)
        };

        let pin_plain = if s.pinned { "yes" } else { "no" };
        let pin_padded = format!("{pin_plain:<8}");
        let pin_colored = if s.pinned {
            ui::green(&pin_padded)
        } else {
            pin_padded
        };

        let created = format_date_short(&s.created_at);
        let updated = format_date_short(&s.updated_at);
        let desc = clamp_desc(s.description.as_deref(), 20);
        let created_col = ui::dim(&format!("{created:<18}"));
        let updated_col = ui::dim(&format!("{updated:<18}"));
        let desc_col = if desc.is_empty() {
            String::new()
        } else {
            ui::dim(&desc)
        };

        // For the blue-chip case, we print the chip and then pad manually.
        if use_chip {
            // chip has visible length = name.len() + 2 spaces; pad to 22 visible chars
            let visible = s.name.chars().count() + 2;
            let pad = 22usize.saturating_sub(visible);
            let padding = " ".repeat(pad);
            println!(
                "{name_colored}{padding} {pin_colored} {created_col} {updated_col} {desc_col}"
            );
        } else {
            println!("{name_colored} {pin_colored} {created_col} {updated_col} {desc_col}");
        }
    }
    if let Some(last) = last_applied {
        println!();
        println!("{} last applied: {last}", ui::blue("*"));
    }
    Ok(())
}

fn run_show(name: &str, json: bool) -> Result<(), kapture_core::error::CoreError> {
    let store = store()?;
    let snapshot = ops::show_snapshot(&store, name)?;
    if json {
        let text = serde_json::to_string_pretty(&snapshot).map_err(|e| {
            kapture_core::error::CoreError::io("stdout", std::io::Error::other(e.to_string()))
        })?;
        println!("{text}");
        return Ok(());
    }

    println!("{} {}", ui::bold("Name:"), snapshot.name);
    println!(
        "{} {}",
        ui::bold("Description:"),
        snapshot.description.clone().unwrap_or_default()
    );
    println!(
        "{} {}",
        ui::bold("Created:"),
        format_date_short(&snapshot.created_at)
    );
    println!(
        "{} {}",
        ui::bold("Updated:"),
        format_date_short(&snapshot.updated_at)
    );
    println!(
        "{} {}",
        ui::bold("Pinned:"),
        if snapshot.pinned {
            ui::green("yes")
        } else {
            "no".to_owned()
        }
    );
    println!("{} {}", ui::bold("Schema:"), snapshot.schema_version);
    println!("{} {}", ui::bold("Categories:"), snapshot.categories.len());
    for (id, value) in &snapshot.categories {
        println!(
            "  {} {}",
            ui::dim(&format!("{id}:")),
            summarize_value(value)
        );
    }
    Ok(())
}

fn summarize_value(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::Object(map) => {
            let mut parts = Vec::new();
            for (k, v) in map.iter().take(4) {
                parts.push(format!("{k}={}", short_value(v)));
            }
            if map.len() > 4 {
                parts.push("...".to_owned());
            }
            parts.join(", ")
        }
        _ => short_value(value),
    }
}

fn short_value(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Null => "null".to_owned(),
        other => other.to_string(),
    }
}

fn run_remove(name: &str) -> Result<(), kapture_core::error::CoreError> {
    let ok = Confirm::new(&format!("Remove snapshot '{name}'?"))
        .with_default(false)
        .prompt()
        .unwrap_or(false);
    if !ok {
        println!("Cancelled.");
        return Ok(());
    }
    let store = store()?;
    ops::remove_snapshot(&store, name)?;
    println!("{} Removed snapshot '{name}'.", ui::green("✓"));
    Ok(())
}

fn run_update(name: &str) -> Result<(), kapture_core::error::CoreError> {
    let store = store()?;
    let progress = ui::ApplyProgress::plain("Capturing current setup...");
    let snapshot = ops::update_snapshot(&store, name, &progress)?;
    progress.finish_success("Snapshot updated");
    println!("{} Updated snapshot '{}'.", ui::green("✓"), snapshot.name);
    println!(
        "  {}",
        ui::dim(&format!(
            "Updated at: {}",
            format_date_short(&snapshot.updated_at)
        ))
    );
    println!(
        "  {}",
        ui::dim(&format!("Categories: {}", snapshot.categories.len()))
    );
    Ok(())
}

#[expect(
    clippy::too_many_lines,
    reason = "combined M2.2+M3.1 interactive apply flow; split in follow-up refactor"
)]
fn run_apply(
    name: &str,
    dry_run: bool,
    no_overlay: bool,
    skip: &[String],
    yes: bool,
    theme: Option<&str>,
) -> Result<(), kapture_core::error::CoreError> {
    let store = store()?;

    if !dry_run && !yes {
        let choice = Select::new(
            "Before applying, save current setup?",
            vec!["Skip", "Save current setup"],
        )
        .prompt()
        .unwrap_or("Skip");

        if choice == "Save current setup" {
            let (existing, _) = ops::list_snapshots(&store)?;
            let cfg = store.load_config()?;
            let at_limit = u32::try_from(existing.len()).unwrap_or(u32::MAX) >= cfg.max_snapshots;
            if at_limit {
                let oldest_unpinned = existing
                    .iter()
                    .filter(|s| !s.pinned)
                    .min_by(|a, b| a.created_at.cmp(&b.created_at).then(a.name.cmp(&b.name)));
                match oldest_unpinned {
                    None => {
                        println!("{} Cannot save: all snapshots are pinned and the limit ({}) is reached. No changes made.", ui::yellow("!"), cfg.max_snapshots);
                        return Ok(());
                    }
                    Some(oldest) if oldest.name == name => {
                        let action = Select::new(
                            "Cannot auto-delete oldest unpinned snapshot because it is the one being applied. What do you want to do?",
                            vec!["Skip saving and apply", "Cancel apply"],
                        )
                        .prompt()
                        .unwrap_or("Cancel apply");
                        if action == "Cancel apply" {
                            println!("Cancelled.");
                            return Ok(());
                        }
                        // skip saving, continue to apply
                    }
                    Some(_) => {
                        // proceed to prompt for name and save (save will ask about deleting oldest)
                        let save_name = inquire::Text::new("Snapshot name:")
                            .prompt()
                            .unwrap_or_default();
                        let save_desc = inquire::Text::new("Description (optional):")
                            .prompt()
                            .ok()
                            .filter(|s| !s.trim().is_empty());
                        if save_name.trim().is_empty() {
                            println!("{} Save skipped (no name provided).", ui::yellow("!"));
                        } else {
                            let save_progress =
                                ui::ApplyProgress::plain("Capturing current setup...");
                            match ops::save_snapshot(
                                &store,
                                save_name.trim(),
                                save_desc,
                                false,
                                &CliPrompter,
                                &save_progress,
                            ) {
                                Ok(out) => {
                                    save_progress.finish_success("Snapshot captured");
                                    print_save_outcome(&out);
                                }
                                Err(kapture_core::error::CoreError::SnapshotLimitReached {
                                    limit,
                                }) => {
                                    save_progress.finish_clear();
                                    println!(
                                        "{} Snapshot limit reached ({limit}). No changes made.",
                                        ui::yellow("!")
                                    );
                                    return Ok(());
                                }
                                Err(e) => {
                                    save_progress.finish_clear();
                                    eprintln!("Save failed: {e}");
                                    return Ok(());
                                }
                            }
                        }
                    }
                }
            } else {
                let save_name = inquire::Text::new("Snapshot name:")
                    .prompt()
                    .unwrap_or_default();
                let save_desc = inquire::Text::new("Description (optional):")
                    .prompt()
                    .ok()
                    .filter(|s| !s.trim().is_empty());
                if save_name.trim().is_empty() {
                    println!("{} Save skipped (no name provided).", ui::yellow("!"));
                } else {
                    let save_progress = ui::ApplyProgress::plain("Capturing current setup...");
                    match ops::save_snapshot(
                        &store,
                        save_name.trim(),
                        save_desc,
                        false,
                        &CliPrompter,
                        &save_progress,
                    ) {
                        Ok(out) => {
                            save_progress.finish_success("Snapshot captured");
                            print_save_outcome(&out);
                        }
                        Err(kapture_core::error::CoreError::SnapshotLimitReached { limit }) => {
                            save_progress.finish_clear();
                            println!(
                                "{} Snapshot limit reached ({limit}). No changes made.",
                                ui::yellow("!")
                            );
                            return Ok(());
                        }
                        Err(e) => {
                            save_progress.finish_clear();
                            eprintln!("Save failed: {e}");
                            return Ok(());
                        }
                    }
                }
            }
        }
    }

    let progress = ui::ApplyProgress::new(if dry_run {
        "Checking snapshot (dry run)..."
    } else {
        "Applying snapshot..."
    });
    let noop_hook = kapture_core::progress::NoopShellRestartHook;
    let (fade_in, fade_out, mut overlay_theme) = overlay_settings(&store);
    if let Some(t) = theme {
        t.clone_into(&mut overlay_theme);
    }
    let overlay_hook =
        kapture_overlay::OverlayShellHook::with_theme(fade_in, fade_out, overlay_theme);
    let hook: &dyn kapture_core::progress::ShellRestartHook = if dry_run || no_overlay {
        &noop_hook
    } else {
        &overlay_hook
    };
    let report = ops::apply_snapshot(&store, name, dry_run, skip, &progress, hook)?;
    if dry_run {
        progress.finish_clear();
    } else {
        progress.finish_success("Apply finished");
    }
    print_apply_report(&report);
    if !report.dry_run {
        notify_apply(&report);
    }
    Ok(())
}

fn notify_apply(report: &ApplyReport) {
    let mut applied = 0usize;
    let mut fallback = 0usize;
    let mut failed = 0usize;
    for item in &report.items {
        match item.status {
            kapture_core::adapter::OutcomeStatus::Applied => applied += 1,
            kapture_core::adapter::OutcomeStatus::Fallback => fallback += 1,
            kapture_core::adapter::OutcomeStatus::Failed => failed += 1,
            kapture_core::adapter::OutcomeStatus::Skipped => {}
        }
    }
    let body = format!(
        "Snapshot '{}' applied ({} applied, {} fallback, {} failed)",
        report.snapshot_name, applied, fallback, failed
    );
    let _ = std::process::Command::new("notify-send")
        .args(["Kapture", &body])
        .status();
}

fn print_apply_report(report: &ApplyReport) {
    println!();
    if report.dry_run {
        println!("Dry run for snapshot '{}':", report.snapshot_name);
    } else {
        println!("Apply report for snapshot '{}':", report.snapshot_name);
    }

    let mut applied = 0usize;
    let mut fallback = 0usize;
    let mut failed = 0usize;
    let mut skipped = 0usize;

    for item in &report.items {
        let (status, color_code) = match item.status {
            kapture_core::adapter::OutcomeStatus::Applied => {
                applied += 1;
                ("applied", "32")
            }
            kapture_core::adapter::OutcomeStatus::Fallback => {
                fallback += 1;
                ("fallback", "33")
            }
            kapture_core::adapter::OutcomeStatus::Skipped => {
                skipped += 1;
                ("skipped", "")
            }
            kapture_core::adapter::OutcomeStatus::Failed => {
                failed += 1;
                ("failed", "31")
            }
        };
        let status_cell = format!("{status:<9}");
        let status_colored = if color_code.is_empty() {
            status_cell
        } else {
            ui::paint(&status_cell, color_code)
        };
        println!(
            "- {:<20} {} {}",
            item.category, status_colored, item.message
        );
        for issue in &item.issues {
            println!("  {}", ui::dim(&format!("issue: {}", issue.message)));
        }
    }

    println!();
    println!(
        "Summary: {applied} applied, {fallback} fell back, {failed} failed, {skipped} skipped"
    );
    let partial = fallback > 0 || failed > 0 || skipped > 0;
    if report.dry_run {
        println!("{}", ui::dim("Dry run only: no changes applied."));
    } else {
        let partial_text = if partial {
            ui::yellow("yes")
        } else {
            ui::dim("no")
        };
        println!("Partial: {partial_text}");
        println!("{}", ui::dim("Last applied state updated."));
    }
}

fn run_pin(name: &str, pinned: bool) -> Result<(), kapture_core::error::CoreError> {
    let store = store()?;
    let snapshot = ops::pin_snapshot(&store, name, pinned)?;
    if pinned {
        println!("{} Pinned snapshot '{}'.", ui::green("✓"), snapshot.name);
    } else {
        println!("{} Unpinned snapshot '{}'.", ui::green("✓"), snapshot.name);
    }
    Ok(())
}

fn run_rename(old: &str, new: &str) -> Result<(), kapture_core::error::CoreError> {
    let store = store()?;
    let snapshot = ops::rename_snapshot(&store, old, new)?;
    println!(
        "{} Renamed snapshot to '{}'.",
        ui::green("✓"),
        snapshot.name
    );
    Ok(())
}

fn run_copy(name: &str, new: &str) -> Result<(), kapture_core::error::CoreError> {
    let store = store()?;
    let outcome = ops::copy_snapshot(&store, name, new, &CliPrompter)?;
    print_save_outcome(&outcome);
    Ok(())
}

fn run_status() -> Result<(), kapture_core::error::CoreError> {
    let store = store()?;
    let progress = ui::ApplyProgress::plain("Checking current setup...");
    let report = ops::status(&store, &progress)?;
    progress.finish_clear();
    match report.last_applied {
        Some(last) => {
            println!("{} {}", ui::bold("Last applied:"), last.snapshot_name);
            println!(
                "{} {}",
                ui::bold("Applied at:"),
                format_date_short(&last.applied_at)
            );
            println!(
                "{} {}",
                ui::bold("Partial:"),
                if last.partial {
                    ui::yellow("yes")
                } else {
                    "no".to_owned()
                }
            );
            match report.changed_since_last_apply {
                Some(true) => println!(
                    "{} {}",
                    ui::bold("Changed since last apply:"),
                    ui::yellow("yes")
                ),
                Some(false) => println!("{} no", ui::bold("Changed since last apply:")),
                None => {
                    println!(
                        "{} {}",
                        ui::bold("Changed since last apply:"),
                        ui::yellow("unknown (snapshot missing or unavailable)")
                    );
                }
            }
        }
        None => println!("{} No snapshot has been applied yet.", ui::info_prefix()),
    }
    Ok(())
}

fn run_diff(name: &str, other: Option<&str>) -> Result<(), kapture_core::error::CoreError> {
    let store = store()?;
    let progress = ui::ApplyProgress::plain("Comparing snapshots...");
    let entries = ops::diff_snapshots(&store, name, other, &progress)?;
    progress.finish_clear();
    let target = other.unwrap_or("<current setup>");
    println!("{} {name} vs {target}", ui::bold("Diff:"));
    let mut changed = 0usize;
    for e in entries {
        if e.changed {
            changed += 1;
            println!(
                "  {} {:<20} {} {}",
                ui::yellow("~"),
                e.category,
                ui::dim("changed"),
                e.details
            );
        } else {
            println!(
                "  {} {:<20} {}",
                ui::green("✓"),
                e.category,
                ui::dim("same")
            );
        }
    }
    println!();
    println!("{} {changed}", ui::bold("Changed categories:"));
    Ok(())
}

fn run_check(name: &str) -> Result<(), kapture_core::error::CoreError> {
    let store = store()?;
    let items = ops::check_snapshot(&store, name)?;
    println!(
        "{} '{name}' {}",
        ui::bold("Check snapshot"),
        ui::dim("(value/structure checks; does not verify installed packages/resources)")
    );
    let mut issues = 0usize;
    for item in items {
        if item.issues.is_empty() {
            println!(
                "  {} {:<20} {}",
                ui::green("✓"),
                item.category,
                ui::dim("ok")
            );
        } else {
            issues += item.issues.len();
            println!(
                "  {} {:<20} {} issue(s)",
                ui::red("✗"),
                item.category,
                item.issues.len()
            );
            for issue in item.issues {
                println!("    {} {}", ui::yellow("!"), issue.message);
            }
        }
    }
    println!();
    if issues == 0 {
        println!("{} No issues found.", ui::green("✓"));
    } else {
        println!("{} {issues} issue(s) found.", ui::yellow("!"));
    }
    Ok(())
}

fn run_reset(no_overlay: bool, theme: Option<&str>) -> Result<(), kapture_core::error::CoreError> {
    let ok = Confirm::new("Reset all categories to KDE defaults?")
        .with_default(false)
        .prompt()
        .unwrap_or(false);
    if !ok {
        println!("Cancelled.");
        return Ok(());
    }

    let store = store()?;
    let choice = Select::new(
        "Before reset, save current setup?",
        vec!["Skip", "Save current setup"],
    )
    .prompt()
    .unwrap_or("Skip");
    if choice == "Save current setup" {
        let save_name = inquire::Text::new("Snapshot name:")
            .prompt()
            .unwrap_or_default();
        let save_desc = inquire::Text::new("Description (optional):")
            .prompt()
            .ok()
            .filter(|s| !s.trim().is_empty());
        if !save_name.trim().is_empty() {
            let save_progress = ui::ApplyProgress::plain("Capturing current setup...");
            match ops::save_snapshot(
                &store,
                save_name.trim(),
                save_desc,
                false,
                &CliPrompter,
                &save_progress,
            ) {
                Ok(out) => {
                    save_progress.finish_success("Snapshot captured");
                    print_save_outcome(&out);
                }
                Err(e) => {
                    save_progress.finish_clear();
                    eprintln!("Save failed/skipped: {e}");
                }
            }
        }
    }

    let progress = ui::ApplyProgress::new("Resetting to KDE defaults...");
    let noop_hook = kapture_core::progress::NoopShellRestartHook;
    let (fade_in, fade_out, mut overlay_theme) = overlay_settings(&store);
    if let Some(t) = theme {
        t.clone_into(&mut overlay_theme);
    }
    let overlay_hook =
        kapture_overlay::OverlayShellHook::with_theme(fade_in, fade_out, overlay_theme);
    let hook: &dyn kapture_core::progress::ShellRestartHook = if no_overlay {
        &noop_hook
    } else {
        &overlay_hook
    };
    let report = ops::reset_to_defaults(&store, &progress, hook)?;
    progress.finish_success("Reset finished");
    print_apply_report(&report);
    Ok(())
}
