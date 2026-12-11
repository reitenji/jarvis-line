<p align="center"><img src="apps/macos/JarvisLine/Resources/AppIcon.png" width="96" height="96" alt="Jarvis Line app icon"></p>

# Jarvis Line

Hear when Codex finishes a task or needs your input. Jarvis Line speaks a short sentence while you stay in your editor. Choose completion updates for quiet work, or turn on progress updates to follow a longer task.

> “The Windows build is ready. All six desktop tests passed.”

**[Download for Windows x64](https://github.com/reitenji/jarvis-line/releases/download/v1.1.0/JarvisLine-Windows-x64-Setup.msi)** · [Portable ZIP](https://github.com/reitenji/jarvis-line/releases/download/v1.1.0/JarvisLine-windows-x86_64.zip) · [Download for Mac (Apple silicon)](https://github.com/reitenji/jarvis-line/releases/download/v1.1.0/JarvisLine-macOS.dmg)

## A voice that fits your workflow

- **Hear when it’s your turn.** Enable attention alerts when you want to hear permission requests and questions from Codex.
- **Keep speech on your machine.** Download the English Piper voice once and it can speak offline. Jarvis Line runs without an account or an API key.
- **Follow more than one session.** If two tasks finish together, Jarvis plays their updates one at a time.

On Windows, click the icon beside the clock to test your voice, see what’s queued or pause listening. Right-click for Windows shortcuts. On Mac, open the waveform icon in the menu bar.

<p align="center"><img src="docs/windows-quick-panel.png" width="420" alt="Windows quick panel showing Piper, listening status, the speech queue and attention alerts"></p>

## Hear your first update

1. **Open the app.** On Windows, run the MSI or extract the entire portable ZIP and open `JarvisLine.exe`. On Mac, open the DMG and drag Jarvis Line into Applications.
2. **Pick a voice.** In the Setup Assistant, choose an installed system voice or download English Piper after reviewing the model license. Play a sample to check the volume.
3. **Connect Codex.** Enable the direct Codex hooks and start listening in the Setup Assistant. Select **Copy instructions** and paste the block into your project or global `AGENTS.md`. Review the two Jarvis commands in Codex under `/hooks` and trust them to enable the connection.
4. **Try it.** With Jarvis listening, open a new Codex session and ask it to run a test. When its reply includes `Jarvis line: The tests passed.`, you’ll hear “The tests passed.”

## Downloads and guides

| Platform | Release | Guide |
| --- | --- | --- |
| Windows x64 | [v1.1.0 · MSI and portable ZIP](https://github.com/reitenji/jarvis-line/releases/tag/v1.1.0) | [Windows setup and tray controls](apps/windows/README.md) |
| macOS on Apple silicon | [v1.1.0 · ad-hoc-signed DMG and checksum](https://github.com/reitenji/jarvis-line/releases/tag/v1.1.0) | [Mac setup, signing and upgrades](apps/macos/JarvisLine/README.md) |
| Linux x64 or ARM64 | [v1.1.0 · native CLI preview](https://github.com/reitenji/jarvis-line/releases/tag/v1.1.0) | [CLI reference](docs/COMMANDS.md) · [Platform support](docs/SUPPORT-MATRIX.md#platforms) |

## What’s new in 1.1.0

**Choose when Jarvis speaks.** The [Windows desktop controls](apps/windows/README.md#desktop-controls) now include quiet hours, separate voice and chime volumes, and a limit on how much text Jarvis reads. If you miss an update, open **Reliability Center** to check recent deliveries and recover the queue.

**Use the same Codex plugin on Mac and Windows.** Both apps include the [optional plugin](docs/CODEX-PLUGIN.md#install-from-a-desktop-package). If your direct hooks already work, keep them. Use one connection per event to avoid duplicate alerts.

The v1.1.0 downloads support Codex. [Codex instructions](docs/INSTRUCTIONS.md) · [CLI commands](docs/COMMANDS.md) · [Release notes and checksums](https://github.com/reitenji/jarvis-line/releases/tag/v1.1.0)

### Connecting Claude Code

In the development build, `jarvis-line install claude` connects Claude Code on macOS, Windows and Linux. Choose which updates to hear for each assistant. Claude Code and speech from subagents start disabled. [Claude Code guide](docs/CLAUDE-CODE.md)

## Help and project

If the voice test plays but Codex stays silent, check that Jarvis is listening, both hooks are trusted and the new session loaded your instructions. To report a problem, include reviewed details from the support report and keep raw transcripts private. [Support report](docs/COMMANDS.md#support-report) · [Report an issue](https://github.com/reitenji/jarvis-line/issues/new?template=bug_report.yml)

[Voices and languages](docs/TTS.md) · [Settings and defaults](docs/CONFIGURATION.md) · [Native builds](docs/RUST-RUNTIME.md) · [Roadmap](ROADMAP.md) · [Discussions](https://github.com/reitenji/jarvis-line/discussions) · [Contributing](CONTRIBUTING.md) · [Privacy](PRIVACY.md) · [Security](SECURITY.md) · [MIT license](LICENSE)
