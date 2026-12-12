# Jarvis Line roadmap

## Shipped in v1.2.0

- One GPUI desktop for Windows and macOS with a shared quick panel, setup flow and settings.
- Separate controls for Codex and opt-in Claude Code, including **Include subagents** for each. Subagent speech starts off. The main session can still announce its own result.
- Desktop update checks with package verification and a confirmation step. [Upgrade guide](apps/desktop/README.md#updates)

## In development for v1.3.0

- Full-screen focus, repeat filtering, per-project mode and volume, timed pauses and a global stop shortcut.
- Per-assistant Piper models, application audio output, live playback animation and reasons for spoken or skipped lines.
- System, light and dark themes plus portable settings import and export. [Preview controls](apps/desktop/README.md#version-130-preview)
- Reduce background checks when the desktop is closed and limit the size of recent diagnostic reads.

- [Keyboard navigation and compact panels](apps/desktop/README.md#keyboard-controls-in-development-builds) with automated GPUI input and layout tests.
- Optional Claude Code setup with separate consent for account-wide hooks.
- Mixed-DPI tray placement and recovery from a failed update launch.
- Filter delayed messages after unmuting and keep the original subagent label on queued speech.
- Keep overlapping replies from separate sessions when message IDs collide. Queue tests cover 24 turns across four Codex and Claude Code sessions.
- Read older Windows profiles with a UTF-8 byte order mark. Temporary profile tests verify custom voice commands, mute, direct hooks, plugin behavior and migration backups.

## Ongoing validation

- Verify real-device playback, including the first line after an idle period, on more audio devices.
- Exercise long-running local sessions with repeated restarts and delegated tasks on both desktop platforms.
- Check keyboard navigation, screen readers and quick-panel placement on displays with different scaling.
- Validate complete MSI, portable and DMG upgrades on disposable accounts with custom speech commands, direct hooks and the optional Codex plugin.

See the [support matrix](docs/SUPPORT-MATRIX.md) for current platform limits and the [changelog](CHANGELOG.md) for previous releases.
