<p align="center"><img src="apps/macos/JarvisLine/Resources/AppIcon.png" width="128" alt="Jarvis Line app icon"></p>

# Jarvis Line

Hear what your coding agent is doing without switching back to its window. Jarvis Line speaks a short status line, not the whole transcript. Choose completion updates only, or hear progress as well. One audio worker handles all sessions so their voices don't overlap.

> **Example:** “The tests passed. The branch is ready for review.”

**[Download for Mac (Apple silicon)](https://github.com/reitenji/jarvis-line/releases/download/v0.1.2/JarvisLine-macOS.dmg)** · [Release and SHA-256 checksum](https://github.com/reitenji/jarvis-line/releases/tag/v0.1.2)

## Quick start

1. **Install.** Open the DMG, drag **Jarvis Line** to **Applications**, eject the disk and open the installed app. No Terminal, Python or Homebrew needed. This preview is ad-hoc signed, not Apple-notarized.
2. **Choose a voice.** Use **System voice** for an immediate start, or let **Setup Assistant** download a local English **Piper** or **Kokoro** voice. Select **Play a voice test** to check your speakers.
3. **Connect Codex.** Select **Connect Codex** during setup. Use **Copy Instructions** and paste the block into the project or global `AGENTS.md` you want Codex to read. Review and trust the hooks in Codex, then start a new session and ask for a short task.

**Already installed?** Quit the old app and choose **Replace** in Applications. Don't run clean uninstall: your settings, voice models and profiles are stored outside the app.

## Choose your integration

| Using | What to do |
| --- | --- |
| Codex on macOS | Start with the steps above. The [Codex plugin](docs/CODEX-PLUGIN.md) is optional; don't register it alongside a working hook for the same event. |
| Claude, Gemini or another agent | Use the [instruction guide](docs/INSTRUCTIONS.md) and [event protocol](docs/EVENT-PROTOCOL.md). Instructions define what to say; an adapter must deliver the event. |
| Terminal | Use the [CLI reference](docs/COMMANDS.md). With the CLI on your path, `jarvis-line setup --default` applies non-interactive defaults. |
| Windows | The [Rust desktop manager](apps/windows/README.md) is available in Windows x64 builds from this branch. The [v0.1.2 release](https://github.com/reitenji/jarvis-line/releases/tag/v0.1.2) has the CLI. |
| Linux | Download the native CLI preview from the [release assets](https://github.com/reitenji/jarvis-line/releases/tag/v0.1.2). See [platform support](docs/SUPPORT-MATRIX.md#platforms) for testing details. |

## Guides

- [Mac app: setup, upgrades and troubleshooting](apps/macos/JarvisLine/README.md)
- [Voice selection and other languages](docs/TTS.md) · [Settings and defaults](docs/CONFIGURATION.md)
- [Attention alerts](docs/CONFIGURATION.md#attention-alerts): optionally speak permission requests and structured `request_user_input` questions.
- [CLI commands and example output](docs/COMMANDS.md) · [Platform and agent support](docs/SUPPORT-MATRIX.md)
- [Native runtime and builds](docs/RUST-RUNTIME.md): how the Rust CLI is packaged and how CI tests Piper and Kokoro on macOS, Windows and Linux.

## Help and community

If a voice test works but an agent stays silent, check that the watcher is running, the hooks are trusted and the session has the instructions. If you're still stuck, [open an issue](https://github.com/reitenji/jarvis-line/issues/new?template=bug_report.yml) with the relevant, reviewed text from a [support report](docs/COMMANDS.md#support-report). Don't attach raw session transcripts.

[Discussions](https://github.com/reitenji/jarvis-line/discussions) · [Contributing](CONTRIBUTING.md) · [Privacy](PRIVACY.md) · [Security](SECURITY.md) · [MIT license](LICENSE)
