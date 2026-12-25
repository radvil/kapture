use crate::adapter::{Issue, Outcome, OutcomeStatus};
use crate::adapters::all_adapters;
use crate::error::{CoreError, Result};
use crate::progress::{ProgressEvent, ProgressSink};
use crate::snapshot::{is_valid_name, Snapshot, SNAPSHOT_SCHEMA_VERSION};
use crate::state::{AppState, LastApplied};
use crate::storage::Store;
use chrono::Utc;
use serde_json::Value;
use std::collections::BTreeMap;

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

#[expect(
    clippy::too_many_lines,
    reason = "combined M2.2+M3.1 apply flow; split in follow-up refactor"
)]
pub fn apply_snapshot(
    store: &Store,
    name: &str,
    dry_run: bool,
    progress: &dyn ProgressSink,
) -> Result<ApplyReport> {
    validate_name(name)?;
    let lock = store.acquire_lock()?;
    let snapshot = store.load_snapshot(name)?;

    let adapters = all_adapters();
    let mut items = Vec::new();

    // Validate whole snapshot before changing anything.
    let mut planned = Vec::new();
    for adapter in &adapters {
        let category = adapter.id().to_owned();
        let saved = snapshot.categories.get(adapter.id()).cloned();
        let issues = saved
            .as_ref()
            .map(|v| adapter.validate(v))
            .unwrap_or_default();
        planned.push((category, saved, issues, adapter));
    }

    for (category, saved, issues, adapter) in planned {
        let Some(saved_value) = saved else {
            let fallback = adapter.fallback();
            if dry_run {
                items.push(ApplyItem {
                    category,
                    status: OutcomeStatus::Fallback,
                    message: format!(
                        "missing category; would apply fallback/default: {}",
                        summarize_json(&fallback)
                    ),
                    issues: Vec::new(),
                });
                continue;
            }
            progress.on_progress(ProgressEvent::Step {
                category: category.clone(),
                message: "missing; applying fallback".to_owned(),
            });
            let outcome = match adapter.apply(&fallback) {
                Ok(outcome) => Outcome::fallback(format!("missing category; {}", outcome.message)),
                Err(err) => Outcome::failed(format!("missing category; fallback failed: {err}")),
            };
            items.push(ApplyItem {
                category,
                status: outcome.status,
                message: outcome.message,
                issues: Vec::new(),
            });
            continue;
        };

        if !issues.is_empty() {
            let fallback = adapter.fallback();
            if dry_run {
                items.push(ApplyItem {
                    category,
                    status: OutcomeStatus::Fallback,
                    message: format!(
                        "invalid saved value; would apply fallback/default: {}",
                        summarize_json(&fallback)
                    ),
                    issues,
                });
                continue;
            }
            progress.on_progress(ProgressEvent::Step {
                category: category.clone(),
                message: "invalid; applying fallback".to_owned(),
            });
            let outcome = match adapter.apply(&fallback) {
                Ok(outcome) => {
                    Outcome::fallback(format!("invalid saved value; {}", outcome.message))
                }
                Err(err) => Outcome::failed(format!("invalid saved value; fallback failed: {err}")),
            };
            items.push(ApplyItem {
                category,
                status: outcome.status,
                message: outcome.message,
                issues,
            });
            continue;
        }

        if dry_run {
            items.push(ApplyItem {
                category,
                status: OutcomeStatus::Applied,
                message: format!("would apply: {}", summarize_json(&saved_value)),
                issues,
            });
            continue;
        }

        progress.on_progress(ProgressEvent::Step {
            category: category.clone(),
            message: "applying".to_owned(),
        });

        let outcome = match adapter.apply(&saved_value) {
            Ok(outcome) => outcome,
            Err(err) => Outcome::failed(format!("apply error: {err}")),
        };

        // Read-back: mismatch is treated as failure -> fallback/default.
        let outcome = match adapter.capture() {
            Ok(current) => {
                if current == saved_value {
                    outcome
                } else {
                    Outcome::failed(format!(
                        "{}; read-back mismatch (expected saved value)",
                        outcome.message
                    ))
                }
            }
            Err(err) => Outcome::failed(format!("{}; read-back failed: {err}", outcome.message)),
        };

        let final_outcome = if outcome.status == OutcomeStatus::Failed {
            progress.on_progress(ProgressEvent::Warning(format!(
                "{category}: apply failed, using fallback"
            )));
            let fallback = adapter.fallback();
            match adapter.apply(&fallback) {
                Ok(fb) => {
                    Outcome::fallback(format!("{}; fallback: {}", outcome.message, fb.message))
                }
                Err(err) => Outcome::failed(format!("{}; fallback failed: {err}", outcome.message)),
            }
        } else {
            outcome
        };

        items.push(ApplyItem {
            category,
            status: final_outcome.status,
            message: final_outcome.message,
            issues,
        });
    }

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

pub fn reset_to_defaults(store: &Store, progress: &dyn ProgressSink) -> Result<ApplyReport> {
    let lock = store.acquire_lock()?;
    let adapters = crate::adapters::all_adapters();
    let mut items = Vec::new();
    for adapter in adapters {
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
        items.push(ApplyItem {
            category,
            status: outcome.status,
            message: outcome.message,
            issues: Vec::new(),
        });
    }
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
