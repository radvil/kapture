# kapture

`kapture` is a CLI tool for saving and restoring KDE Plasma desktop snapshots on Linux.

A snapshot stores setting values/names/paths (not theme/plugin/font/wallpaper files). It is meant for one installation (no export/import). If a category is missing or fails during apply, kapture falls back to KDE defaults where possible and reports the result.

## Status / limitations

- Plasma 6 / Wayland focused (developed against Plasma 6.8 target environment).
- No automatic backup before apply.
- No export/import.
- No tests in this repository (review policy is static/manual verification).
- Login screen settings are not captured/applied.

## Commands

```text
kapture doctor
kapture save <name> [-d "description"]
kapture list
kapture show <name> [--json]
kapture remove <name>
kapture update <name>
kapture apply <name> [--dry-run] [-y|--yes] [--no-overlay] [--skip <id,...>] [--theme dark|light]
kapture diff <name> [other]
kapture status
kapture check <name>
kapture reset [--no-overlay] [--theme dark|light]
kapture pin <name>
kapture unpin <name>
kapture rename <old> <new>
kapture copy <name> <new>
kapture completions <bash|zsh|fish|...>
kapture upgrade [--check]   # update kapture itself to the latest release
kapture show-loader --duration <seconds> [--fade-in-ms <ms>] [--fade-out-ms <ms>] [--theme dark|light]  # debug overlay preview
```

Notes:
- Snapshot names: lowercase letters, digits, `-`, `_`.
- Default snapshot limit: 10 (`maxSnapshots` in config). When full, save/apply-save prompts to delete the oldest unpinned snapshot.
- Overlay fade durations are configurable in config via `fadeInMs`/`fadeOutMs` (both default 400).
- `apply --dry-run` prints planned changes only.
- `apply` can optionally save the current setup first (skipped with `-y/--yes`).
- `apply --no-overlay` / `reset --no-overlay` skips the GUI overlay.
- `apply --skip <id,...>` skips selected categories (e.g. `--skip wallpaper,panel-layout`).
- Overlay theme: `--theme dark|light` or `overlayTheme` in config (`dark` default, `light` = `#f1f1f1`).

## Install

Recommended: the one-line installer (prebuilt static Linux x86_64 binaries, checksum-verified).
The same command works in both bash and fish (fish pipes the script to `bash`):

```bash
curl -fsSL https://raw.githubusercontent.com/radvil/kapture/v1.2.0/install.sh | bash
```

```fish
curl -fsSL https://raw.githubusercontent.com/radvil/kapture/v1.2.0/install.sh | bash
```

The installer:

- checks for Linux on x86_64 and for `curl`, `tar`, and `sha256sum`/`shasum`,
- downloads the pinned `v1.0.0` release tarball and verifies its SHA-256 checksum before installing anything,
- installs `kapture` as a root-owned binary in `/usr/local/bin` (via `sudo`), plus license files in `/usr/local/share/doc/kapture`,
- installs bash and fish shell completions for your user,
- runs `kapture doctor` as a post-install check.

Re-run the same command to upgrade/reinstall. For a newer release, use that version's URL (replace `v1.0.0` in the script URL), or set `KAPTURE_VERSION=<version>`.

Verify the install:

```bash
kapture --version
kapture doctor
```

Run `kapture` as your normal user (not as root).

### Alternative: install from source

Requires a Rust toolchain:

```bash
cargo build --workspace --release --locked
sudo install -o root -g root -m 0755 target/release/kapture /usr/local/bin/kapture
```

## Shell completions

The installer already installs bash and fish completions. To regenerate them manually (or for zsh):

```bash
kapture completions bash > ~/.local/share/bash-completion/completions/kapture
kapture completions fish > ~/.config/fish/completions/kapture.fish
kapture completions zsh  > "${fpath[1]}/_kapture"
```

## Uninstall

Remove the binary and installed docs (adjust if you installed with Cargo instead):

```bash
sudo rm -f /usr/local/bin/kapture
sudo rm -rf /usr/local/share/doc/kapture
cargo uninstall kapture  # only if installed via cargo
```

Remove the completions the installer added (paths may follow `XDG_DATA_HOME`/`XDG_CONFIG_HOME` if set):

```bash
rm -f ~/.local/share/bash-completion/completions/kapture
rm -f ~/.config/fish/completions/kapture.fish
```

Verify it is no longer on `PATH`:

```bash
which kapture
```

Optional: remove Kapture config/data/state:

```bash
rm -rf ~/.config/kapture ~/.local/share/kapture ~/.local/state/kapture
```

## Data locations

- Config: `~/.config/kapture/config.json`
- Snapshots: `~/.local/share/kapture/snapshots/<name>.json`
- State: `~/.local/state/kapture/state.json`

## Safety / manual recovery

Before using apply/layout features on a real system:

```bash
cp -a ~/.config ~/config-backup-$(date +%F)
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
