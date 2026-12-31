# Support matrix

Jarvis Line v1.4.0 ships a shared Rust and GPUI desktop for Windows x64 and Apple silicon Macs. Linux uses the native CLI.

## Platforms

[Release downloads and SHA-256 checksums](https://github.com/reitenji/jarvis-line/releases/tag/v1.4.0) · [Build verification](RUST-RUNTIME.md#verify-a-build)

| Platform | Packages | Controls and limits |
| --- | --- | --- |
| [Windows x64](../apps/windows/README.md) | Per-user MSI and portable ZIP | Notification area, native right-click menu and optional taskbar button. Windows system voice playback depends on the available voices and audio device. |
| [macOS on Apple silicon](../apps/macos/JarvisLine/README.md) | DMG | Menu bar and optional Dock icon. The app is ad hoc signed and ships without Apple notarization. |
| Linux x86-64 and ARM64 | CLI preview archives | Native glibc builds with a watcher, queue and audio worker. System speech requires executable `/usr/bin/espeak-ng` or `/usr/bin/espeak` and working host audio. |

## Desktop controls

The [v1.4.0 desktop downloads](../README.md#released-v140) support Codex and Claude Code. Use **General** for listening, **Speech** for assistant profiles, **Integrations** for hooks and **Reliability** for delivery history.

See [speech and playback](../apps/desktop/README.md#speech-and-playback) for timed pauses, stop shortcuts and project rules. Full-screen detection uses window geometry and can also trigger for video or presentations. Linux has no desktop device picker or automatic full-screen detection.

The **development desktop** on Mac and Windows uses the [following sidebar](../apps/desktop/README.md#everyday-controls). Left-click the tray or menu bar icon to check the queue and listening status. Right-click for shortcuts.

| Page | Available controls |
| --- | --- |
| Overview | Saved assistants, voice samples, start or stop listening, temporary mute and Setup Assistant |
| Assistants | Connect or disconnect Codex and Claude Code, plus Antigravity on Mac. Each assistant has its own speech switch, spoken length, volume, events, announcements, subagents and language profiles. **Details** shows hook status. |
| Settings | Master audio, output device, manual voice, quiet hours, completion chime, game mode, repeat filtering and project rules |
| Voice Library | Assign models under **My voices**, download voices, link, copy or relink compatible pairs and open **Engine settings** for defaults, fallback and warm-up |
| Activity | Listener, worker, queue, recovery actions, recent playback and skip reasons, storage review |
| Settings → Updates | Stable release check, automatic check interval and confirmed, digest-verified package update |
| Settings → Advanced | Appearance, [portable settings](../apps/desktop/README.md#portable-settings) excluding assistant profiles, queue size and a custom speech executable |

For [voices from an earlier version](STORAGE.md#voices-from-an-earlier-version), the Mac development app shows **Overview → Review voices** when it finds previous files. Linux uses `jarvis-line voice library --stdin` to inspect and transfer eligible pairs. Windows and v1.4.0 do not offer this transfer.

Windows uses the MSI wizard or a new portable folder for upgrades. On Mac, Jarvis stages the replacement, swaps the app and reopens it. See [update steps](../apps/desktop/README.md#updates).

## Codex integration

Windows, macOS and Linux support local Codex sessions. The watcher reads eligible spoken lines and can recognize structured `request_user_input` and `request_user_input_async` questions. Direct hooks cover `SessionStart` and `PermissionRequest`. The [optional Codex plugin](CODEX-PLUGIN.md) is bundled with all desktop packages. [Codex instructions](INSTRUCTIONS.md)

## Antigravity integration

Available on `main` for macOS and Linux. Excluded from v1.4.0 and Windows. Opt-in `Stop` and `PostInvocation` hooks speak final replies and progress updates. Automated tests cover the hooks and the installer. Manual checks cover the CLI only. The app and IDE remain unverified. [Antigravity setup](ANTIGRAVITY.md)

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

The [native worker soak](../CONTRIBUTING.md#verification) checks multi-session delivery on macOS and Linux. Automated checks can verify package contents, queue behavior and synthesis. Track real-device playback, assistive technology and external assistant behavior separately in the [release checklist](RELEASE-CHECKLIST.md).

If you can reproduce a platform-specific problem, include a reviewed [support report](COMMANDS.md#support-report) with your [issue](../README.md#help-and-project).
