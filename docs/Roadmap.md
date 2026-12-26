# kapture roadmap

Plasma 6.8 on Nobara, Wayland · Rust · CLI first

## Status

- v1 CLI/core/helper milestones (M0-M6) completed and merged to `main`.
- Apply overlay milestone 1 + milestone 2 (fades) completed and merged.
- Overlay loader redesign completed (ASCII-sequence ping-pong + frame-stepped variant).
- Self-update (`kapture upgrade`) merged; next tagged release (v1.1.0) ships it.
- Apply controls merged (`--no-overlay`, `--skip <category>`).
- Restart audit completed: only `wallpaper` and `panel-layout` require plasmashell restart; centralized restart kept.
- No active roadmap tasks.

## Decisions (active)

- A snapshot stores setting values, names and paths. It never copies themes, plugins, wallpapers or fonts.
- Anything missing or failing falls back to the KDE default, and the tool reports it.
- Snapshots belong to one installation. There is no export or import.
- At most 10 snapshots by default, set by `maxSnapshots` in `config.json`.
- No automatic backup before apply, and no tests.
- Keyboard shortcuts and Kvantum are out of scope.
- Apply transition overlay is built in Rust (`smithay-client-toolkit` layer-shell + `tiny-skia` CPU render). No Plasma libraries.
- Screenshot-backed overlay is dropped (fractional-scaling/viewporter limitation); default renderer is solid dark background plus bar/dot loader (Alacritty palette when available, fixed-orange fallback).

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
- `task/restart-audit` contains a doc-only audit commit (`03669ef`) if you want to merge it; this roadmap reflects the same outcome.
