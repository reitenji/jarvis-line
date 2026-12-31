# Jarvis Line roadmap

## Merged into main, awaiting release

- [Antigravity](docs/ANTIGRAVITY.md) can announce progress and completions on macOS and Linux. The current setup still uses assistant instructions.
- On macOS and Linux, [message templates](docs/CONFIGURATION.md#message-template) support assistant and working folder names.

## In the development build

### 1. Bring Voice and Speech together

Each [assistant tab](apps/desktop/README.md#assistant-profiles) remembers the selected voice, style and instructions for each language. Set volume, progress, final summaries and subagent speech per assistant. Codex and Claude Code also have separate permission and question switches. Copying a profile preserves the destination’s delivery settings.

The app flags unavailable voices, known language mismatches and possible conflicts in standard global instruction files. A voice with unknown language metadata can be tested before use. Project-specific instructions still need manual review.

### 2. Set the speaking style without editing instruction files

[Automatic instructions](apps/desktop/README.md#instruction-mode) send the selected language, style and extra directions to Codex or Claude Code at SessionStart. First setup asks for the assistant, language and voice. Review the proposed connection, Automatic instructions and startup before applying. Existing installations keep their preferences. The desktop distinguishes registration, Codex hook approval, listener state and recent playback. An unchanged profile is skipped on resume. Changed instructions can coexist with earlier context, so use a new chat for a clean switch.

**Spoken replies require a visible one-sentence summary.** The assistant writes it alongside the answer. A missing line leaves the reply silent. Permission and input alerts have their own controls.

The watcher still handles progress and completions. Claude Code also has a Stop hook. The optional Codex [Stop adapter](docs/COMMANDS.md#notify) can share the same queue. Tests with the real Codex CLI and a local response fixture cover new and resumed sessions, duplicate delivery and unmarked replies. Live model compliance and a live Claude Code session still need verification.

### 3. Announce who is speaking

Choose **Off**, **On speaker change** or **Every update** for each assistant. [Speaker announcements](apps/desktop/README.md#speaker-announcements) identify sessions with short local numbers and use known subagent roles. The working folder name is optional. Only successful playback changes the last speaker. A cancelled update leaves the previous speaker active.

The Windows runtime shares the label and template logic. Tests cover two sessions in one project, switching back after a cancellation and the Windows worker protocol. A physical Windows playback check remains open.

## Proposed direction

### 4. Save and assign personas

Save a name, speaking style, TTS engine, model, voice and supported delivery settings in each persona. Choose a default and assign alternatives to individual assistants or agents. Let users pair a film character's manner of speaking with a licensed or user-authorized voice and preview it before switching.

### 5. Keep the character across languages

Preserve the persona's vocabulary, formality and humor when the spoken language changes. Prefer the same voice when it supports the language. Otherwise, offer a compatible voice for that language and remember the user's choice. If none is available, show what is missing before playback.

For example, a formal, understated persona might say “All checks passed, sir. No surprises today.” in English and “Tüm kontroller geçti efendim. Bugün sürpriz yok.” in Turkish, even with different voices.

## Shipped in v1.4.0

- Preview, manage and switch Piper and Kokoro models in the Voice Library. Keep only the active local model ready while listening. [Release notes](CHANGELOG.md#140---2026-12-14)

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
