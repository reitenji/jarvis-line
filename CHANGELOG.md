# Changelog

## Unreleased

### 1.3.0 preview

- The settings window and quick panel use the original Jarvis Line bow tie artwork. The Windows notification area uses the same icon as the app. A moving waveform identifies active playback.
- Delayed Codex and Claude Code hooks with old timestamps respect Stop and Snooze. A cancelled line no longer suppresses a fresh retry after Stop.
- On Windows the watcher retries short file-sharing conflicts when saving its position and pending work.
- The tray supports timed pauses and a global stop shortcut. Game mode can limit full-screen interruptions to enabled attention alerts.
- Choose separate Piper models for Codex and Claude Code, route playback to a specific device and customize speech by project. Optional duplicate filtering applies within a session.
- The desktop adds light, dark and system themes, live playback animation, explanations for skipped messages and portable settings with review before import.
- Idle tray refresh runs once a minute. Open windows share a status snapshot and Windows reads at most 256 KiB of trace data for recent deliveries.
- Portable Windows and Mac updates detect early process exits during launch and try to restore the previous version.

- Settings now accepts keyboard shortcuts before the first click. Tab brings controls into view and Escape cancels a pending choice. The quick panel keeps Settings and Quit accessible on shorter displays.
- Setup Assistant can prepare Codex or Claude Code instructions. Hook registration stays optional. Connecting Claude Code requires a separate confirmation.
- The quick panel uses the full tray icon position, including overflow icons and taskbars on another monitor. Opening a new Settings window from the tray uses that monitor.
- The Windows updater recognizes the standard MSI installation across path formats and rejects empty portable executables. A launch failure rolls back the staged portable copy or tries to restore the previous Mac bundle.
- Codex hooks preserve subagent identity through playback. Re-enabling speech filters older timestamped records and queued jobs for affected sessions.
- The speech queue keeps replies from different sessions separate even when their message IDs match.
- Windows reads settings and Codex hook files saved with a UTF-8 byte order mark. Migration backups preserve the original file bytes.

## 1.2.0 - 2026-12-12

- The Windows installer, Windows portable ZIP and Apple silicon DMG now ship one Rust desktop built with GPUI. The quick panel, setup flow, settings and diagnostics use the same controls on both systems.
- Claude Code is available by opt-in on Windows, macOS and Linux. Choose **Integrations → Claude Code → Connect** on desktop or use `jarvis-line install claude`. The Codex plugin remains optional and separate.
- Each assistant has its own speech switch, mode and **Include subagents** setting. Both inherit the global mode and keep delegated sessions silent by default. Existing explicit preferences are preserved.
- Desktop updates check stable GitHub releases and verify the package digest. After confirmation, Jarvis opens the MSI wizard, launches a separate portable copy or replaces and reopens the Mac app. Resume listening in the new version.
- The tray menu refreshes while Settings is closed. Settings keep unsaved edits during refresh, warn about conflicting writes and preserve fallback voice choices when changing engines.

## 1.1.0 - 2026-12-12

- The Mac DMG, Windows installer and Windows portable ZIP include the same local Codex plugin marketplace. Both desktop apps can copy an installation command for their own package. On Windows, the plugin forwards session starts and permission requests to the local Jarvis runtime and defers to existing Jarvis hook registrations.
- The Windows Setup Assistant reviews the voice, speech behavior, Codex instructions and optional startup actions before applying them.
- Windows Speech settings now include independent speech enablement, quiet hours, spoken length and completion-chime volume. Advanced settings include the queue size, prefix-free speech and an executable chooser for custom TTS arguments. Codex integrations have their own settings page.
- Windows Voice settings can select a fallback, adjust the system voice or Kokoro, and review, install or remove managed downloads. The worker can try a fallback when synthesis fails before playback.
- Windows now shows release-check results, delivery history, queue recovery and a storage cleanup estimate in Settings. Update and cleanup intervals are configurable.
- Windows can start directly in the notification area with `JarvisLine.exe --tray`.
- The Windows setup, voice and reliability dialogs now leave room for the bottom row of buttons. The progress message clears when you finish reviewing diagnostics or storage.

## 1.0.0 - 2026-12-11

- macOS and Windows now share a release number and download page. The Apple silicon DMG, Windows packages and Linux CLI archives include native runtime 1.0.0.
- Install the Windows desktop app with a per-user x64 MSI, or extract the portable ZIP and run `JarvisLine.exe`.
- Left-click the icon beside the clock to test the voice, check the queue or control listening. Right-click for the Windows shortcut menu. Closing Settings keeps the app in the notification area.
- Set up English Piper on first launch, choose progress or completion announcements, and adjust voice volume and attention alerts in Settings.

## 0.1.2 - 2026-12-10

- On macOS, Piper gives sleeping audio outputs a 750 ms silent lead-in before the first line and after at least four seconds without a completed Piper playback. Lines played closer together start without the added silence.
- The lead-in only affects playback. WAV exports, voice speed, volume, and existing settings are unchanged.

## 0.1.1 - 2026-12-10

- Improve recovery from malformed queue entries and keep notifications tied to the correct session.
- Remove legacy message bodies from retained entries and harden queue previews, custom speech commands, instruction file permissions, and update URLs.
- Publish the Apple silicon DMG and Windows/Linux preview archives from the verified release commit. Retries do not overwrite existing assets.

## 0.1.0 - 2026-12-09

- The macOS app and portable CLIs now run Piper and Kokoro without installing Python.
- The watcher resumes across sessions and restarts without re-queuing delivered lines.
- The release includes an Apple silicon DMG and its SHA-256 checksum. Windows x64 and Linux x64/ARM64 remain preview build targets.
- Replace the installed app in Applications to keep existing voice settings and models. Custom speech commands still need their own dependencies.
