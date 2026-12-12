# Jarvis Line roadmap

## Shipped in v1.3.0

- [Speech and playback](apps/desktop/README.md#speech-and-playback) now includes full-screen game mode, repeat filtering, per-project mode and volume, timed pauses and a global stop shortcut.
- Choose per-assistant Piper models and a playback device. Follow the waveform during playback and review why Jarvis spoke or skipped a line.
- Choose System, Light or Dark appearance and [transfer preferences](apps/desktop/README.md#portable-settings) between installations.
- [Keyboard controls](apps/desktop/README.md#keyboard-controls), compact panels and improved tray placement on displays with different scaling. Automated GPUI tests cover input and layout.
- Connect Claude Code during setup with separate consent for account-wide hooks.
- The manager checks less often with Settings closed and limits how much diagnostic data it reads. The portable Windows and Mac updaters attempt recovery if a replacement fails to start.
- The queue filters delayed messages after unmuting, preserves subagent labels and keeps overlapping replies from separate sessions when message IDs collide. Queue tests cover 24 turns across four Codex and Claude Code sessions.
- Windows reads older profiles with a UTF-8 byte order mark. Temporary profile tests cover custom voice commands, mute, direct hooks, plugin behavior and migration backups.

## Shipped in v1.2.0

- One GPUI desktop for Windows and macOS with a shared quick panel, setup flow and settings.
- Separate controls for Codex and opt-in Claude Code, including **Include subagents** for each. Subagent speech starts off. The main session can still announce its own result.
- Desktop update checks with package verification and a confirmation step. [Upgrade guide](apps/desktop/README.md#updates)

## Ongoing validation

- Verify real-device playback, including the first line after an idle period, on more audio devices.
- Exercise long-running local sessions with repeated restarts and delegated tasks on both desktop platforms.
- Check keyboard navigation, screen readers and quick-panel placement on displays with different scaling.
- Validate complete MSI, portable and DMG upgrades on disposable accounts with custom speech commands, direct hooks and the optional Codex plugin.

See the [support matrix](docs/SUPPORT-MATRIX.md) for current platform limits and the [changelog](CHANGELOG.md) for previous releases.
