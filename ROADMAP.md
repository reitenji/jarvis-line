# Jarvis Line roadmap

## Shipped in v1.2.0

- One GPUI desktop for Windows and macOS with a shared quick panel, setup flow and settings.
- Separate controls for Codex and opt-in Claude Code, including **Include subagents** for each. Subagent speech starts off. The main session can still announce its own result.
- Desktop update checks with package verification and a confirmation step. [Upgrade guide](apps/desktop/README.md#updates)

## In development

- [Keyboard navigation and compact panels](apps/desktop/README.md#keyboard-controls-in-development-builds) with automated GPUI input and layout tests.
- Optional Claude Code setup with separate consent for account-wide hooks.
- Mixed-DPI tray placement and recovery from a failed update launch.
- Filter delayed messages after unmuting and keep the original subagent label on queued speech.

## Ongoing validation

- Verify real-device playback, including the first line after an idle period, on more audio devices.
- Exercise long sessions with multiple assistants, delegated tasks, restarts and overlapping completions. Check that old messages stay silent after a restart.
- Check keyboard navigation, screen readers and quick-panel placement on displays with different scaling.
- Validate upgrades from older installations with custom speech commands, direct hooks and the optional Codex plugin.

See the [support matrix](docs/SUPPORT-MATRIX.md) for current platform limits and the [changelog](CHANGELOG.md) for previous releases.
