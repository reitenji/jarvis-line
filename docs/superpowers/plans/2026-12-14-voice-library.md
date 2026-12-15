# Manage voices without replacing the current voice

## Purpose / Big Picture

Open Voice, then Voice Library. Compare installed and linked models, try one before activation, adjust its profile and download verified packages. Browsing must not load inference sessions. Linked files stay in place.

## Progress

- [x] 2026-12-14: traced current inventory and configuration ownership.
- [x] 2026-12-14: Native catalog, profiles, preview and selected-model warm-up.
- [x] 2026-12-14: Installation controls and desktop interaction.
- [x] 2026-12-14: Local verification and handoff. 164 native and 70 desktop tests passed; separately ran the opt-in real model test. Both Clippy runs passed.

## Surprises & Discoveries

The installer reports ownership by engine, not which model is selected. A ready external model can coexist with a managed download.

## Decision Log

2026-12-14: Use the approved curated catalog and local import design. Keep existing settings untouched until explicit apply. Keep only the active voice warm while listening, respecting the memory cap. A preview is a short-lived runtime process.

## Context and Orientation

The Rust desktop in apps/desktop/src/runtime.rs calls the native CLI, the process that owns settings. native/src/model_pins.rs defines the trusted pairs of files. A profile associates a pair with language and playback settings, not another copy of model weights.

## Plan of Work

Add native/src/library.rs for inventory, validation, preview and profile changes. Keep installation and removal in native/src/voice_setup and native/src/windows/management/models.rs. Add library controls under apps/desktop/src/ui and use the existing action dispatch and file picker.

## Concrete Steps

From the repository root run cargo test --locked --manifest-path native/Cargo.toml and cargo test --locked --manifest-path apps/desktop/Cargo.toml --features visual-tests,gpui_platform/runtime_shaders --bin JarvisLine. Build with the same desktop flags and run JarvisLine --render-fixtures NEW_DIRECTORY to inspect sample windows.

## Validation and Acceptance

Exercise a disposable profile. Import must reject incomplete pairs; switching must preserve profiles. Verify no writes from previews, no deletion of external files, and no automatic change of the selected voice on download.

## Idempotence and Recovery

Use the existing staged, verified installation paths. Retry failed transfers; do not delete arbitrary folders. Remove only temporary test outputs.

## Interfaces and Dependencies

Use serde_json for bounded requests through standard input, the bundled inference library for compatibility and playback, and existing GPUI controls for interactions.

## Outcomes & Retrospective

macOS: checked real Piper and Kokoro renders, separate profiles, protected removal, transfer cancellation and idle residency in a disposable home. Downloads reused verified local assets. Desktop rendering used sample data. Live Windows and Linux checks remain outstanding.
