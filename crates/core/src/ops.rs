use crate::adapter::{Issue, Outcome, OutcomeStatus};
use crate::adapters::all_adapters;
use crate::error::{CoreError, Result};
use crate::progress::{ProgressEvent, ProgressSink, ShellRestartHook};
use crate::shell;
use crate::snapshot::{is_valid_name, Snapshot, SNAPSHOT_SCHEMA_VERSION};
use crate::state::{AppState, LastApplied};
use crate::storage::Store;
use chrono::Utc;
use serde_json::Value;
use std::collections::BTreeMap;
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct SaveOutcome {
    pub saved: Snapshot,
    pub removed_oldest: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ApplyReport {
    pub snapshot_name: String,
    pub dry_run: bool,
    pub items: Vec<ApplyItem>,
}

#[derive(Debug, Clone)]
pub struct ApplyItem {
    pub category: String,
    pub status: OutcomeStatus,
    pub message: String,
    pub issues: Vec<Issue>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LimitAction {
    Cancel,
    DeleteOldestUnpinned,
}

pub trait LimitPrompter {
    fn confirm_delete_oldest(&self, oldest_name: &str, new_name: &str) -> LimitAction;
}

pub fn now_rfc3339() -> String {
    Utc::now().to_rfc3339()
}

pub fn validate_name(name: &str) -> Result<()> {
    if is_valid_name(name) {
        Ok(())
    } else {
        Err(CoreError::InvalidName {
            name: name.to_owned(),
        })
    }
}

pub fn capture_current(progress: &dyn ProgressSink) -> Result<BTreeMap<String, Value>> {
    let mut categories = BTreeMap::new();
    for adapter in all_adapters() {
        progress.on_progress(ProgressEvent::Step {
            category: adapter.id().to_owned(),
            message: "capturing".to_owned(),
        });
        let value = adapter.capture()?;
        categories.insert(adapter.id().to_owned(), value);
    }
    Ok(categories)
}

pub fn save_snapshot(
    store: &Store,
    name: &str,
    description: Option<String>,
    force_over_limit_delete: bool,
    prompter: &dyn LimitPrompter,
    progress: &dyn ProgressSink,
) -> Result<SaveOutcome> {
    validate_name(name)?;
    let lock = store.acquire_lock()?;
    let config = store.load_config()?;
    let snapshots = store.list_snapshots()?;

    if snapshots.iter().any(|s| s.name == name) {
        return Err(CoreError::SnapshotExists {
            name: name.to_owned(),
        });
    }

    let mut removed_oldest = None;
    if u32::try_from(snapshots.len()).unwrap_or(u32::MAX) >= config.max_snapshots {
        let oldest = oldest_unpinned(&snapshots).ok_or(CoreError::SnapshotLimitReached {
            limit: config.max_snapshots,
        })?;
        if !force_over_limit_delete {
            match prompter.confirm_delete_oldest(&oldest.name, name) {
                LimitAction::Cancel => {
                    return Err(CoreError::SnapshotLimitReached {
                        limit: config.max_snapshots,
                    });
                }
                LimitAction::DeleteOldestUnpinned => {}
            }
        }

        // Capture new snapshot first (as roadmap says), then remove oldest, then save.
        let categories = capture_current(progress)?;
        let mut snapshot = Snapshot::new(name, now_rfc3339());
        snapshot.description = description;
        snapshot.categories = categories;
        store.delete_snapshot(&lock, &oldest.name)?;
        store.save_snapshot(&lock, &snapshot)?;
        removed_oldest = Some(oldest.name.clone());
        return Ok(SaveOutcome {
            saved: snapshot,
            removed_oldest,
        });
    }

    let categories = capture_current(progress)?;
    let mut snapshot = Snapshot::new(name, now_rfc3339());
    snapshot.description = description;
    snapshot.categories = categories;
    store.save_snapshot(&lock, &snapshot)?;
    Ok(SaveOutcome {
        saved: snapshot,
        removed_oldest,
    })
}

fn oldest_unpinned(snapshots: &[Snapshot]) -> Option<&Snapshot> {
    snapshots
        .iter()
        .filter(|s| !s.pinned)
        .min_by(|a, b| a.created_at.cmp(&b.created_at).then(a.name.cmp(&b.name)))
}

pub fn has_unpinned(snapshots: &[Snapshot]) -> bool {
    snapshots.iter().any(|s| !s.pinned)
}

pub fn list_snapshots(store: &Store) -> Result<(Vec<Snapshot>, Option<String>)> {
    let snapshots = store.list_snapshots()?;
    let state = store.load_state()?;
    Ok((snapshots, state.last_applied.map(|l| l.snapshot_name)))
}

pub fn show_snapshot(store: &Store, name: &str) -> Result<Snapshot> {
    validate_name(name)?;
    store.load_snapshot(name)
}

pub fn remove_snapshot(store: &Store, name: &str) -> Result<()> {
    validate_name(name)?;
    let lock = store.acquire_lock()?;
    store.delete_snapshot(&lock, name)?;
    let mut state = store.load_state()?;
    if state
        .last_applied
        .as_ref()
        .is_some_and(|l| l.snapshot_name == name)
    {
        state.last_applied = None;
        store.save_state(&lock, &state)?;
    }
    Ok(())
}

pub fn update_snapshot(store: &Store, name: &str, progress: &dyn ProgressSink) -> Result<Snapshot> {
    validate_name(name)?;
    let lock = store.acquire_lock()?;
    let mut existing = store.load_snapshot(name)?;
    let categories = capture_current(progress)?;
    existing.categories = categories;
    existing.updated_at = now_rfc3339();
    existing.schema_version = SNAPSHOT_SCHEMA_VERSION;
    store.save_snapshot(&lock, &existing)?;
    Ok(existing)
}

pub fn pin_snapshot(store: &Store, name: &str, pinned: bool) -> Result<Snapshot> {
    validate_name(name)?;
    let lock = store.acquire_lock()?;
    let mut snapshot = store.load_snapshot(name)?;
    snapshot.pinned = pinned;
    snapshot.updated_at = now_rfc3339();
    store.save_snapshot(&lock, &snapshot)?;
    Ok(snapshot)
}

pub fn rename_snapshot(store: &Store, old: &str, new: &str) -> Result<Snapshot> {
    validate_name(old)?;
    validate_name(new)?;
    let lock = store.acquire_lock()?;
    if store.snapshot_exists(new)? {
        return Err(CoreError::SnapshotExists {
            name: new.to_owned(),
        });
    }
    let mut snapshot = store.load_snapshot(old)?;
    new.clone_into(&mut snapshot.name);
    snapshot.updated_at = now_rfc3339();
    store.save_snapshot(&lock, &snapshot)?;
    store.delete_snapshot(&lock, old)?;

    // Update last-applied pointer if needed.
    let mut state = store.load_state()?;
    if state
        .last_applied
        .as_ref()
        .is_some_and(|l| l.snapshot_name == old)
    {
        if let Some(last) = state.last_applied.as_mut() {
            new.clone_into(&mut last.snapshot_name);
        }
        store.save_state(&lock, &state)?;
    }
    Ok(snapshot)
}

pub fn copy_snapshot(
    store: &Store,
    source: &str,
    new_name: &str,
    prompter: &dyn LimitPrompter,
) -> Result<SaveOutcome> {
    validate_name(source)?;
    validate_name(new_name)?;
    let lock = store.acquire_lock()?;
    let config = store.load_config()?;
    let snapshots = store.list_snapshots()?;
    if snapshots.iter().any(|s| s.name == new_name) {
        return Err(CoreError::SnapshotExists {
            name: new_name.to_owned(),
        });
    }

    let mut source_snapshot = store.load_snapshot(source)?;
    let mut removed_oldest = None;
    if u32::try_from(snapshots.len()).unwrap_or(u32::MAX) >= config.max_snapshots {
        let oldest = oldest_unpinned(&snapshots).ok_or(CoreError::SnapshotLimitReached {
            limit: config.max_snapshots,
        })?;
        if oldest.name == source {
            return Err(CoreError::CannotDeleteSource {
                name: source.to_owned(),
                limit: config.max_snapshots,
            });
        }
        match prompter.confirm_delete_oldest(&oldest.name, new_name) {
            LimitAction::Cancel => {
                return Err(CoreError::SnapshotLimitReached {
                    limit: config.max_snapshots,
                });
            }
            LimitAction::DeleteOldestUnpinned => {}
        }
        store.delete_snapshot(&lock, &oldest.name)?;
        removed_oldest = Some(oldest.name.clone());
    }

    let now = now_rfc3339();
    new_name.clone_into(&mut source_snapshot.name);
    source_snapshot.created_at.clone_from(&now);
    source_snapshot.updated_at = now;
    source_snapshot.pinned = false;
    store.save_snapshot(&lock, &source_snapshot)?;
    Ok(SaveOutcome {
        saved: source_snapshot,
        removed_oldest,
    })
}

type PlannedAdapter<'a> = (
    String,
    Option<Value>,
    Vec<Issue>,
    &'a dyn crate::adapter::Adapter,
);

fn finish_plasmashell_restart(progress: &dyn ProgressSink) -> Option<String> {
    let started = shell::start_plasmashell();
    if started {
        let ready =
            shell::wait_for_plasmashell(Duration::from_secs(15), Duration::from_millis(2500));
        if ready {
            return None;
        }
        let note =
            "plasmashell started but D-Bus readiness was not confirmed before timeout".to_owned();
        progress.on_progress(ProgressEvent::Warning(note.clone()));
        return Some(note);
    }
    let note = "failed to start plasma-plasmashell.service; run `systemctl --user start plasma-plasmashell.service`"
        .to_owned();
    progress.on_progress(ProgressEvent::Warning(note.clone()));
    Some(note)
}

fn apply_fallback(
    adapter: &dyn crate::adapter::Adapter,
    prefix: &str,
    step_message: &str,
    progress: Option<(&dyn ProgressSink, &str)>,
) -> Outcome {
    let fallback = adapter.fallback();
    if let Some((sink, category)) = progress {
        sink.on_progress(ProgressEvent::Step {
            category: category.to_owned(),
            message: step_message.to_owned(),
        });
    }
    match adapter.apply(&fallback) {
        Ok(outcome) => Outcome::fallback(format!("{prefix}; {}", outcome.message)),
        Err(err) => Outcome::failed(format!("{prefix}; fallback failed: {err}")),
    }
}

fn verify_or_fallback(
    category: &str,
    saved_value: &Value,
    adapter: &dyn crate::adapter::Adapter,
    outcome: Outcome,
    progress: &dyn ProgressSink,
) -> Outcome {
    let outcome = match adapter.capture() {
        Ok(current) if current == *saved_value => outcome,
        Ok(_) => Outcome::failed(format!(
            "{}; read-back mismatch (expected saved value)",
            outcome.message
        )),
        Err(err) => Outcome::failed(format!("{}; read-back failed: {err}", outcome.message)),
    };
    if outcome.status != OutcomeStatus::Failed {
        return outcome;
    }
    progress.on_progress(ProgressEvent::Warning(format!(
        "{category}: apply failed, using fallback"
    )));
    let fallback = adapter.fallback();
    match adapter.apply(&fallback) {
        Ok(fb) => Outcome::fallback(format!("{}; fallback: {}", outcome.message, fb.message)),
        Err(err) => Outcome::failed(format!("{}; fallback failed: {err}", outcome.message)),
    }
}

fn apply_one(
    category: String,
    saved: Option<Value>,
    issues: Vec<Issue>,
    adapter: &dyn crate::adapter::Adapter,
    dry_run: bool,
    progress: &dyn ProgressSink,
) -> ApplyItem {
    let Some(saved_value) = saved else {
        let fallback = adapter.fallback();
        if dry_run {
            return ApplyItem {
                category,
                status: OutcomeStatus::Fallback,
                message: format!(
                    "missing category; would apply fallback/default: {}",
                    summarize_json(&fallback)
                ),
                issues: Vec::new(),
            };
        }
        let outcome = apply_fallback(
            adapter,
            "missing category",
            "missing; applying fallback",
            Some((progress, &category)),
        );
        return ApplyItem {
            category,
            status: outcome.status,
            message: outcome.message,
            issues: Vec::new(),
        };
    };

    if !issues.is_empty() {
        let fallback = adapter.fallback();
        if dry_run {
            return ApplyItem {
                category,
                status: OutcomeStatus::Fallback,
                message: format!(
                    "invalid saved value; would apply fallback/default: {}",
                    summarize_json(&fallback)
                ),
                issues,
            };
        }
        let outcome = apply_fallback(
            adapter,
            "invalid saved value",
            "invalid; applying fallback",
            Some((progress, &category)),
        );
        return ApplyItem {
            category,
            status: outcome.status,
            message: outcome.message,
            issues,
        };
    }

    if dry_run {
        return ApplyItem {
            category,
            status: OutcomeStatus::Applied,
            message: format!("would apply: {}", summarize_json(&saved_value)),
            issues,
        };
    }

    progress.on_progress(ProgressEvent::Step {
        category: category.clone(),
        message: "applying".to_owned(),
    });
    let outcome = match adapter.apply(&saved_value) {
        Ok(outcome) => outcome,
        Err(err) => Outcome::failed(format!("apply error: {err}")),
    };
    let final_outcome = verify_or_fallback(&category, &saved_value, adapter, outcome, progress);
    ApplyItem {
        category,
        status: final_outcome.status,
        message: final_outcome.message,
        issues,
    }
}

fn planned_adapters<'a>(
    adapters: &'a [Box<dyn crate::adapter::Adapter>],
    snapshot: &Snapshot,
) -> Vec<PlannedAdapter<'a>> {
    let mut planned = Vec::new();
    for adapter in adapters {
        let category = adapter.id().to_owned();
        let saved = snapshot.categories.get(adapter.id()).cloned();
        let issues = saved
            .as_ref()
            .map(|v| adapter.validate(v))
            .unwrap_or_default();
        planned.push((category, saved, issues, adapter.as_ref()));
    }
    planned
}

