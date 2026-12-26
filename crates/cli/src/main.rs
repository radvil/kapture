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
    Reset,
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
        Command::Apply { name, dry_run } => run_apply(&name, dry_run),
        Command::Pin { name } => run_pin(&name, true),
        Command::Unpin { name } => run_pin(&name, false),
        Command::Rename { old, new } => run_rename(&old, &new),
        Command::Copy { name, new } => run_copy(&name, &new),
        Command::Status => run_status(),
        Command::Diff { name, other } => run_diff(&name, other.as_deref()),
        Command::Check { name } => run_check(&name),
        Command::Reset => run_reset(),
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

fn run_completions(shell: Shell) {
    let mut cmd = Cli::command();
    clap_complete::generate(shell, &mut cmd, "kapture", &mut io::stdout());
}

fn print_report(report: &DoctorReport) {
    println!("kapture doctor");
    println!();

    let mut ok_count = 0usize;
    let mut warning_count = 0usize;
    let mut missing_count = 0usize;

    for check in &report.checks {
        let marker = match check.status {
            CheckStatus::Ok => {
                ok_count += 1;
                "[ok]"
            }
            CheckStatus::Warning => {
                warning_count += 1;
                "[warn]"
            }
            CheckStatus::Missing => {
                missing_count += 1;
                "[miss]"
            }
        };

        println!("{marker:<7} {:<34} {}", check.name, check.details);
    }

    println!();
    println!("Summary: {ok_count} ok, {warning_count} warning(s), {missing_count} missing");

    if report.is_ready() {
        println!("Status: ready for basic kapture workflows.");
    } else {
        println!("Status: missing required dependencies; install/fix missing items before using kapture.");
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
            println!("Snapshot limit reached ({limit}). No changes made.");
            Ok(())
        }
        Err(err) => {
            progress.finish_clear();
            Err(err)
        }
    }
}

fn print_save_outcome(outcome: &SaveOutcome) {
    println!("Saved snapshot '{}'.", outcome.saved.name);
    if let Some(desc) = &outcome.saved.description {
        println!("Description: {desc}");
    }
    println!("Created: {}", outcome.saved.created_at);
    println!("Categories: {}", outcome.saved.categories.len());
    if let Some(oldest) = &outcome.removed_oldest {
        println!("Removed oldest unpinned snapshot: {oldest}");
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
        println!("No snapshots.");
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

        // For the blue-chip case, we print the chip and then pad manually.
        if use_chip {
            // chip has visible length = name.len() + 2 spaces; pad to 22 visible chars
            let visible = s.name.chars().count() + 2;
            let pad = 22usize.saturating_sub(visible);
            let padding = " ".repeat(pad);
            println!("{name_colored}{padding} {pin_colored} {created:<18} {updated:<18} {desc}");
        } else {
            println!("{name_colored} {pin_colored} {created:<18} {updated:<18} {desc}");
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

    println!("Name: {}", snapshot.name);
    println!(
        "Description: {}",
        snapshot.description.clone().unwrap_or_default()
    );
    println!("Created: {}", snapshot.created_at);
    println!("Updated: {}", snapshot.updated_at);
    println!("Pinned: {}", snapshot.pinned);
    println!("Schema version: {}", snapshot.schema_version);
    println!("Categories ({}):", snapshot.categories.len());
    for (id, value) in &snapshot.categories {
        println!("- {id}: {}", summarize_value(value));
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
    println!("Removed snapshot '{name}'.");
    Ok(())
}

fn run_update(name: &str) -> Result<(), kapture_core::error::CoreError> {
    let store = store()?;
    let progress = ui::ApplyProgress::plain("Capturing current setup...");
    let snapshot = ops::update_snapshot(&store, name, &progress)?;
    progress.finish_success("Snapshot updated");
    println!("Updated snapshot '{}'.", snapshot.name);
    println!("Updated at: {}", snapshot.updated_at);
    println!("Categories: {}", snapshot.categories.len());
    Ok(())
}

#[expect(
    clippy::too_many_lines,
    reason = "combined M2.2+M3.1 interactive apply flow; split in follow-up refactor"
)]
fn run_apply(name: &str, dry_run: bool) -> Result<(), kapture_core::error::CoreError> {
    let store = store()?;

    if !dry_run {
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
                        println!("Cannot save: all snapshots are pinned and the limit ({}) is reached. No changes made.", cfg.max_snapshots);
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
                            println!("Save skipped (no name).");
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
                                    println!("Snapshot limit reached ({limit}). No changes made.");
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
                    println!("Save skipped (no name).");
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
                            println!("Snapshot limit reached ({limit}). No changes made.");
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
    let report = ops::apply_snapshot(&store, name, dry_run, &progress)?;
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
            println!("  issue: {}", issue.message);
        }
    }

    println!();
    println!(
        "Summary: {applied} applied, {fallback} fell back, {failed} failed, {skipped} skipped"
    );
    let partial = fallback > 0 || failed > 0 || skipped > 0;
    if report.dry_run {
        println!("Dry run only: no changes applied.");
    } else {
        println!("Partial: {}", if partial { "yes" } else { "no" });
        println!("Last applied state updated.");
    }
}

