# Support Matrix

The Windows x64 desktop app has reached 1.0.0. The macOS app, Linux CLI,
voice backends and agent integrations have their own support levels listed below.

## Status Definitions

- **Released** identifies a feature included and tested in a published platform release.
- **Validated beta**: exercised in CI and in real local use; still subject to
  pre-1.0 change.
- **Preview**: implemented and kept buildable, but real-world platform or
  provider coverage is still limited.
- **Protocol**: Jarvis Line defines and tests the integration boundary; a
  provider-specific adapter may still be supplied by the user or community.

## Platforms

Windows users can install the per-user MSI or extract the portable ZIP.
Both include Desktop 1.0.0 and the 0.1.2 native runtime.
[Windows release](https://github.com/reitenji/jarvis-line/releases/tag/windows-v1.0.0) · [Windows setup](../apps/windows/README.md)

The v0.1.2 release contains the Apple silicon DMG, Linux x64/ARM64 archives,
the earlier Windows CLI archive and SHA-256 checksums.
[v0.1.2 downloads](https://github.com/reitenji/jarvis-line/releases/tag/v0.1.2) · [Build verification](RUST-RUNTIME.md#verify-a-build)

| Platform surface | Status | Current evidence and limits |
|---|---|---|
| macOS CLI, watcher, queue, and Codex hooks | Validated beta | Native runtime tests plus regular local Codex sessions on Apple silicon; headless delivery tests do not exercise speakers |
| macOS system TTS and Kokoro playback | Validated beta | Tested locally; available voices and audio-device behavior still depend on the Mac |
| macOS manager app | Preview | Swift tests and DMG smoke checks run in CI; the public DMG is ad-hoc signed and not notarized |
| Windows x64 CLI, watcher, and queue | Included in Windows Desktop 1.0.0 | Both Windows packages include the native runtime. Automated tests exercise queue delivery and watcher recovery. The package check uses a disposable Windows account. |
| Windows system TTS | Preview | PowerShell integration is implemented, but playback is not exercised in CI and still needs real-device reports |
| Windows x64 desktop manager | Released | The Rust/Win32 app includes speech settings, runtime controls and Codex hook setup. The quick panel, native right-click menu and close-to-tray behavior have been exercised on Windows. |
| Linux x86-64 and arm64 CLI, watcher, and queue | Preview | Native Linux (glibc) archives include inference and phonemization; headless delivery checks do not certify the host audio stack. Other Linux distributions require separate validation. |
| Linux system TTS | Preview | Supports `spd-say`, `espeak-ng`, or `espeak`; playback is not exercised in CI, and availability/voice quality depend on the host |

## Agent Integrations

| Integration | Status | Notes |
|---|---|---|
| Codex | Validated beta | Session watcher, `SessionStart`, and official `PermissionRequest` hook integration are included; Plan-mode `request_user_input` uses a fail-soft session compatibility adapter |
| Claude | Protocol | Instruction template and explicit commentary, final, and attention `jarvis-line emit` events are available; no bundled native hook adapter yet |
| Gemini | Protocol | Instruction template and explicit commentary, final, and attention `jarvis-line emit` events are available; no bundled native hook adapter yet |
| Other agents and editors | Protocol | Submit versioned events described in [EVENT-PROTOCOL.md](EVENT-PROTOCOL.md) |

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
