<p align="center">
  <img src="apps/macos/JarvisLine/Resources/AppIcon.png" width="144" alt="Jarvis Line app icon">
</p>

<h1 align="center">Jarvis Line</h1>

<p align="center">
  <strong>Voice notifications for AI coding agents, powered by hook-driven TTS.</strong>
</p>

<p align="center">
  Hear concise progress, completion, permission, and input-request updates without watching every agent session.
</p>

<p align="center">
  <a href="https://github.com/reitenji/jarvis-line/releases"><img alt="GitHub release" src="https://img.shields.io/github/v/release/reitenji/jarvis-line?include_prereleases"></a>
  <a href="https://github.com/reitenji/jarvis-line/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/reitenji/jarvis-line/actions/workflows/ci.yml/badge.svg"></a>
  <a href="LICENSE"><img alt="MIT License" src="https://img.shields.io/badge/license-MIT-31d6c4"></a>
  <a href="#documentation"><img alt="Documentation" src="https://img.shields.io/badge/docs-Guides-7c6cff"></a>
</p>

Jarvis Line turns supported agent events into one short spoken status line and
routes it through a single, session-aware audio queue.

```text
Jarvis line: The tests are passing and the branch is ready.
```

> **Preview:** `0.1.0` ships with the native Rust runtime. The macOS CLI/runtime is the primary
> validated surface. The macOS app, Windows, and Linux are Preview.
> See [platform support](docs/SUPPORT-MATRIX.md).

Upgrading on macOS? Replace the app in Applications. Your voice configuration
and downloaded models are stored separately; do not run clean uninstall.

## Quick Start

**macOS app (Apple silicon):** [Download the DMG](https://github.com/reitenji/jarvis-line/releases/download/v0.1.0/JarvisLine-macOS.dmg).
Open it and drag `Jarvis Line.app` into
Applications, eject the disk, then open the installed app. Choose the Mac's
system voice for an offline start, or let **Setup Assistant** download English
Piper or Kokoro. No Terminal, Homebrew, or separate Python install is needed. Follow the
[macOS setup guide](apps/macos/JarvisLine/README.md#setup-assistant) to connect
your agent. Prefer to manage the connection in Codex? Follow the [Codex plugin guide](docs/CODEX-PLUGIN.md).

**macOS terminal:** The app includes the same native CLI that Settings uses.
After dragging it into Applications, run:

```bash
"/Applications/Jarvis Line.app/Contents/Resources/runtime/bin/jarvis-line" --help
```

**Windows and Linux (native CLI, Preview):** From the
[release downloads](https://github.com/reitenji/jarvis-line/releases/tag/v0.1.0), choose
`JarvisLine-windows-x86_64.zip` or a `JarvisLine-linux-{x86_64,aarch64}.tar.gz`.
Extract the **whole** archive into a directory you own. Keep `bin`, `lib` and
`share` together; no Python, pip or Rust installation is needed.

```powershell
.\bin\jarvis-line.exe --help
.\bin\jarvis-line.exe init --codex --language "English"
```

```sh
./bin/jarvis-line --help
./bin/jarvis-line init --codex --language "English"
```

The setup assistant configures language, TTS, agent hooks, and optional
attention alerts. It does not edit agent instruction files automatically;
review the generated block and paste it into the project or global file your
agent reads.

Use `jarvis-line setup --default` for non-interactive local defaults. Run
`jarvis-line doctor` and `jarvis-line tts test` to check the runtime and the
actual output device. If you installed with pip before, stop the old worker
first and use the extracted native executable explicitly.

For first-run setup on Mac, follow the [Setup Assistant guide](apps/macos/JarvisLine/README.md#setup-assistant).

## What You Get

- Short spoken updates for commentary, completion, permission, and input requests.
- An optional short notification chime with independent volume control before final speech.
- One audio worker across sessions, with stale-job and overlap protection.
- Optional English Piper and Kokoro voices, system voices, macOS `say`, and custom TTS commands.
- Codex integration plus generated instructions for Claude, Gemini, and other agents.
- A Preview macOS manager with guided setup, voice controls, updates, and a privacy-safe Reliability Center.

```text
Agent event -> Jarvis Line hook -> session-aware queue -> selected TTS
```

Attention alerts are opt-in and cover permission requests plus structured
`request_user_input` questions. Requests handled by Codex's automatic reviewer
remain silent. Jarvis Line keeps these messages short and avoids persisting raw
commands, answers, or tool payloads.

## macOS App

The optional manager provides a menu bar status panel and guided settings.
The macOS build on this branch runs the CLI, watcher, audio worker and local
model inference without a Python interpreter. Voice models are separate
downloads. Public DMGs are ad-hoc signed, not Apple-notarized.

See the [macOS App guide](apps/macos/JarvisLine/README.md)
for installation and current limitations.

## Documentation

- [Getting Started](#quick-start)
- [Agent Instructions](docs/INSTRUCTIONS.md)
- [TTS and Voices](docs/TTS.md)
- [Attention Alerts](docs/CONFIGURATION.md#attention-alerts)
- [Configuration](docs/CONFIGURATION.md)
- [CLI Reference](docs/COMMANDS.md)
- [Troubleshooting](docs/COMMANDS.md#doctor)

Version-sensitive references remain in the repository:
[commands](docs/COMMANDS.md), [configuration contract](docs/CONFIGURATION.md),
[event protocol](docs/EVENT-PROTOCOL.md), [privacy](PRIVACY.md), and
[security](SECURITY.md). Contributors working on the macOS build can follow the
[Rust runtime migration](docs/RUST-RUNTIME.md).

## Help And Contributing

Run `jarvis-line doctor` first when speech is not behaving as expected. Use
[Discussions](https://github.com/reitenji/jarvis-line/discussions) for questions
and ideas, or open a [bug report](https://github.com/reitenji/jarvis-line/issues/new?template=bug_report.yml)
with the relevant, reviewed sections of a redacted support report.

Contributions flow from `feature/*` or `fix/*` into `develop`, then from
`develop` to `main`. Read [CONTRIBUTING.md](CONTRIBUTING.md) before opening a PR.

Jarvis Line is available under the [MIT License](LICENSE).