fn run_pin(name: &str, pinned: bool) -> Result<(), kapture_core::error::CoreError> {
    let store = store()?;
    let snapshot = ops::pin_snapshot(&store, name, pinned)?;
    if pinned {
        println!("Pinned snapshot '{}'.", snapshot.name);
    } else {
        println!("Unpinned snapshot '{}'.", snapshot.name);
    }
    Ok(())
}

fn run_rename(old: &str, new: &str) -> Result<(), kapture_core::error::CoreError> {
    let store = store()?;
    let snapshot = ops::rename_snapshot(&store, old, new)?;
    println!("Renamed snapshot to '{}'.", snapshot.name);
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
            println!("Last applied: {}", last.snapshot_name);
            println!("Applied at: {}", last.applied_at);
            println!("Partial: {}", if last.partial { "yes" } else { "no" });
            match report.changed_since_last_apply {
                Some(true) => println!("Changed since last apply: yes"),
                Some(false) => println!("Changed since last apply: no"),
                None => {
                    println!("Changed since last apply: unknown (snapshot missing or unavailable)");
                }
            }
        }
        None => println!("No snapshot has been applied yet."),
    }
    Ok(())
}

fn run_diff(name: &str, other: Option<&str>) -> Result<(), kapture_core::error::CoreError> {
    let store = store()?;
    let progress = ui::ApplyProgress::plain("Comparing snapshots...");
    let entries = ops::diff_snapshots(&store, name, other, &progress)?;
    progress.finish_clear();
    let target = other.unwrap_or("<current setup>");
    println!("Diff: {name} vs {target}");
    let mut changed = 0usize;
    for e in entries {
        if e.changed {
            changed += 1;
            println!("- {:<20} changed  {}", e.category, e.details);
        } else {
            println!("- {:<20} same", e.category);
        }
    }
    println!();
    println!("Changed categories: {changed}");
    Ok(())
}

fn run_check(name: &str) -> Result<(), kapture_core::error::CoreError> {
    let store = store()?;
    let items = ops::check_snapshot(&store, name)?;
    println!("Check snapshot '{name}' (value/structure checks; does not verify installed packages/resources on disk):");
    let mut issues = 0usize;
    for item in items {
        if item.issues.is_empty() {
            println!("- {:<20} ok", item.category);
        } else {
            issues += item.issues.len();
            println!("- {:<20} {} issue(s)", item.category, item.issues.len());
            for issue in item.issues {
                println!("  issue: {}", issue.message);
            }
        }
    }
    println!();
    println!("Total issues: {issues}");
    Ok(())
}

fn run_reset() -> Result<(), kapture_core::error::CoreError> {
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
    let report = ops::reset_to_defaults(&store, &progress)?;
    progress.finish_success("Reset finished");
    print_apply_report(&report);
    Ok(())
}
