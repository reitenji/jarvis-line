# Support matrix

Jarvis Line v1.4.0 ships a shared Rust and GPUI desktop for Windows x64 and Apple silicon Macs. Linux uses the native CLI.

## Platforms

[Release downloads and SHA-256 checksums](https://github.com/reitenji/jarvis-line/releases/tag/v1.4.0) · [Build verification](RUST-RUNTIME.md#verify-a-build)

| Platform | Packages | Controls and limits |
| --- | --- | --- |
| [Windows x64](../apps/windows/README.md) | Per-user MSI and portable ZIP | Notification area, native right-click menu and optional taskbar button. Windows system voice playback depends on the available voices and audio device. |
| [macOS on Apple silicon](../apps/macos/JarvisLine/README.md) | DMG | Menu bar and optional Dock icon. The app is ad hoc signed and ships without Apple notarization. |
| Linux x86-64 and ARM64 | CLI preview archives | Native glibc builds with a watcher, queue and audio worker. System speech depends on `spd-say`, `espeak-ng` or `espeak` and the host audio stack. |

## Desktop controls

See [speech and playback](../apps/desktop/README.md#speech-and-playback) for timed pauses, stop shortcuts and project rules. Full-screen detection uses window geometry and can also trigger for video or presentations. Linux has no desktop device picker or automatic full-screen detection.

Both desktop apps share [the same settings window](../apps/desktop/README.md). Left-click the tray or menu bar icon to check the queue and listening status. Right-click for shortcuts.

| Page | Available controls |
| --- | --- |
| General | Voice test, start or stop listening, Setup Assistant and taskbar or Dock preference |
| Speech | Global speech, mode, quiet hours, spoken length, attention alerts, completion chime, game mode, repeat filtering and project rules |
| Voice | Engine, spoken language, volume, fallback, engine-specific options, managed downloads, external package status, output device and per-assistant Piper voices |
| Updates | Stable release check, automatic check interval and confirmed, digest-verified package update |
| Reliability | Watcher, worker, pending queue, recovery actions, delivery and skip reasons, log paths and storage review |
| Advanced | Appearance, portable settings, queue size, speech without a prefix and a custom speech executable |
| Integrations | Independent Codex and Claude Code controls for speech, mode, delegated sessions, hooks and instructions. The optional Codex plugin has its own setup command. |

Windows uses the MSI wizard or a new portable folder for upgrades. On Mac, Jarvis stages the replacement, swaps the app and reopens it. See [update steps](../apps/desktop/README.md#updates).

## Codex integration

Windows, macOS and Linux support local Codex sessions. The watcher reads eligible spoken lines and can recognize Plan-mode `request_user_input` events. Direct hooks cover `SessionStart` and `PermissionRequest`. The [optional Codex plugin](CODEX-PLUGIN.md) is bundled with all desktop packages. [Codex instructions](INSTRUCTIONS.md)

## Antigravity integration

Unreleased. On macOS and Linux, opt-in `Stop` and `PostInvocation` hooks speak final replies and progress updates from Antigravity conversations. Automated tests cover the hooks and the installer. The Antigravity CLI was exercised by hand; the Antigravity app and IDE were not. [Antigravity setup](ANTIGRAVITY.md)

## Claude Code integration

Windows, macOS and Linux support opt-in Claude Code sessions. Direct hooks cover `SessionStart`, `Stop` and `PermissionRequest`. The local transcript adapter can recognize `AskUserQuestion` prompts. Installing the Claude Code hooks enables its speech. Removing them also disables it. [Claude Code setup](CLAUDE-CODE.md)

Both assistants default to the global speech mode and keep subagent speech off. Use [integration settings](CONFIGURATION.md#assistant-settings) to change one independently of the other.

## TTS backends

| Voice | Availability |
| --- | --- |
| Piper | Guided English voice with a separate license review and model download |
| Kokoro | Guided English blend with separate model downloads. Other languages require compatible models, voices and phonemization. |
| System | Uses installed voices and depends on the host’s speech support |
| macOS say | Explicit Mac voice and rate controls |
| Custom command | Runs a configured executable. The wrapper determines provider behavior, credentials and network use. |

## Ongoing validation

The [native worker soak](../CONTRIBUTING.md#verification) checks multi-session delivery on macOS and Linux. Automated checks can verify package contents, queue behavior and synthesis. Real-device playback, assistive technology and external assistant behavior still need testing on each supported system.

If you can reproduce a platform-specific problem, include a reviewed [support report](COMMANDS.md#support-report) with your [issue](../README.md#help-and-project).
