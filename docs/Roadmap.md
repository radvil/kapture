# kapture roadmap

Plasma 6.8 on Nobara, Wayland · Rust · CLI first

## Status

- v1.1.0 released (`30ca63d` / `v1.1.0`).
- Core CLI/apply/overlay milestones completed and merged to `main`.
- No active implementation task; backlog prioritized below.

## Decisions (active)

- A snapshot stores setting values, names and paths. It never copies themes, plugins, wallpapers or fonts.
- Anything missing or failing falls back to the KDE default, and the tool reports it.
- Snapshots belong to one installation. There is no export or import.
- At most 10 snapshots by default, set by `maxSnapshots` in `config.json`.
- No automatic backup before apply, and no tests.
- Keyboard shortcuts and Kvantum are out of scope.
- Apply transition overlay is built in Rust (`smithay-client-toolkit` layer-shell + `tiny-skia` CPU render). No Plasma libraries.
- Screenshot-backed overlay is dropped (fractional-scaling/viewporter limitation); default renderer is solid dark background plus bar/dot loader (Alacritty palette when available, fixed-orange fallback).

## Backlog (priority order)

- [ ] **P1 — Fix loader freeze on show:** investigate/fix overlay loader appearing stuck for a couple seconds during show, then continuing (show/fade-in/first-frame timing).
- [ ] **P2 — `apply -y`:** add `kapture apply <name> -y/--yes` to skip interactive prompts and default to yes.
- [ ] **P3 — Loader visual/behavior polish:** set overlay background to `#181818`; halve loader indicator size; halve loader animation speed; add left-end pause before traveling back right (pause = right-travel time + left-travel time).
- [ ] **P4 — Light mode overlay:** add light-mode loading overlay variant (background `#f1f1f1`) with config/selection mechanism.

## Completed

- [x] **M0-M6:** v1 CLI/core/helper foundation.
- [x] **Apply overlay milestone 1:** solid layer-shell overlay during apply/reset, covers plasmashell restart.
- [x] **Apply overlay milestone 2:** FadeIn -> Hold -> FadeOut; configurable `fadeInMs`/`fadeOutMs`.
- [x] **Overlay loader redesign:** ping-pong conveyor loader matching developer sequence + frame-stepped variant.
- [x] **Self-update (`kapture upgrade`):** check/download/verify/install release binaries and refresh completions.
- [x] **Apply controls:** `--no-overlay` for apply/reset; `--skip <id,...>` for apply with skip-aware restart decision and summary reporting.
- [x] **Restart audit:** only `wallpaper` and `panel-layout` need plasmashell restart (appletsrc/plasmashellrc runtime-owned); no safe full-layout live reload path.

## Notes

- v1 command surface and architecture remain as implemented in `main` (see git history and `docs/testing-guide.md`).
- P3 "halve speed" interpreted as slower animation (double step duration) unless clarified otherwise.
