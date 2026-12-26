# kapture roadmap

Plasma 6.8 on Nobara, Wayland · Rust · CLI first, TUI later

## Status

- v1 CLI/core/helper milestones (M0-M6) are completed and merged to `main`.
- Current focus: smooth snapshot apply transitions (no black blink during plasmashell restart) and post-v1 polish.

## Decisions (active)

- A snapshot stores setting values, names and paths. It never copies themes, plugins, wallpapers or fonts.
- Anything missing or failing falls back to the KDE default, and the tool reports it.
- Snapshots belong to one installation. There is no export or import.
- At most 10 snapshots by default, set by `maxSnapshots` in `config.json`.
- No automatic backup before apply, and no tests.
- Keyboard shortcuts and Kvantum are out of scope.
- Apply transition overlay is built in Rust (`smithay-client-toolkit` layer-shell + `tiny-skia` CPU render). No Plasma libraries. Use `wgpu` only if CPU fades stutter.

## Current Roadmap

- [ ] **Apply overlay milestone 1 (active):** solid-color layer-shell overlay on all monitors during `apply`/`reset`, shown before apply work and kept up across a single centralized plasmashell restart; hide on success/failure/timeout; if overlay cannot start, apply without it. Manual KDE/Wayland verification gate before adding fades/animation.
- [ ] **Apply overlay milestone 2:** FadeIn -> Hold (optional animation) -> FadeOut driven by frame callbacks/elapsed time; start apply after fade-in completes; tune timeout/feel (after milestone 1 verified).
- [ ] **Apply overlay polish:** evaluate `wgpu` only if CPU fades stutter; reduce remaining restarts by applying more categories live where safe.
- [ ] **M7.1 — TUI:** ratatui/crossterm list+detail view with save/update/remove/apply and change preview.

## Notes

- v1 command surface and architecture remain as implemented in `main` (see git history and `docs/testing-guide.md`).
- Milestone 1 is a stop-and-discuss gate if the overlay cannot stay up across plasmashell restart.
