# Jarvis Line for macOS

The waveform in the Mac menu bar gives you spoken updates from Codex and opt-in Claude Code. Version 1.2.0 uses the same [Rust and GPUI desktop](../../desktop/README.md) as Windows.

## Install or upgrade

[Download the Apple silicon DMG](https://github.com/reitenji/jarvis-line/releases/download/v1.2.0/JarvisLine-macOS.dmg) from the [v1.2.0 release](https://github.com/reitenji/jarvis-line/releases/tag/v1.2.0). Drag **Jarvis Line** into **Applications**, eject the disk, then open the installed copy. The app uses an ad-hoc signature and ships without Apple notarization.

To upgrade from an earlier interface, stop listening and quit the old app before replacing it in Applications. From v1.2.0, use **Updates → Check now** and confirm the newer release. Jarvis verifies the download, stages the replacement in a writable Applications folder, replaces the app and reopens it. Resume listening from **General**. Settings and downloaded voices stay in Application Support. [Update details](../../desktop/README.md#updates)

## Setup Assistant

1. Open **General → Setup Assistant**. Choose the installed system voice or review the license to download English Piper or Kokoro. Select **Start listening after setup**, review your choices and choose **Apply setup**.
2. Open **Integrations**. Connect Codex and review its two commands under `/hooks`, or choose [the optional Codex plugin](../../../docs/CODEX-PLUGIN.md). To connect Claude Code, choose **Connect** in its section and confirm that you want to enable it.
3. Choose **Copy instructions** under the assistant you use. Paste the block into [`AGENTS.md`](../../../docs/INSTRUCTIONS.md) or [`CLAUDE.md`](../../../docs/CLAUDE-CODE.md) and start a new local session.

## Everyday controls

Click the waveform to check the queue, test your voice or stop listening. Right-click to open the native menu. **General → Show in Dock** controls the Dock icon. Closing Settings keeps the menu bar controls available.

**Speech** sets the global speech mode, volume of the completion chime, quiet hours and attention alerts. Under **Integrations**, each assistant has its own speech mode and **Include subagents** switch. Both switches start off. Use **Voice → Voice options** for the system voice, local downloads and fallback playback. [All desktop controls](../../desktop/README.md#everyday-controls)

### 1.3.0 preview

Use **Command + Option + J** to stop speaking while the manager is running. The menu bar panel can pause speech for 15, 30 or 60 minutes. Choose an output device under **Voice** and follow the system appearance under **Advanced**. [See preview controls and limits](../../desktop/README.md#version-130-preview)

## When nothing speaks

- If the voice test is silent, check the output device and volume, then try the system voice.
- If the test plays but a session is silent, check listening status, the assistant’s speech switch, its mode and the instruction file loaded by the new session. Open **Reliability** for recent deliveries.
- The DMG keeps your shell path unchanged. Use the bundled CLI to check the installed runtime.

```sh
CLI="/Applications/Jarvis Line.app/Contents/Resources/runtime/bin/jarvis-line"
"$CLI" status
"$CLI" integrations get --json
```

## Storage and removal

Settings and profiles live under `~/Library/Application Support/Jarvis Line/`. App-managed models are in its `Voices/Piper` and `Voices/Kokoro` directories. **Reliability → Review storage** estimates the space occupied by eligible old runtime files.

To remove a downloaded voice, choose another active voice first and open **Voice → Voice options**. To remove the app, disconnect its hooks, stop listening and quit the manager. Move the app to Trash. This leaves settings and models in place. See [CLI cleanup](../../../docs/COMMANDS.md#uninstall) for optional app-managed data removal before deleting the bundle. A [separately installed Codex plugin](../../../docs/CODEX-PLUGIN.md#support-and-removal) has its own removal command.

## Build a DMG

The shipped interface and audio helper are Rust binaries built from [`apps/desktop`](../../desktop/README.md#development). The older SwiftUI source in this directory remains for reference. The packaging scripts still use the app resources here.

With Xcode, stable Rust and PowerShell available, run these commands from the repository root on Apple silicon.

```sh
bash scripts/verify-macos-artifacts.sh
open apps/macos/JarvisLine/dist/JarvisLine-macOS.dmg
```

The script checks the mounted app. See [native runtime verification](../../../docs/RUST-RUNTIME.md) for model tests and dependency details.
