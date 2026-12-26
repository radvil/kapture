# kapture

`kapture` is a CLI tool for saving and restoring KDE Plasma desktop snapshots on Linux.

A snapshot stores setting values/names/paths (not theme/plugin/font/wallpaper files). It is meant for one installation (no export/import). If a category is missing or fails during apply, kapture falls back to KDE defaults where possible and reports the result.

## Status / limitations

- Plasma 6 / Wayland focused (developed against Plasma 6.8 target environment).
- No automatic backup before apply.
- No export/import.
- No tests in this repository (review policy is static/manual verification).
- Login screen: Plasma Login Manager does not support themes. kapture only captures/applies allowlisted login config values (wallpaper/appearance-related settings) via a restricted helper.
- Login-screen capture/apply may be incomplete without root access/helper setup; sudo may be refused and other categories still apply.

## Commands

```text
kapture doctor
kapture save <name> [-d "description"]
kapture list
kapture show <name> [--json]
kapture remove <name>
kapture update <name>
kapture apply <name> [--dry-run]
kapture diff <name> [other]
kapture status
kapture check <name>
kapture reset
kapture pin <name>
kapture unpin <name>
kapture rename <old> <new>
kapture copy <name> <new>
kapture completions <bash|zsh|fish|...>
```

Notes:
- Snapshot names: lowercase letters, digits, `-`, `_`.
- Default snapshot limit: 10 (`maxSnapshots` in config). When full, save/apply-save prompts to delete the oldest unpinned snapshot.
- `apply --dry-run` prints planned changes only.
- `apply` can optionally save the current setup first.

## Build / install

```bash
cargo build --workspace --release
```

Binaries:
- `target/release/kapture` (CLI)
- `target/release/kapture-helper` (restricted login helper)

Install the CLI locally:

```bash
cargo install --path crates/cli
```

For login-screen apply, install `kapture-helper` to a root-owned location on `PATH` (for example `/usr/local/bin`) so `sudo kapture-helper ...` resolves to a trusted binary.

## Shell completions

Generate a script and source/install it for your shell:

```bash
kapture completions bash > ~/.local/share/bash-completion/completions/kapture
kapture completions zsh  > "${fpath[1]}/_kapture"
kapture completions fish > ~/.config/fish/completions/kapture.fish
```

## Login helper (sudo)

Login screen apply uses a restricted helper:

```bash
sudo kapture-helper login-apply
```

The helper accepts only allowlisted login config paths and JSON payload fields (`etc`, `var`). The normal `kapture apply` flow invokes it through `sudo` for the login-screen category only. If sudo/helper fails, kapture reports the failure and does not roll back other categories.

For real use, install `kapture-helper` in a root-owned location (do not leave a user-writable helper on `PATH` for privileged use).

## Data locations

- Config: `~/.config/kapture/config.json`
- Snapshots: `~/.local/share/kapture/snapshots/<name>.json`
- State: `~/.local/state/kapture/state.json`

## Safety / manual recovery

Before using apply/layout/login features on a real system:

```bash
cp -a ~/.config ~/config-backup-$(date +%F)
sudo cp -a /var/lib/plasmalogin ~/plasmalogin-backup
[ -f /etc/plasmalogin.conf ] && sudo cp -a /etc/plasmalogin.conf ~/plasmalogin.conf.backup
```

If panels/widgets break, restart Plasma shell:

```bash
systemctl --user start plasma-plasmashell.service
```

Keep a terminal open while experimenting. Stop Plasma shell before manually editing panel/widget layout files.

## Development

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo build --workspace
```
