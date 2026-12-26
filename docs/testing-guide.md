# Kapture Manual Testing Guide

Step-by-step guide for trying every `kapture` feature on a real KDE Plasma machine.

This guide is for manual verification. Kapture has no automated tests; use a safe environment and keep backups.

## 0. Safety first (before testing)

**What this is:** Protects your current desktop/login setup so you can recover if an apply/reset/layout test goes wrong.

**Steps**
1. Back up your user KDE config:
   ```bash
   cp -a ~/.config ~/config-backup-$(date +%F)
   ```
2. Back up login manager config (if present):
   ```bash
   sudo cp -a /var/lib/plasmalogin ~/plasmalogin-backup
   [ -f /etc/plasmalogin.conf ] && sudo cp -a /etc/plasmalogin.conf ~/plasmalogin.conf.backup
   ```
3. Keep a terminal window open during layout/login tests.
4. Know the Plasma shell recovery command:
   ```bash
   systemctl --user start plasma-plasmashell.service
   ```

**What to expect**
- Backup directories/files are created.
- If something breaks later, you can restore files manually and restart Plasma shell.

**Notes**
- Avoid testing layout/login apply on your only working setup first. A spare user/VM is safer for milestone 4/5 behavior.
- `kapture` makes no automatic backup before apply.

## 1. Build / install (smoke setup)

**What this is:** Confirms the workspace builds and binaries are available.

**Steps**
1. Build:
   ```bash
   cargo build --workspace
   ```
2. Run CLI help:
   ```bash
   cargo run -p kapture -- --help
   ```
3. (Optional) install:
   ```bash
   cargo install --path crates/cli
   ```

**What to expect**
- Build completes successfully.
- `--help` lists commands: `doctor`, `save`, `list`, `show`, `remove`, `update`, `apply`, `pin`, `unpin`, `rename`, `copy`, `status`, `diff`, `check`, `reset`, `completions`.

## 2. `doctor` (environment check)

**What this is:** Checks Plasma version, required commands, and login-manager availability.

**Steps**
1. Run:
   ```bash
   kapture doctor
   ```

**What to expect**
- A checklist with `[ok]`, `[warn]`, or `[miss]` markers.
- Summary counts (`ok`, `warning(s)`, `missing`).
- Final status:
  - `ready for basic kapture workflows.` when required deps are present.
  - or a message telling you to fix missing required dependencies.

**If it fails/warns**
- Install missing commands/packages shown by doctor.
- Login-manager warnings mean login-screen capture/apply may be limited.

## 3. `save` (capture current setup)

**What this is:** Captures the current desktop setup into a named snapshot.

**Steps**
1. Save a baseline snapshot:
   ```bash
   kapture save baseline -d "before testing"
   ```
2. Try an invalid name (expected error):
   ```bash
   kapture save "Bad Name"
   ```

**What to expect**
- Valid save prints progress/info lines (categories captured) and `Saved snapshot 'baseline'.`
- It shows created timestamp and category count.
- Invalid name returns a clear error asking for lowercase letters, digits, `-` or `_`.

**Notes**
- Snapshots are stored under `~/.local/share/kapture/snapshots/<name>.json`.
- Default limit is 10 snapshots (`maxSnapshots` in `~/.config/kapture/config.json`).

## 4. `list` (see snapshots)

**What this is:** Shows all snapshots, dates, pinned marker, and last-applied marker.

**Steps**
1. Run:
   ```bash
   kapture list
   ```

**What to expect**
- A table with columns: name, created, updated, pinned, last.
- `baseline` appears.
- `last` is empty until you apply a snapshot.

## 5. `show` (inspect snapshot)

**What this is:** Shows snapshot metadata and captured categories.

**Steps**
1. Human-readable view:
   ```bash
   kapture show baseline
   ```
2. Raw JSON:
   ```bash
   kapture show baseline --json
   ```

**What to expect**
- Human-readable view shows name/description/created/updated/pinned/schema and category summaries.
- `--json` prints the full snapshot JSON (including `categories` payload).
- For a non-existent name, error suggests `kapture list`.

