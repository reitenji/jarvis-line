# Changelog

## 1.5.0 for macOS — 2026-12-31

- Mac releases now have their own update channel. To upgrade from v1.4.0 or earlier, [download the DMG](https://github.com/reitenji/jarvis-line/releases/download/macos-v1.5.0/JarvisLine-macOS.dmg) and replace the app after quitting. Windows and Linux remain on v1.4.0.
- In **Settings → Sound**, optionally lower other apps during speech. Ducking requires macOS 14.2 or later, a compatible stereo output and system audio access. It remembers your choice on this Mac.
- Set volume and voice boost per assistant. Choose how to handle questions and permission requests, preview chimes and review recent deliveries in Activity.

- Set up an assistant with three choices. Pick a language and voice, test a local sample and review the proposed connection, instructions and startup before saving.
- Choose progress, final summaries, permissions and questions separately per assistant. Include subagents independently. Codex question alerts support asynchronous prompts and cancel queued audio on an answer.

- Speech now requires an explicit, visible assistant summary. The old `speak_without_prefix` setting is ignored. Permission and input alerts remain separate.
- Check voice language, existing global instruction rules, Codex hook approval and recent playback. Resuming a session skips unchanged automatic instructions.
- Choose speaker announcements per assistant. Hear session numbers, recognized subagent roles and an optional project name. Cancelled updates never change the last speaker.

- Opt into **Automatic** instructions for Codex and Claude Code. The SessionStart hook shares the selected speech profile’s language, style and directions without editing instruction files. First setup proposes Automatic. Existing installations keep their preference.
- **Assistants** has a tab per assistant. Save and copy language profiles, test a voice, review the instruction block and set volume and subagent speech independently.
- Assign downloaded or linked models from **Voice Library**. Long voice names scroll on hover and selectors keep the page visible. Sidebar shortcuts now run from 1 to 6.
- On macOS, connect Antigravity with `jarvis-line install antigravity`. Jarvis speaks final replies and, in the commentary mode, progress updates. The Mac app adds an Antigravity section under Assistants. Windows does not include this integration yet.
- On macOS, `message_template` accepts `{assistant}` and `{project}` so that a spoken line can name the assistant and the working folder.

## 1.4.0 - 2026-12-14

- Manage Piper and Kokoro models in Voice Library. Preview voices, link local files, save model-specific settings and remove unused downloads.
- Keep only the active local model ready while listening. Turn off **Keep model loaded** to release it after synthesis.
- Preserve the previous listening state across supported in-app updates and apply the saved Dock preference at launch.
- Show the installed version and available update together, with a direct link to the latest stable release.

## 1.3.2 - 2026-12-14

- Hand off pending speech after the current line when a worker exceeds its memory threshold, even with a continuously busy queue.
- Keep a bounded, 90-second record of hashed message identifiers across restarts so a late duplicate cannot displace newer speech.
- Reduce small disk writes and skip unnecessary settings reads while processing tool output on macOS and Linux.
- Add forced-restart tests and a scheduled macOS memory check with 500 silent Piper renders.

## 1.3.1 - 2026-12-13

- Restore missing text in Settings and the menu bar panel on macOS. A new Mac test verifies that the system font draws visible pixels.
- Refresh Mac desktop settings and listener status in a single runtime call, checking each voice only once per refresh.
- Skip unnecessary directory scans between scheduled cleanups on Mac. Manual cleanup is unchanged.

## 1.3.0 - 2026-12-12

### Speech and focus

- Pause all speech for 15, 30 or 60 minutes from the tray or menu bar. Stop current and pending speech with **Ctrl + Alt + J** on Windows or **Command + Option + J** on Mac.
- Let only enabled attention alerts through during full-screen games and presentations. Set speech mode and volume by project folder, or filter repeated lines in a session.
- Choose a playback device for Jarvis and separate local Piper models for Codex and Claude Code. Jarvis skips speech if the selected device disconnects.
- Review recent deliveries in **Reliability** to see which assistant and rule triggered or suppressed a line.

### Desktop

- Choose light, dark or system appearance. Settings and the quick panel display the original Jarvis Line icon. A moving waveform shows when audio is playing.
- Import and export portable preferences from **Advanced**. Review changes before applying. Commands, devices, local paths and hook registrations stay on the original machine.
- Use the keyboard from the first screen. Tab reveals focused controls and Escape cancels a choice. The compact panel fits short displays and follows the tray icon across monitors.
- Prepare Codex or Claude Code instructions in Setup Assistant. Connecting Claude Code still requires separate confirmation.

### Reliability

- Preserve subagent identity, keep simultaneous sessions separate and ignore timestamped hooks from before a stop or pause. Cancelled lines no longer suppress a fresh retry after Stop.
- Retry short Windows file conflicts when saving settings, the queue or the watcher position. Read older UTF-8 settings and hook files with a byte order mark while preserving the original backup.
- Check for early launch failures during portable Windows and Mac updates and attempt rollback. Windows recognizes the standard MSI location across path formats.
- Share status between open windows, check once a minute when the tray is idle and limit Windows recent-delivery reads to 256 KiB.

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
