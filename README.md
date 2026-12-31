<p align="center"><img src="apps/macos/JarvisLine/Resources/AppIcon.png" width="96" height="96" alt="Jarvis Line app icon"></p>

# Jarvis Line

**Hear which coding assistant needs you without switching windows.** Give Codex and Claude Code different voices. Hear short summaries and the alerts you choose, one at a time.

**[Download for Mac · Apple silicon · v1.5.0](https://github.com/reitenji/jarvis-line/releases/download/macos-v1.5.0/JarvisLine-macOS.dmg)** · [Mac setup and signing](apps/macos/JarvisLine/README.md#install-or-upgrade)

[Windows x64 installer](https://github.com/reitenji/jarvis-line/releases/download/v1.4.0/JarvisLine-Windows-x64-Setup.msi) · [Windows portable ZIP](https://github.com/reitenji/jarvis-line/releases/download/v1.4.0/JarvisLine-windows-x86_64.zip) · [Linux CLI](#downloads-and-guides)

**Upgrading a Mac from v1.4.0 or earlier?** Stop listening, quit the manager and replace the app in Applications using the DMG above. Older versions check the shared v1.4.0 release. From v1.5.0, **Updates** checks the Mac channel. The DMG is ad-hoc signed and not notarized.

**Mac v1.5.0** · Two example chats, one playing and one queued.

<p align="center"><img src="docs/desktop-settings.png" width="824" alt="Mac preview showing Codex speaking, one pending update, and the Stop speaking control"></p>

## Choose what you hear

- **Choose a speech mode per assistant.** Hear only final replies from Codex while following Claude Code’s progress, or the other way around. Subagents start muted. In **Assistants**, turn on **Include subagents** to select progress, final summaries, permission requests and questions separately in the **Main** and **Subagents** columns. Turning off subagents keeps their selections. Antigravity supports progress and final summaries only.
- **Hear questions when you step away.** Turn on attention alerts for permission requests and questions. Review the request in your assistant and answer it there.
- **Keep speech local.** Use an installed system voice immediately, or download English Piper or Kokoro after reviewing the model license. These voices work offline without a Jarvis account or API key.
- **Keep the window closed.** Click the Jarvis Line icon beside the Windows clock or in the Mac menu bar to see the queue, test the voice or stop listening. Right-click for the native shortcut menu.

## Stay focused

In a full-screen game or presentation, **Game mode** lets only enabled attention alerts through. For a quiet break, pause speech for 15, 30 or 60 minutes. When the pause ends, Jarvis skips the messages that arrived while you were away.

| Stop speech immediately | Shortcut |
| --- | --- |
| Windows | <kbd>Ctrl</kbd> + <kbd>Alt</kbd> + <kbd>J</kbd> |
| Mac | <kbd>⌘</kbd> + <kbd>Option</kbd> + <kbd>J</kbd> |

The shortcut stops the current line and pending speech. Jarvis keeps listening for new updates.

<p align="center"><img src="docs/desktop-voice-light.png" width="65%" alt="Mac preview of the Codex voice and the events it can read aloud"> <img src="docs/mac-quick-panel.png" width="31%" alt="Mac menu bar preview with the active assistant, queue and Stop speaking control"></p>

**Choose a voice for each language.** On Mac v1.5.0, open **Assistants** and select an assistant tab. Keep a different voice, tone and short instruction for each assistant and language. [Set up a profile](apps/desktop/README.md#assistant-profiles).

**Hear who is speaking.** On Mac v1.5.0, choose [Announce speaker and Announce project](apps/desktop/README.md#speaker-announcements) independently on each assistant tab. Hear either name on changes, on every update or never. Replies without a visible spoken summary stay silent.

**Make a busy project quieter.** Choose its folder in **Settings → Focus & rules** on Mac v1.5.0 or **Speech → Playback → Projects** in v1.4.0. Lower the volume or limit updates to completions. Check **Activity** (**Reliability** in v1.4.0) for recent outcomes. [Explore speech and playback controls](apps/desktop/README.md#speech-and-playback).

[Windows quick panel](docs/windows-quick-panel.png) · [How local speech and assistant instructions work](PRIVACY.md)

## Hear your first update

### Mac v1.5.0

1. In [Setup Assistant](apps/desktop/README.md#first-launch), choose the assistant, language and voice. **Test voice…** lets you review a sample. Only **Play sample** plays it.
2. Review the proposed connection, instructions and startup choice. Choose **Apply setup**. For Codex, select **Check approval** in the app and review `/hooks` in Codex if prompted. Approve only commands you trust. For Claude Code, review its permission prompts.
3. When ready, choose **Start listening** if stopped. If speech is off, open **Settings**, turn on **Audio enabled**, review pending changes and choose **Apply** (or **Apply all** for multiple changes). Under **Assistants**, select your assistant and check its speech switch and **Final summaries**.
4. In your current local chat, ask “What’s 2 + 2? Include the answer in your spoken summary.” Listen for the answer once. If the assistant still follows old rules, see [instruction modes](docs/INSTRUCTIONS.md). A sample only tests the voice. **Activity** shows which chat played or skipped a reply.

[Antigravity](docs/ANTIGRAVITY.md) is available in Mac v1.5.0 and Linux source builds. On Mac, choose **Assistants → Antigravity → Connect**. On Linux, run `jarvis-line install antigravity`. Copy the manual instructions into your project’s `AGENTS.md`. Antigravity supports progress and final summaries.

### Released v1.4.0

1. **Install the app.** On Apple silicon, drag Jarvis Line from the DMG into Applications and open it there. On Windows, run the installer or extract the entire portable ZIP and open `JarvisLine.exe`.
2. **Choose a voice.** In **Setup Assistant**, select a voice and **Start listening after setup**. Review your choices and select **Apply setup**. You can play a sample from **General → Test voice**.
3. **Connect an assistant.** Open **Integrations** and follow the row below for each assistant you use. Claude Code starts disabled.
4. **Copy instructions.** Paste the manual block into the file listed below.
5. **Start a new local session.** Ask the assistant to run a test. When its reply includes `Jarvis line: The tests passed.`, you’ll hear “The tests passed.”

| Assistant | Connection | Where to paste **Copy instructions** |
| --- | --- | --- |
| [Codex](docs/INSTRUCTIONS.md) | Select **Connect** and review both Jarvis commands in Codex under `/hooks`. If you use the [optional Codex plugin](docs/CODEX-PLUGIN.md), keep a single handler for each event. | Your project’s `AGENTS.md` or `~/.codex/AGENTS.md` |
| [Claude Code](docs/CLAUDE-CODE.md) | Select **Connect** and confirm that you want to register the Claude hooks and enable speech. | Your project’s `CLAUDE.md` or `~/.claude/CLAUDE.md` |

## Downloads and guides

[Mac v1.5.0](https://github.com/reitenji/jarvis-line/releases/tag/macos-v1.5.0) and [Windows and Linux v1.4.0](https://github.com/reitenji/jarvis-line/releases/tag/v1.4.0) ship independently. The desktop interface is in English. You can set a different spoken language for each assistant.

| Platform | Download | Guide |
| --- | --- | --- |
| macOS on Apple silicon | [DMG](https://github.com/reitenji/jarvis-line/releases/download/macos-v1.5.0/JarvisLine-macOS.dmg) | [Install, signing and upgrades](apps/macos/JarvisLine/README.md) |
| Windows x64 | [Installer](https://github.com/reitenji/jarvis-line/releases/download/v1.4.0/JarvisLine-Windows-x64-Setup.msi) · [Portable ZIP](https://github.com/reitenji/jarvis-line/releases/download/v1.4.0/JarvisLine-windows-x86_64.zip) | [Install and use the tray](apps/windows/README.md) |
| Linux CLI preview | [x64](https://github.com/reitenji/jarvis-line/releases/download/v1.4.0/JarvisLine-linux-x86_64.tar.gz) · [ARM64](https://github.com/reitenji/jarvis-line/releases/download/v1.4.0/JarvisLine-linux-aarch64.tar.gz) | [Commands](docs/COMMANDS.md) · [Platform support](docs/SUPPORT-MATRIX.md#platforms) |

[Mac checksums](https://github.com/reitenji/jarvis-line/releases/download/macos-v1.5.0/SHA256SUMS) · [Windows and Linux checksums](https://github.com/reitenji/jarvis-line/releases/download/v1.4.0/SHA256SUMS) · [Release notes](CHANGELOG.md) · [Shared desktop guide](apps/desktop/README.md)

## Upgrading

**Installed 1.2.0 with Windows Setup?** Quit Jarvis Line from the tray and run the [1.4.0 installer](https://github.com/reitenji/jarvis-line/releases/download/v1.4.0/JarvisLine-Windows-x64-Setup.msi). The 1.2.0 updater can mistake that installation for a portable copy. Version 1.3.0 fixes detection for future updates.

For Mac and Windows portable starting with 1.2.0, and for installed Windows copies starting with 1.3.0, open **Updates → Check now**. If a newer stable version is available, choose **Install update…** and confirm. Jarvis verifies the package against GitHub’s SHA-256 digest, then opens the Windows installer, launches a new portable copy or replaces and reopens the Mac app. Your settings and downloaded voices stay in place. When upgrading from 1.3.2 or earlier, resume listening manually if it was on. [Upgrade steps for each package](apps/desktop/README.md#updates)

## Help and project

If the sample plays but a session stays silent, check the listener, the assistant connection and the instructions loaded by the new session. In v1.4.0, use **General**, **Integrations** and **Reliability**. On Mac v1.5.0, use **Overview**, **Assistants** and **Activity**. Review a [support report](docs/COMMANDS.md#support-report) before [filing an issue](https://github.com/reitenji/jarvis-line/issues/new?template=bug_report.yml). Keep transcripts private.

[Voices and languages](docs/TTS.md) · [Settings](docs/CONFIGURATION.md) · [Native builds](docs/RUST-RUNTIME.md) · [Roadmap](ROADMAP.md) · [Discussions](https://github.com/reitenji/jarvis-line/discussions) · [Contributing](CONTRIBUTING.md) · [Privacy](PRIVACY.md) · [Security](SECURITY.md) · [MIT license](LICENSE)