## 6. `update` (refresh snapshot content)

**What this is:** Re-captures current setup into an existing snapshot while keeping the same name and creation date.

**Steps**
1. Make a small safe desktop change (for example icon theme or color scheme).
2. Run:
   ```bash
   kapture update baseline
   ```
3. Show it again:
   ```bash
   kapture show baseline
   ```

**What to expect**
- `Updated snapshot 'baseline'.`
- `Updated at` changes.
- `Created` (from `show`/`list`) stays the same.
- Categories are recaptured (all registered adapters).

## 7. `status` (last applied / drift)

**What this is:** Shows the last applied snapshot and whether current setup differs.

**Steps**
1. Before any apply:
   ```bash
   kapture status
   ```
2. After an apply (see apply section), run it again.

**What to expect**
- Before apply: `No snapshot has been applied yet.` (or no last-applied info).
- After apply: last-applied snapshot name/time and a message indicating whether setup changed since apply.

## 8. `diff` (compare setups)

**What this is:** Compares a snapshot against current setup, or compares two snapshots.

**Steps**
1. Compare snapshot to current setup:
   ```bash
   kapture diff baseline
   ```
2. Create another snapshot and compare:
   ```bash
   kapture save variant -d "after a change"
   kapture diff baseline variant
   ```

**What to expect**
- If identical: a "No differences" style message.
- If different: per-category diff output showing changed keys/values.
- Diff is value-level (based on captured snapshot data).

## 9. `check` (validate before apply)

**What this is:** Checks snapshot values/structure without applying changes.

**Steps**
1. Run:
   ```bash
   kapture check baseline
   ```

**What to expect**
- Per-category `ok` / `issue` / `missing` style output and a summary.
- Issues for empty/incomplete captured categories may appear on systems where some files are missing/empty (e.g. login config not readable).
- This is a safety/inspection check; it does **not** modify your system.

**Important**
- `check` is value/structure-level, not a deep "is this theme/plugin installed" verifier for every resource.

## 10. `apply --dry-run` (preview)

**What this is:** Shows what apply would do, without changing files/settings.

**Steps**
1. Run:
   ```bash
   kapture apply baseline --dry-run
   ```

**What to expect**
- A dry-run report listing categories as `applied` / `fallback` / `failed` / `skipped` with messages.
- A summary line with counts.
- No actual system changes (no sudo prompt for login apply during dry-run).

**How to read statuses**
- `applied` (green): would apply snapshot value.
- `fallback` (yellow): missing/invalid category; fallback/default behavior would be used.
- `failed` (red): adapter could not apply.
- `skipped`: intentionally not applied.

## 11. `apply` (real apply)

**What this is:** Applies a snapshot to the current system.

**Steps**
1. (Recommended) save a safety snapshot first:
   ```bash
   kapture save before-apply -d "safety point"
   ```
2. Apply target snapshot:
   ```bash
   kapture apply baseline
   ```
3. When prompted "Before applying, save current setup?" choose:
   - `Skip`, or
   - `Save current setup` (then enter a name if asked).

**What to expect**
- Progress lines per category.
- Apply report with per-category status and summary.
- `status` updated to last applied snapshot after a real (non-dry-run) apply.
- If login screen apply needs sudo, you may get a sudo prompt (only for the login-screen step).

**If something fails**
- Other categories may still be applied; check the report.
- Login helper/sudo refusal is reported as a failed login-screen item and should not roll back other categories.
- Use your safety snapshot / backups to recover.

## 12. `pin` / `unpin` (protect snapshots)

**What this is:** Marks snapshots as protected from automatic oldest-unpinned deletion when limit is reached.

**Steps**
1. Pin:
   ```bash
   kapture pin baseline
   ```
2. Check list:
   ```bash
   kapture list
   ```
3. Unpin:
   ```bash
   kapture unpin baseline
   ```

**What to expect**
- Confirmation messages.
- `list` shows `yes/no` in pinned column.

## 13. `rename` (rename snapshot)

**What this is:** Renames a snapshot (name must be unique and valid).

