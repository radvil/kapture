# kapture roadmap

Plasma 6.8 on Nobara, Wayland · Rust · CLI first, TUI later

## Status

- v1 CLI/core/helper milestones (M0-M6) are completed and merged to `main`.
- Apply overlay milestone 1 is completed and merged to `main` (solid overlay + pluggable loader renderer, verified by the developer on KDE/Wayland via `show-loader`/apply).
- Self-update (`kapture upgrade`) is merged to `main`; the next tagged release (v1.1.0) ships it.
- Apply overlay milestone 2 (fades) is completed and merged to `main`.
- Next up: ping-pong loader redesign (active), then overlay polish, then M7.1 TUI.

## Decisions (active)

- A snapshot stores setting values, names and paths. It never copies themes, plugins, wallpapers or fonts.
- Anything missing or failing falls back to the KDE default, and the tool reports it.
- Snapshots belong to one installation. There is no export or import.
- At most 10 snapshots by default, set by `maxSnapshots` in `config.json`.
- No automatic backup before apply, and no tests.
- Keyboard shortcuts and Kvantum are out of scope.
- Apply transition overlay is built in Rust (`smithay-client-toolkit` layer-shell + `tiny-skia` CPU render). No Plasma libraries. Use `wgpu` only if CPU fades stutter.
- Screenshot-backed overlay is dropped for now (fractional-scaling/viewporter limitation); the default renderer is a solid dark background plus a bar/dot loader whose colours derive from the Alacritty palette when available, with a fixed-orange fallback.

## Current Roadmap

- [x] **Apply overlay milestone 1:** solid-color layer-shell overlay on all monitors during `apply`/`reset`, shown before apply work and kept up across a single centralized plasmashell restart; hide on success/failure/timeout; if overlay cannot start, apply without it. Verified by the developer on KDE/Wayland.
- [x] **Self-update (`kapture upgrade`):** check the latest GitHub release (`--check` report-only) or download, checksum-verify, and install both binaries plus refreshed bash/fish completions. Distinct from snapshot `update <name>`; refuses Cargo installs with guidance. Merged; ships in the next tagged release.
- [x] **Apply overlay milestone 2:** FadeIn -> Hold (optional animation) -> FadeOut driven by frame callbacks/elapsed time; start apply after fade-in completes; tune timeout/feel. Merged (`ae1c2b8`); durations configurable via `fadeInMs`/`fadeOutMs`, `show-loader` flags override per run.
- [ ] **Apply overlay polish:** evaluate `wgpu` only if CPU fades stutter; reduce remaining restarts by applying more categories live where safe.
- [ ] **M7.1 — TUI:** ratatui/crossterm list+detail view with save/update/remove/apply and change preview.

## Notes

- v1 command surface and architecture remain as implemented in `main` (see git history and `docs/testing-guide.md`).
- `task/kapture-upgrade` and `task/overlay-fades` ran under the team workflow and merged to `main` (`70051af`, `ae1c2b8`). Next: ping-pong loader redesign.
