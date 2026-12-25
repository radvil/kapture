# kapture: KDE desktop snapshot tool roadmap

Plasma 6.8 on Nobara, Wayland · Rust · CLI first, TUI later · `kapture` is a working name

## Decisions

- A snapshot stores setting values, names and paths. It never copies themes, plugins, wallpapers or fonts.
- Anything missing or failing falls back to the KDE default, and the tool reports it.
- Snapshots belong to one installation. There is no export or import.
- At most 10 snapshots by default, set by `maxSnapshots` in `config.json`.
- No automatic backup before apply, and no tests.
- Keyboard shortcuts and Kvantum are out of scope.
- Assumed: a standalone repository, not part of lopver.

## One limit to know first

Plasma Login Manager [does not support themes](https://discuss.kde.org/t/customization-of-plasma-login-manager/44957), so its layout cannot be changed or saved. A snapshot can hold the login wallpaper and the appearance settings that **Apply Plasma Settings** copies across, such as colors. The lock screen should be treated the same way: save its wallpaper and options, not a custom layout.

Syncing to the login screen has been [reported to fail on some installs](https://discuss.cachyos.org/t/plasma-login-manager-does-not-mirror-desktop-theme-at-all/32701), so prove it works on your machine in milestone 0.

## Commands

| Command | Behavior |
| --- | --- |
| `list` | All snapshots, with created and updated dates, and a marker on the last applied one |
| `save <name> -d "text"` | Save the current setup. The name must be unique |
| `show <name>` | Title, description, dates and settings by category. `--json` for raw output |
| `remove <name>` | Delete after confirmation |
| `update <name>` | Replace its settings with the current setup, keeping name and creation date |
| `apply <name>` | Ask to save the current setup or skip, then apply. `--dry-run` prints the changes only |
| `doctor` | Check Plasma version, required commands and login manager |

Names use lowercase letters, digits, `-` and `_`.

### Limit behavior

When `save` would exceed the limit, ask whether to delete the oldest unpinned snapshot (by creation date). **No** changes nothing. **Yes** captures the new snapshot first, then removes the oldest, saves the new one and prints a summary of both.

The same rule applies to the save offered during `apply`. If the oldest snapshot is the one being applied, say so and do not delete it: let the person cancel or skip saving.

If the configured limit is lowered below the current count, delete nothing automatically.

### Extra commands

| Command | Behavior |
| --- | --- |
| `reset` | Confirm, offer to save, then apply the KDE default for every category, using the same fallbacks as `apply` |
| `diff <name> [other]` | Show differences from the current setup or another snapshot |
| `status` | Show the last applied snapshot and whether the setup has changed since |
| `check <name>` | List missing themes, widgets, fonts and wallpapers without applying |
| `pin <name>`, `unpin <name>` | Protect a snapshot from the delete-oldest prompt |
| `rename <old> <new>` | Change a name, which must be unique |
| `copy <name> <new>` | Duplicate a snapshot, subject to the limit |

Pinned status is stored in the snapshot file. If every snapshot is pinned at the limit, save nothing and say why. `doctor` also warns when automatic day/night theme switching is on, because it can override an applied snapshot.

## Architecture

Use a Cargo workspace with these crates:

- `crates/core`: schema, storage, snapshot operations and category adapters. It never prints or prompts.
- `crates/cli`: argument parsing, prompts and output.
- `crates/helper`: the small program that runs under `sudo` for the login screen. Install it owned by root so your user cannot replace it.
- `crates/tui` (later): a second front end over the same core.

Core functions return result types and report progress through a callback or channel. Questions such as “delete the oldest?” go through a trait that each front end implements. This is what makes the TUI cheap to add.

Each category is one adapter implementing the same trait:

```rust
trait Adapter {
    fn id(&self) -> &'static str;
    fn capture(&self) -> Result<Value>;
    fn validate(&self, saved: &Value) -> Vec<Issue>;
    fn apply(&self, saved: &Value) -> Result<Outcome>;
    fn fallback(&self) -> Value;
}
```

### Files

- `~/.config/kapture/config.json`: settings
- `~/.local/share/kapture/snapshots/<name>.json`: one file per snapshot, with a `schemaVersion`
- `~/.local/state/kapture/state.json`: last applied snapshot and time

Write to a temporary file and rename it, so an interrupted save cannot corrupt a snapshot. Allow only one `kapture` process to change things at a time.

## Libraries and tools

| Crate | Use |
| --- | --- |
| `clap`, `clap_complete` | Commands, help text and shell completion |
| `cliclack` or `inquire` | Prompts |
| `serde`, `serde_json` | Snapshot and config files |
| `thiserror`, `color-eyre` | Errors in the core, readable reports in the CLI |
| `directories` | Config, data and state paths |
| `tempfile` | Safe write-then-rename saves |
| `comfy-table`, `owo-colors` | Output for `list` and `show` |
| `similar` | Text differences for `diff` |
| `tracing` | A `--verbose` log of every change |
| `zbus` | D-Bus calls to KWin and Plasma |
| `ratatui`, `crossterm` | The TUI |

Add each crate only when a milestone needs it. The standard library can run KDE commands (`std::process::Command`) and lock files.

For development, use `rust-analyzer`, `rustfmt`, `clippy` and `bacon`, which rechecks your code as you save. For exploring KDE, `inotifywait` shows which files a settings change touches, `busctl` browses D-Bus and `kpackagetool6` lists installed widgets and themes.

If you are new to Rust, read the ownership, enums and error handling chapters of *The Rust Programming Language* before milestone 1.

## What each adapter reads

These locations are a starting map. Confirm each one on your machine in milestone 0.

| Category | Source in `~/.config` unless shown | How to apply |
| --- | --- | --- |
| Global theme | `kdeglobals` | `plasma-apply-lookandfeel` |
| Colors and accent | `kdeglobals` | `plasma-apply-colorscheme` |
| Application style | `kdeglobals` | Write key, notify apps |
| Plasma style | `plasmarc` | `plasma-apply-desktoptheme` |
| Window decorations | `kwinrc` | Write keys, reconfigure KWin |
| Icons | `kdeglobals` | `plasma-changeicons` |
| Pointers | `kcminputrc` | `plasma-apply-cursortheme` |
| Splash screen | `ksplashrc` | Write key |
| System sounds | `kdeglobals` | Write key |
| Fonts | `kdeglobals` | Write keys, notify apps |
| Wallpapers | Plasma applets file | `plasma-apply-wallpaperimage` or layout restore |
| Panels, docks, widgets, geometry | `plasma-org.kde.plasma.desktop-appletsrc`, `plasmashellrc` | Stop Plasma shell, write, start it |
| KWin effects | `kwinrc` | Write keys, reconfigure KWin |
| Window rules | `kwinrulesrc` | Write file, reconfigure KWin |
| GTK theming | `gtk-3.0`, `gtk-4.0`, `~/.gtkrc-2.0` | Write theme keys |
| Lock screen | `kscreenlockerrc` | Write keys |
| Login screen | `/etc/plasmalogin.conf`, `/var/lib/plasmalogin/.config` | Write with `sudo` |

Use `kreadconfig6` and `kwriteconfig6` where possible. Capture the effective value, including defaults supplied by the global theme in `~/.config/kdedefaults`.

Docks built from Plasma panels are covered by the panel adapter. A separate dock application would need its own adapter.

## Apply and fallback rules

1. Load and validate the whole snapshot before changing anything.
2. Show what is missing and which defaults will replace it.
3. Apply the global theme first, because it overwrites other settings.
4. Apply the individual appearance settings, then KWin, then the panel and widget layout.
5. Apply the login screen last, so a refused `sudo` leaves the rest complete.
6. Read each value back. On failure, apply that category’s default and continue.
7. End with a summary: applied, fell back, failed. Record the snapshot as last applied, noting a partial result.

A missing widget is skipped, and the rest of its panel is still restored. If a whole layout cannot load, use the default Plasma panel. Read-back catches rejected values, but not a theme that loads and looks broken.

Run the tool as your normal user. Elevate only the login screen step, allow only known keys and paths there, and never pass snapshot text to a shell.

## Things to do before Getting Started

- [x] Back up your settings with `cp -a ~/.config ~/config-backup-$(date +%F)`.
- [x] Back up the login screen files with `sudo cp -a /var/lib/plasmalogin ~/plasmalogin-backup`. Copy `/etc/plasmalogin.conf` too, if it exists.
- [x] Install Rust with `rustup`, then check that `clippy` and `rustfmt` are included.
- [x] Create the Git repository before writing any code.
- [x] Note the recovery command for missing panels: `systemctl --user start plasma-plasmashell.service`. Keep a terminal open while experimenting.
- [x] Stop the Plasma shell before editing panel or widget files, or it can overwrite your changes.
- [ ] Try a first experiment: change the icon theme, find the changed key with `git diff --no-index` against your backup, then change it back from the terminal.

## Milestones

### 0. Prove the risky parts

- Change one panel by hand, find which files changed, and restore them.
- Restart the Plasma shell from a script.
- Change the login wallpaper and sync appearance with `sudo`.
- Record the default value for every category.

Done when a panel layout and the login screen can both be restored by hand.

### 1. Skeleton

- Set up the Cargo workspace with rustfmt and Clippy.
- Add the config and snapshot schemas, storage and `doctor`.

Done when `doctor` reports your environment correctly.

### 2. Save and manage

- Add capture for simple appearance settings.
- Add `save`, `list`, `show`, `update`, `remove` the limit prompt, pinning, rename and copy.

Done when every command except `apply` works.

### 3. Apply appearance

- Add `--dry-run`, validation, fallbacks and the summary.
- Add the save-or-skip prompt, reset, diff, check and status.

Done when you can switch between two different looks and back.

### 4. Layout and window behavior

- Add wallpapers, panels, docks, widgets, effects and window rules.
- Handle a different or disconnected monitor by falling back to the primary one.

Done when widget positions and sizes survive a change, apply and re-login.

### 5. Lock and login screens

- Add both adapters and the restricted `sudo` step.

Done when both restore after a reboot, and refusing `sudo` causes no damage.

### 6. Finish version 1

- Capture all categories in `update`, improve error messages, add shell completion and a README with manual recovery steps.
- Walk through every command on your machine.

### 7. TUI

- Snapshot list with a detail pane.
- Actions for save, update, remove and apply, with a change preview.

## Working without tests or backups

Save a snapshot of your good setup before developing `apply`, and keep a plain copy of `~/.config` outside the tool until milestone 6. Use a spare user account or a virtual machine for layout and login screen work.
