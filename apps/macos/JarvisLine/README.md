# Jarvis Line for macOS

Jarvis Line v1.5.0 brings assistant profiles, voice controls and activity history to the Mac menu bar and [desktop app](../../desktop/README.md).

## Install or upgrade

[Download the Apple silicon DMG](https://github.com/reitenji/jarvis-line/releases/download/macos-v1.5.0/JarvisLine-macOS.dmg) from the [Mac release](https://github.com/reitenji/jarvis-line/releases/tag/macos-v1.5.0). The app uses an ad-hoc signature and ships without Apple notarization.

**Coming from v1.4.0 or earlier?** Use this download once. Stop listening, choose **Quit manager**, and keep a backup of the old app and settings. Drag **Jarvis Line** into **Applications**, eject the disk and open the installed copy. Review your voice profiles and resume listening if it was on. Review any macOS or assistant permission prompts yourself. See [storage and recovery](../../../docs/STORAGE.md) for older installations.

**From v1.5.0 onward**, use **Updates → Check now** for Mac releases. [Update details](../../desktop/README.md#updates)

## Setup Assistant

In [Setup Assistant](../../desktop/README.md#first-launch), choose the assistant, language and voice, then review connection, instructions and listening. Use **Assistants** for each voice and its events. Open **Settings → Sound** for output and optional audio ducking. Ducking processes other apps’ audio locally, including calls. It stays off until confirmed and remembers your choice on this Mac.

After upgrading, open **Overview → Review voices** to see which [previous models](../../../docs/STORAGE.md#voices-from-an-earlier-version) were verified and copied to `~/Library/Application Support/Jarvis Line/Voices/`. Earlier versions retain their originals. Choose **Got it** to dismiss the notice. You can reopen it under **My voices → Earlier versions**.

For v1.4.0, follow these steps.

1. Open **General → Setup Assistant**. Choose an installed system voice or review the license to download English Piper or Kokoro. Choose your assistant. Select **Start listening after setup**, review your choices and choose **Apply setup**.
2. Check **Integrations**. If you skipped direct registration during setup, choose **Connect** for the assistant you use. Review both Codex commands under `/hooks`, or confirm account-wide access for Claude Code. If you use the [optional Codex plugin](../../../docs/CODEX-PLUGIN.md), leave direct Codex hooks off.
3. Choose **View instructions**. For manual setup, choose **Copy instructions** under the assistant you use. Paste the block into [`AGENTS.md`](../../../docs/INSTRUCTIONS.md) or [`CLAUDE.md`](../../../docs/CLAUDE-CODE.md) and start a new local session.

## Everyday controls

Click the menu bar icon to check the queue, test your voice or stop listening. Right-click to open the native menu. **General → Show in Dock** controls the Dock icon. Closing Settings keeps the menu bar controls available.

Under **Assistants**, choose an assistant to set its voice, language, speaking style, volume and **Include subagents**. In the development build, **When to speak** has separate switches for progress, final summaries, permission requests and questions in Codex and Claude Code. Use **Playback** for shared controls and **Voice Library** for downloads, local files and engine settings. [All desktop controls](../../desktop/README.md#everyday-controls)

To follow your Mac’s voice, choose **Assistants → your assistant → Voice model → Read & Speak (Default)**, then **Apply** and **Test voice**. This leaves the voice name unset so macOS can use the voice selected in **System Settings → Accessibility → Read & Speak**, including a Siri voice when available. All assistants using this default share the Mac’s voice. You can’t assign a different Siri voice to each assistant. Set the Mac’s speech language to match the assistant. Choosing a named voice such as Yelda overrides the default for that profile.

The picker puts installed Mac voices for the profile language first. Other system voices remain available. After you [add Mac voices](https://support.apple.com/guide/mac-help/mchlp2290/mac), return to **Speech** and choose **Refresh**.

### Stop or pause speech

Use **Command + Option + J** to stop speaking while the manager is running. The menu bar panel can pause speech for 15, 30 or 60 minutes. Choose an output device under **Speech → Playback** and follow the system appearance under **Advanced**. [Speech and playback settings](../../desktop/README.md#speech-and-playback)

## When nothing speaks

- If the voice test is silent, check **Settings → Sound → Output device** and volume. Jarvis skips playback when your chosen device is unavailable. Reconnect it or select **System default** and choose **Apply**.
- If the test plays but a session is silent, check listening status, any active pause, the assistant’s speech switch, its mode and the instruction file loaded by the new session. Open **Reliability** for recent deliveries.
- The DMG keeps your shell path unchanged. Use the bundled CLI to check the installed runtime.

```sh
CLI="/Applications/Jarvis Line.app/Contents/Resources/runtime/bin/jarvis-line"
"$CLI" status
"$CLI" integrations get --json
```

## Storage and removal

Settings and profiles live under `~/Library/Application Support/Jarvis Line/`. App-managed models are in its `Voices/Piper` and `Voices/Kokoro` directories. **Reliability → Review storage** estimates the space occupied by eligible old runtime files.

To remove a downloaded voice, choose another active voice first and open **Speech → Voice Library → Installed → Manage**. To remove the app, disconnect its hooks, stop listening and quit the manager. Move the app to Trash. This leaves settings and models in place. See [CLI cleanup](../../../docs/COMMANDS.md#uninstall) for optional app-managed data removal before deleting the bundle. A [separately installed Codex plugin](../../../docs/CODEX-PLUGIN.md#support-and-removal) has its own removal command.

## Build a DMG

The shipped interface and audio helper are Rust binaries built from [`apps/desktop`](../../desktop/README.md#development). This directory holds the app-bundle resources and packaging scripts.

With Xcode, stable Rust and PowerShell available, run these commands from the repository root on Apple silicon.

```sh
bash scripts/verify-macos-artifacts.sh
open apps/macos/JarvisLine/dist/JarvisLine-macOS.dmg
```

The script checks the mounted app. See [native runtime verification](../../../docs/RUST-RUNTIME.md) for model tests and dependency details.