**Steps**
1. Rename:
   ```bash
   kapture rename variant variant-old
   ```
2. Verify:
   ```bash
   kapture list
   ```

**What to expect**
- Snapshot appears under new name.
- If new name already exists or is invalid, you get a clear error.

## 14. `copy` (duplicate snapshot)

**What this is:** Duplicates snapshot content under a new name.

**Steps**
1. Copy:
   ```bash
   kapture copy baseline baseline-copy
   ```
2. Verify:
   ```bash
   kapture show baseline-copy
   ```

**What to expect**
- New snapshot exists with copied content.
- Snapshot limit rules apply (may prompt if limit reached).

## 15. `remove` (delete snapshot)

**What this is:** Deletes a snapshot after confirmation.

**Steps**
1. Run:
   ```bash
   kapture remove baseline-copy
   ```
2. Confirm prompt (`y`/`n`).

**What to expect**
- On confirm: `Removed snapshot '...'.`
- On cancel: no deletion.
- Snapshot disappears from `kapture list`.

## 16. `reset` (KDE defaults)

**What this is:** Applies default/fallback values for all categories (same adapter flow model as apply).

**Steps**
1. (Recommended) make sure you have a safety snapshot.
2. Run:
   ```bash
   kapture reset
   ```
3. Confirm prompt.

**What to expect**
- Confirmation prompt before doing anything.
- On cancel: `Cancelled.`
- On confirm: apply-like report showing what was reset/fell back/failed.
- Some categories may report fallback/failed depending on environment (especially login screen without proper helper/sudo setup).

**Caution**
- This changes your desktop settings. Test carefully.

## 17. `completions` (shell completion scripts)

**What this is:** Generates shell completion scripts for `kapture`.

**Steps**
1. Print completions:
   ```bash
   kapture completions bash
   kapture completions zsh
   kapture completions fish
   ```
2. (Optional) install for your shell (example paths):
   ```bash
   kapture completions bash > ~/.local/share/bash-completion/completions/kapture
   kapture completions zsh  > "${fpath[1]}/_kapture"
   kapture completions fish > ~/.config/fish/completions/kapture.fish
   ```

**What to expect**
- Command prints a completion script to stdout (no error).
- Invalid shell value returns a clear clap error listing supported shells.

## 18. Login screen helper behavior (manual/advanced)

**What this is:** Verifies the restricted sudo helper path used by login-screen apply.

**Steps (safe checks)**
1. Check helper help:
   ```bash
   cargo run -p kapture-helper -- --help
   ```
2. Try invalid command:
   ```bash
   cargo run -p kapture-helper -- nope
   ```

**What to expect**
- Help/usage shows restricted commands (`login-read`, `login-apply`).
- Unknown command returns a clear error and non-zero exit.

**Real apply (only on test system, with care)**
- `kapture apply` may call `sudo kapture-helper login-apply` for login-screen category.
- If sudo is denied or helper missing, apply report should show login-screen failure but other categories should remain applied.
- Do not test this on a machine you cannot recover.

## 19. Snapshot limit behavior (manual)

**What this is:** Confirms max-snapshot handling.

**Steps**
1. Set a small limit temporarily in `~/.config/kapture/config.json` (for testing), e.g. `"maxSnapshots": 2`.
2. Create snapshots until limit is reached.
3. Try saving one more.

**What to expect**
- When limit is reached, kapture asks whether to delete the oldest unpinned snapshot.
- If all snapshots are pinned, save is refused with a clear message.
- No automatic deletion happens when you cancel/decline.

**Cleanup**
- Restore your preferred `maxSnapshots` value.

## Suggested quick smoke sequence

Use this when you just want confidence after a build:

```bash
kapture doctor
kapture save smoke -d "smoke test"
kapture list
kapture show smoke
kapture check smoke
kapture diff smoke
kapture apply smoke --dry-run
kapture status
kapture completions bash >/dev/null
kapture remove smoke
```

**What to expect**
- All commands complete without crashing.
- `remove` asks for confirmation.
- No desktop settings are changed by this sequence (dry-run only).
