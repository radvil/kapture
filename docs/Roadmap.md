# kapture roadmap

Plasma 6.8 on Nobara, Wayland · Rust · CLI first

## Status

- v1.1.1 released (`66b8766` / `v1.1.1`).
- Core CLI/apply/overlay milestones completed and merged to `main`.
- No active roadmap tasks.

## Decisions (active)

- A snapshot stores setting values, names and paths. It never copies themes, plugins, wallpapers or fonts.
- Anything missing or failing falls back to the KDE default, and the tool reports it.
- Snapshots belong to one installation. There is no export or import.
- At most 10 snapshots by default, set by `maxSnapshots` in `config.json`.
- No automatic backup before apply, and no tests.
- Keyboard shortcuts and Kvantum are out of scope.
- Apply transition overlay is built in Rust (`smithay-client-toolkit` layer-shell + `tiny-skia` CPU render). No Plasma libraries.
- Screenshot-backed overlay is dropped (fractional-scaling/viewporter limitation); default renderer is solid dark background plus bar/dot loader (Alacritty palette when available, fixed-orange fallback). Overlay theme configurable (`overlayTheme` / `--theme`: `dark` default, `light` = `#f1f1f1`).

## Completed

- [x] **M0-M6:** v1 CLI/core/helper foundation.
- [x] **Apply overlay milestone 1:** solid layer-shell overlay during apply/reset, covers plasmashell restart.
- [x] **Apply overlay milestone 2:** FadeIn -> Hold -> FadeOut; configurable `fadeInMs`/`fadeOutMs`.
- [x] **Overlay loader redesign:** ping-pong conveyor loader matching developer sequence + frame-stepped variant.
- [x] **Self-update (`kapture upgrade`):** check/download/verify/install release binaries and refresh completions.
- [x] **Apply controls:** `--no-overlay` for apply/reset; `--skip <id,...>` for apply with skip-aware restart decision and summary reporting.
- [x] **Restart audit:** only `wallpaper` and `panel-layout` need plasmashell restart (appletsrc/plasmashellrc runtime-owned); no safe full-layout live reload path.
- [x] **P1-P4 polish (v1.1.1):** loader freeze-on-show fix; `apply -y/--yes`; loader visual/behavior polish (black bg, half size, 45ms/step, left-empty pause); light overlay theme.

## Notes

- v1 command surface and architecture remain as implemented in `main` (see git history and `docs/testing-guide.md`).
