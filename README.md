<p align="center"><img src="apps/macos/JarvisLine/Resources/AppIcon.png" width="96" height="96" alt="Jarvis Line app icon"></p>

# Jarvis Line

**Hear when Codex or Claude Code finishes a task or needs your input.** Jarvis Line reads a short update through your chosen speakers or headset. Give each assistant a different voice and hear simultaneous replies one at a time.

> “The build passed. I’m ready to publish when you approve.”

**[Download for Windows x64](https://github.com/reitenji/jarvis-line/releases/download/v1.4.0/JarvisLine-Windows-x64-Setup.msi)** · [Portable ZIP](https://github.com/reitenji/jarvis-line/releases/download/v1.4.0/JarvisLine-windows-x86_64.zip) · **[Download for Mac](https://github.com/reitenji/jarvis-line/releases/download/v1.4.0/JarvisLine-macOS.dmg)** · [Linux CLI](#downloads-and-guides)

<p align="center"><img src="docs/desktop-settings.png" width="824" alt="Jarvis Line 1.3.0 on Windows with English Piper, completion alerts and listening controls"></p>

## Choose what you hear

- **Choose a speech mode per assistant.** Hear only final replies from Codex while following Claude Code’s progress, or the other way around. Both keep subagent updates silent by default.
- **Hear questions when you step away.** Turn on attention alerts for permission requests and questions. Review the request in your assistant and answer it there.
- **Keep speech local.** Use an installed system voice immediately, or download English Piper or Kokoro after reviewing the model license. These voices work offline without a Jarvis account or API key.
- **Keep the window closed.** Click the Jarvis Line icon beside the Windows clock or the waveform in the Mac menu bar to see the queue, test the voice or stop listening. Right-click for the native shortcut menu.

## Stay focused

In a full-screen game or presentation, **Game mode** lets only enabled attention alerts through. For a quiet break, pause speech for 15, 30 or 60 minutes. When the pause ends, Jarvis skips the messages that arrived while you were away.

| Stop speech immediately | Shortcut |
| --- | --- |
| Windows | <kbd>Ctrl</kbd> + <kbd>Alt</kbd> + <kbd>J</kbd> |
| Mac | <kbd>⌘</kbd> + <kbd>Option</kbd> + <kbd>J</kbd> |

The shortcut stops the current line and pending speech. Jarvis keeps listening for new updates.

<p align="center"><img src="docs/desktop-voice-light.png" width="65%" alt="Choose a playback device and local Piper voices for Codex and Claude Code in the light theme"> <img src="docs/windows-quick-panel.png" width="31%" alt="Windows quick panel with voice, queue and timed pause controls"></p>

**Make a busy project quieter.** Choose its folder in **Speech → Projects**, lower the volume or limit updates to completions. Filter repeated lines within a session. Open **Reliability** to see which rule let a line through or kept it silent. [Explore speech and playback controls](apps/desktop/README.md#speech-and-playback).

*Screenshots show the Windows app with sample settings. The same controls are available on Mac.*

## Hear your first update

1. **Install the app.** Run the Windows installer or extract the entire portable ZIP and open `JarvisLine.exe`. On Apple silicon, drag Jarvis Line from the DMG into Applications and open it there.
2. **Choose a voice.** In **Setup Assistant**, select a voice and **Start listening after setup**. Review your choices and select **Apply setup**. You can play a sample from **General → Test voice**.
3. **Connect an assistant.** Open **Integrations** and follow the row below for each assistant you use. Claude Code starts disabled.
4. **Start a new local session.** Ask the assistant to run a test. When its reply includes `Jarvis line: The tests passed.`, you’ll hear “The tests passed.”

| Assistant | Connection | Where to paste **Copy instructions** |
| --- | --- | --- |
| [Codex](docs/INSTRUCTIONS.md) | Select **Connect** and review both Jarvis commands in Codex under `/hooks`. If you use the [optional Codex plugin](docs/CODEX-PLUGIN.md), keep a single handler for each event. | Your project’s `AGENTS.md` or `~/.codex/AGENTS.md` |
| [Claude Code](docs/CLAUDE-CODE.md) | Select **Connect** and confirm that you want to register the Claude hooks and enable speech. | Your project’s `CLAUDE.md` or `~/.claude/CLAUDE.md` |
| [Antigravity](docs/ANTIGRAVITY.md) | On a Mac, select **Connect**. On Linux, run `jarvis-line install antigravity`. Windows does not include this connection yet. | Your project’s `AGENTS.md` |

To hear a delegated task finish, turn on **Include subagents** for that assistant and select **Apply**. Global mute and quiet hours still apply to both assistants.

## Downloads and guides

**[Jarvis Line v1.4.0](https://github.com/reitenji/jarvis-line/releases/tag/v1.4.0)** uses Rust and [GPUI](https://gpui.rs/) on both Windows and Mac. The interface is in English. Set the spoken language separately in **Speech** and choose a matching voice.

| Platform | Download | Guide |
| --- | --- | --- |
| Windows x64 | [Installer](https://github.com/reitenji/jarvis-line/releases/download/v1.4.0/JarvisLine-Windows-x64-Setup.msi) · [Portable ZIP](https://github.com/reitenji/jarvis-line/releases/download/v1.4.0/JarvisLine-windows-x86_64.zip) | [Install and use the tray](apps/windows/README.md) |
| macOS on Apple silicon | [DMG](https://github.com/reitenji/jarvis-line/releases/download/v1.4.0/JarvisLine-macOS.dmg) | [Install, signing and upgrades](apps/macos/JarvisLine/README.md) |
| Linux CLI preview | [x64](https://github.com/reitenji/jarvis-line/releases/download/v1.4.0/JarvisLine-linux-x86_64.tar.gz) · [ARM64](https://github.com/reitenji/jarvis-line/releases/download/v1.4.0/JarvisLine-linux-aarch64.tar.gz) | [Commands](docs/COMMANDS.md) · [Platform support](docs/SUPPORT-MATRIX.md#platforms) |

[SHA-256 checksums](https://github.com/reitenji/jarvis-line/releases/download/v1.4.0/SHA256SUMS) · [Release notes](CHANGELOG.md) · [Shared desktop guide](apps/desktop/README.md)

## Upgrading

**Installed 1.2.0 with Windows Setup?** Quit Jarvis Line from the tray and run the [1.4.0 installer](https://github.com/reitenji/jarvis-line/releases/download/v1.4.0/JarvisLine-Windows-x64-Setup.msi). The 1.2.0 updater can mistake that installation for a portable copy. Version 1.3.0 fixes detection for future updates.

For Mac and Windows portable starting with 1.2.0, and for installed Windows copies starting with 1.3.0, open **Updates → Check now**. If a newer stable version is available, choose **Install update…** and confirm. Jarvis verifies the package against GitHub’s SHA-256 digest, then opens the Windows installer, launches a new portable copy or replaces and reopens the Mac app. Your settings and downloaded voices stay in place. When upgrading from 1.3.2 or earlier, resume listening manually if it was on. [Upgrade steps for each package](apps/desktop/README.md#updates)

## Help and project

If **Test voice** plays but a session stays silent, check **General → Start listening**, that assistant’s settings under **Integrations**, and the instructions loaded by the new session. **Reliability** shows recent deliveries and the queue. Review a [support report](docs/COMMANDS.md#support-report) before [filing an issue](https://github.com/reitenji/jarvis-line/issues/new?template=bug_report.yml). Keep transcripts private.

[Voices and languages](docs/TTS.md) · [Settings](docs/CONFIGURATION.md) · [Native builds](docs/RUST-RUNTIME.md) · [Roadmap](ROADMAP.md) · [Discussions](https://github.com/reitenji/jarvis-line/discussions) · [Contributing](CONTRIBUTING.md) · [Privacy](PRIVACY.md) · [Security](SECURITY.md) · [MIT license](LICENSE)
