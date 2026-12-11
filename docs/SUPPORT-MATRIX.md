# Support Matrix

Jarvis Line 1.1.0 includes desktop apps for Apple silicon Macs and Windows x64.
The tables below describe platform coverage, voice backends and agent integrations.

## Status Definitions

- **Released** identifies a feature included and tested in a published platform release.
- **Validated beta** identifies an integration exercised in CI and in local use whose behavior may still change.
- **Preview** indicates that real-world platform or provider coverage is still limited.

## Platforms

The v1.1.0 release contains the Apple silicon DMG, Windows x64 installer and portable ZIP, Linux x64 and ARM64 CLI archives, and SHA-256 checksums. All three desktop packages include the shared Codex plugin and its local marketplace.
[Release downloads](https://github.com/reitenji/jarvis-line/releases/tag/v1.1.0) · [Mac setup](../apps/macos/JarvisLine/README.md) · [Windows setup](../apps/windows/README.md) · [Build verification](RUST-RUNTIME.md#verify-a-build)

| Platform surface | Status | Current evidence and limits |
|---|---|---|
| macOS CLI, watcher, queue, and Codex hooks | Validated beta | Native runtime tests plus regular local Codex sessions on Apple silicon; headless delivery tests do not exercise speakers |
| macOS system TTS and Kokoro playback | Validated beta | Tested locally; available voices and audio-device behavior still depend on the Mac |
| macOS manager app | Released | CI runs Swift tests and checks the mounted DMG. The app uses an ad-hoc signature and ships without Apple notarization. |
| Windows x64 CLI, watcher, and queue | Released | Both Windows packages include the native runtime. Automated tests exercise queue delivery and watcher recovery. The package check uses a disposable Windows account. |
| Windows system TTS | Preview | PowerShell integration is implemented, but playback is not exercised in CI and still needs real-device reports |
| Windows x64 desktop manager | Released | The Rust/Win32 app includes speech settings, runtime controls and Codex hook setup. The quick panel, native right-click menu and close-to-tray behavior have been exercised on Windows. |
| Linux x86-64 and arm64 CLI, watcher, and queue | Preview | Native Linux (glibc) archives include inference and phonemization; headless delivery checks do not certify the host audio stack. Other Linux distributions require separate validation. |
| Linux system TTS | Preview | Supports `spd-say`, `espeak-ng`, or `espeak`; playback is not exercised in CI, and availability/voice quality depend on the host |

## Desktop controls

| Task | macOS | Windows |
|---|---|---|
| Setup | General → **Open Setup Assistant** reviews the voice, language, speech and Codex connection. | The first launch offers English Piper or the Windows voice. **General → Open Setup Assistant** lets you review speech mode, instruction scope, optional hooks and startup actions. |
| Speech | **Speech** controls speech enablement, mode, attention alerts, final chime and its level, language, spoken length and quiet hours. | **Speech** provides the same controls. Apply saves the changes across pages. Revert restores the reviewed settings. |
| Voice | **Voice** selects and previews the engine, manages Piper and Kokoro downloads and configures the system voice through macOS. | **Voice** selects and previews the engine. **Voice options & downloads** manages local models, the playback fallback, Kokoro settings and Windows voice settings. |
| Updates | **Updates** controls automatic checks, their interval and the manual release check. | **Updates → Check now** compares release versions. **View releases** opens GitHub for manual downloads. |
| Reliability | **Reliability** shows runtime status, storage and cleanup, recovery actions, logs and configuration. | **Reliability** shows the watcher, worker and queue. Open the detailed view for recommendations, recent deliveries and logs, or **Review storage** to inspect cleanup. |
| Advanced | **Advanced** sets queue size, speech without a prefix and the custom TTS command. | **Advanced** sets the same options. Its executable chooser builds a JSON argument array for the native Windows runtime. |
| Menu and taskbar | Click the menu bar icon for the quick panel. **General → Show in Dock** controls the Dock icon. | Left-click the notification icon for the quick panel or right-click for its shortcut menu. **General → Show in taskbar** controls the taskbar button. |
| Uninstall | **General → Uninstall Jarvis Line** reviews removal of the app and optional managed downloads. | **General → Uninstall Jarvis Line** opens Windows Installer for the MSI or the extracted folder for a portable copy. The optional data-removal review lists eligible app-owned files. Older settings without an ownership receipt stay on disk. |
| Shared Codex plugin | **General → Copy plugin setup** uses the marketplace inside the installed app. | **Codex → Copy plugin setup** uses the marketplace bundled with the MSI or portable ZIP. Codex controls hook trust on both platforms. |

[Mac desktop guide](../apps/macos/JarvisLine/README.md) · [Windows desktop guide](../apps/windows/README.md#desktop-controls) · [Shared plugin setup](CODEX-PLUGIN.md#install-from-a-desktop-package)

## Codex integration

Codex is the only supported coding assistant in v1.1.0. Jarvis watches Codex sessions and supports its `SessionStart` and `PermissionRequest` hooks. In Plan mode it also recognizes eligible `request_user_input` events. [Codex setup](INSTRUCTIONS.md) · [Optional Codex plugin](CODEX-PLUGIN.md)

## Claude Code integration

Unreleased. On macOS and Linux, Jarvis watches Claude Code sessions and supports its `SessionStart`, `Stop` and `PermissionRequest` hooks. It also recognizes `AskUserQuestion` prompts in the session transcript. Automated tests cover the hooks, the watcher and the settings installer; they do not run Claude Code itself. Windows and the desktop apps do not include this integration. [Claude Code setup](CLAUDE-CODE.md)

## TTS Backends

| Backend | Status | Notes |
|---|---|---|
| Kokoro ONNX English defaults | Validated beta on macOS | Model files are downloaded separately and can be verified against pinned official metadata |
| Piper English guided voice | Released on Windows x64, Preview on macOS | The Windows app offers the English model during first setup after license approval. The Mac downloads the optional model separately from the DMG. Other languages require a matching voice. |
| Platform system TTS | Validated beta on macOS; Preview on Windows/Linux | Voice selection and quality are controlled by the operating system |
| macOS `say` preset | Validated beta | Intended for users who want explicit `say` voice/rate controls |
| Custom command/API wrapper | Protocol | Command execution is tested; provider behavior, privacy, credentials, and output formats remain the user's responsibility |
| Non-English custom Kokoro models | Preview | Users must provide mutually compatible model, voices, language, and phonemizer support |

## Ongoing validation

Further platform coverage includes sustained clean installs and upgrades,
Windows and Linux real-device audio reports, a notarized macOS distribution
path and long-running queue and watcher reliability.

The [native worker soak](../CONTRIBUTING.md#verification) exercises multi-session
delivery on macOS and Linux. Headless tests do not establish
voice quality, host audio configuration, or notarized distribution behavior.

If you can reproduce a platform-specific problem, include a reviewed support
report with your issue. [Issue guide](../README.md#help-and-project)