fn apply_selected(
    planned: &[PlannedAdapter<'_>],
    items: &mut [Option<ApplyItem>],
    restart_required: bool,
    dry_run: bool,
    progress: &dyn ProgressSink,
) {
    for (idx, (category, saved, issues, adapter)) in planned.iter().enumerate() {
        if adapter.requires_plasmashell_restart() != restart_required {
            continue;
        }
        items[idx] = Some(apply_one(
            category.clone(),
            saved.clone(),
            issues.clone(),
            *adapter,
            dry_run,
            progress,
        ));
    }
}

pub fn apply_snapshot(
    store: &Store,
    name: &str,
    dry_run: bool,
    skip: &[String],
    progress: &dyn ProgressSink,
    shell_hook: &dyn ShellRestartHook,
) -> Result<ApplyReport> {
    validate_name(name)?;
    let lock = store.acquire_lock()?;
    let snapshot = store.load_snapshot(name)?;
    let adapters = all_adapters();
    let planned = planned_adapters(&adapters, &snapshot);
    let skip_set: std::collections::BTreeSet<String> = skip.iter().cloned().collect();
    let known_ids: std::collections::BTreeSet<String> =
        adapters.iter().map(|a| a.id().to_owned()).collect();
    let unknown: Vec<String> = skip_set
        .iter()
        .filter(|id| !known_ids.contains(*id))
        .cloned()
        .collect();
    if !unknown.is_empty() {
        return Err(CoreError::Message(format!(
            "unknown --skip category id(s): {} (known: {})",
            unknown.join(", "),
            known_ids.iter().cloned().collect::<Vec<_>>().join(", ")
        )));
    }
    let mut skipped_items: Vec<ApplyItem> = Vec::new();
    let mut planned_kept = Vec::new();
    for p in planned {
        if skip_set.contains(&p.0) {
            skipped_items.push(ApplyItem {
                category: p.0.clone(),
                status: OutcomeStatus::Skipped,
                message: "skipped by --skip".to_owned(),
                issues: Vec::new(),
            });
        } else {
            planned_kept.push(p);
        }
    }
    let planned = planned_kept;
    let needs_restart_window = !dry_run
        && planned
            .iter()
            .any(|(_, _, _, a)| a.requires_plasmashell_restart());
    let mut items: Vec<Option<ApplyItem>> = vec![None; planned.len()];

    // Start overlay before applying so the restart window is covered (milestone 1: solid hold).
    let hook_active = needs_restart_window && shell_hook.begin(progress);

    // Apply live (non-restart) categories first.
    apply_selected(&planned, &mut items, false, dry_run, progress);

    if needs_restart_window {
        progress.on_progress(ProgressEvent::Info(
            "restarting plasmashell for layout/wallpaper changes".to_owned(),
        ));
        if !shell::stop_plasmashell() {
            progress.on_progress(ProgressEvent::Warning(
                "could not stop plasmashell via systemctl --user; continuing with apply".to_owned(),
            ));
        }
        apply_selected(&planned, &mut items, true, dry_run, progress);
        if let Some(note) = finish_plasmashell_restart(progress) {
            for item in items.iter_mut().flatten() {
                if planned
                    .iter()
                    .any(|(c, _, _, a)| c == &item.category && a.requires_plasmashell_restart())
                {
                    item.message = format!("{}; {note}", item.message);
                }
            }
        }
        if hook_active {
            shell_hook.end(progress);
        }
    } else {
        apply_selected(&planned, &mut items, true, dry_run, progress);
    }

    let mut items: Vec<ApplyItem> = items.into_iter().flatten().collect();
    items.extend(skipped_items);
    if !dry_run {
        let has_failure = items
            .iter()
            .any(|i| matches!(i.status, OutcomeStatus::Failed));
        let partial = has_failure
            || items
                .iter()
                .any(|i| matches!(i.status, OutcomeStatus::Fallback | OutcomeStatus::Skipped));
        let state = AppState {
            last_applied: Some(LastApplied {
                snapshot_name: name.to_owned(),
                applied_at: now_rfc3339(),
                partial,
            }),
        };
        store.save_state(&lock, &state)?;
    }

    Ok(ApplyReport {
        snapshot_name: name.to_owned(),
        dry_run,
        items,
    })
}

fn summarize_json(value: &Value) -> String {
    match value {
        Value::Object(map) => {
            let mut parts = Vec::new();
            for (k, v) in map.iter().take(4) {
                let val = match v {
                    Value::String(s) => s.clone(),
                    Value::Null => "null".to_owned(),
                    other => other.to_string(),
                };
                parts.push(format!("{k}={val}"));
            }
            if map.len() > 4 {
                parts.push("...".to_owned());
            }
            parts.join(", ")
        }
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

#[derive(Debug, Clone)]
pub struct StatusReport {
    pub last_applied: Option<LastApplied>,
    pub changed_since_last_apply: Option<bool>,
}

pub fn status(store: &Store, progress: &dyn ProgressSink) -> Result<StatusReport> {
    let state = store.load_state()?;
    let Some(last) = state.last_applied.clone() else {
        return Ok(StatusReport {
            last_applied: None,
            changed_since_last_apply: None,
        });
    };

    if last.snapshot_name == "defaults" || last.snapshot_name == "<defaults>" {
        let current = capture_current(progress)?;
        let defaults = default_categories();
        return Ok(StatusReport {
            last_applied: Some(last),
            changed_since_last_apply: Some(current != defaults),
        });
    }

    let changed = match store.load_snapshot(&last.snapshot_name) {
        Ok(snapshot) => {
            let current = capture_current(progress)?;
            Some(snapshot.categories != current)
        }
        Err(CoreError::SnapshotNotFound { .. } | CoreError::InvalidName { .. }) => None,
        Err(e) => return Err(e),
    };
    Ok(StatusReport {
        last_applied: Some(last),
        changed_since_last_apply: changed,
    })
}

fn default_categories() -> BTreeMap<String, Value> {
    let mut categories = BTreeMap::new();
    for adapter in crate::adapters::all_adapters() {
        categories.insert(adapter.id().to_owned(), adapter.fallback());
    }
    categories
}

#[derive(Debug, Clone)]
pub struct DiffEntry {
    pub category: String,
    pub changed: bool,
    pub details: String,
}

pub fn diff_snapshots(
    store: &Store,
    name: &str,
    other: Option<&str>,
    progress: &dyn ProgressSink,
) -> Result<Vec<DiffEntry>> {
    validate_name(name)?;
    let left = store.load_snapshot(name)?;
    let right_categories = if let Some(other) = other {
        validate_name(other)?;
        store.load_snapshot(other)?.categories
    } else {
        capture_current(progress)?
    };
    let mut entries = Vec::new();
    let adapters = crate::adapters::all_adapters();
    for adapter in adapters {
        let id = adapter.id().to_owned();
        let l = left.categories.get(&id);
        let r = right_categories.get(&id);
        let changed = l != r;
        let details = if changed {
            format!(
                "left={} right={}",
                l.map_or_else(|| "missing".to_owned(), summarize_json),
                r.map_or_else(|| "missing".to_owned(), summarize_json)
            )
        } else {
            "same".to_owned()
        };
        entries.push(DiffEntry {
            category: id,
            changed,
            details,
        });
    }
    Ok(entries)
}

pub fn check_snapshot(store: &Store, name: &str) -> Result<Vec<ApplyItem>> {
    validate_name(name)?;
    let snapshot = store.load_snapshot(name)?;
    let mut items = Vec::new();
    for adapter in crate::adapters::all_adapters() {
        let category = adapter.id().to_owned();
        let Some(saved) = snapshot.categories.get(adapter.id()) else {
            items.push(ApplyItem {
                category,
                status: OutcomeStatus::Skipped,
                message: "missing category in snapshot".to_owned(),
                issues: vec![Issue::new("missing category")],
            });
            continue;
        };
        let issues = adapter.validate(saved);
        let status = if issues.is_empty() {
            OutcomeStatus::Applied
        } else {
            OutcomeStatus::Failed
        };
        let message = if issues.is_empty() {
            "ok".to_owned()
        } else {
            format!("{} issue(s)", issues.len())
        };
        items.push(ApplyItem {
            category,
            status,
            message,
            issues,
        });
    }
    Ok(items)
}

pub fn reset_to_defaults(
    store: &Store,
    progress: &dyn ProgressSink,
    shell_hook: &dyn ShellRestartHook,
) -> Result<ApplyReport> {
    let lock = store.acquire_lock()?;
    let adapters = crate::adapters::all_adapters();
    let mut items: Vec<Option<ApplyItem>> = vec![None; adapters.len()];
    let needs_restart_window = adapters.iter().any(|a| a.requires_plasmashell_restart());

    let hook_active = if needs_restart_window {
        shell_hook.begin(progress)
    } else {
        false
    };

    for (idx, adapter) in adapters.iter().enumerate() {
        if adapter.requires_plasmashell_restart() {
            continue;
        }
        let category = adapter.id().to_owned();
        progress.on_progress(ProgressEvent::Step {
            category: category.clone(),
            message: "resetting to default".to_owned(),
        });
        let fallback = adapter.fallback();
        let outcome = match adapter.apply(&fallback) {
            Ok(outcome) => outcome,
            Err(err) => Outcome::failed(format!("reset error: {err}")),
        };
        items[idx] = Some(ApplyItem {
            category,
            status: outcome.status,
            message: outcome.message,
            issues: Vec::new(),
        });
    }

    if needs_restart_window {
        progress.on_progress(ProgressEvent::Info(
            "restarting plasmashell for layout/wallpaper changes".to_owned(),
        ));
        let stopped = shell::stop_plasmashell();
        if !stopped {
            progress.on_progress(ProgressEvent::Warning(
                "could not stop plasmashell via systemctl --user; continuing with apply".to_owned(),
            ));
        }

        for (idx, adapter) in adapters.iter().enumerate() {
            if !adapter.requires_plasmashell_restart() {
                continue;
            }
            let category = adapter.id().to_owned();
            progress.on_progress(ProgressEvent::Step {
                category: category.clone(),
                message: "resetting to default".to_owned(),
            });
            let fallback = adapter.fallback();
            let outcome = match adapter.apply(&fallback) {
                Ok(outcome) => outcome,
                Err(err) => Outcome::failed(format!("reset error: {err}")),
            };
            items[idx] = Some(ApplyItem {
                category,
                status: outcome.status,
                message: outcome.message,
                issues: Vec::new(),
            });
        }

        let restart_note = finish_plasmashell_restart(progress);
        if let Some(note) = restart_note {
            for (idx, item) in items.iter_mut().enumerate() {
                if adapters[idx].requires_plasmashell_restart() {
                    if let Some(item) = item {
                        item.message = format!("{}; {note}", item.message);
                    }
                }
            }
        }

        if hook_active {
            shell_hook.end(progress);
        }
    }

    let items: Vec<ApplyItem> = items.into_iter().flatten().collect();
    let has_failure = items
        .iter()
        .any(|i| matches!(i.status, OutcomeStatus::Failed));
    let partial = has_failure
        || items
            .iter()
            .any(|i| matches!(i.status, OutcomeStatus::Fallback | OutcomeStatus::Skipped));
    let state = AppState {
        last_applied: Some(LastApplied {
            snapshot_name: "defaults".to_owned(),
            applied_at: now_rfc3339(),
            partial,
        }),
    };
    store.save_state(&lock, &state)?;
    Ok(ApplyReport {
        snapshot_name: "defaults".to_owned(),
        dry_run: false,
        items,
    })
}
