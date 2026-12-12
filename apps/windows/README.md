# Jarvis Line for Windows

Listen to Codex or Claude Code from the Windows notification area. Version 1.2.0 ships the [shared Rust and GPUI desktop](../desktop/README.md) for Windows x64.

[Download the MSI](https://github.com/reitenji/jarvis-line/releases/download/v1.2.0/JarvisLine-Windows-x64-Setup.msi) · [Download the portable ZIP](https://github.com/reitenji/jarvis-line/releases/download/v1.2.0/JarvisLine-windows-x86_64.zip) · [Release notes and checksums](https://github.com/reitenji/jarvis-line/releases/tag/v1.2.0)

## Install or upgrade

- **Installer** — Run the MSI for your Windows account and open Jarvis Line from Start.
- **Portable ZIP** — When moving between folders, disconnect direct hooks from the previous copy before connecting the new one. Extract the entire archive and open `JarvisLine.exe`. Leave the adjacent folders together.
- **Updating from 1.1.0** — Stop listening and choose **Quit manager** before running the new MSI or extracting the new ZIP into a separate folder. Both packages keep the same per-user settings and downloaded voices.
- **Updating from 1.2.0** — Open **Updates → Check now**. Confirm a newer release to have Jarvis verify its package. Complete the MSI wizard and reopen the app, or let Jarvis launch the new portable copy in a separate folder. Resume listening from **General**. [Update details](../desktop/README.md#updates)

When a portable installation moves, disconnect direct hooks pointing at the old copy and reconnect them from the new one. Check any [plugin runtime override](../../docs/CODEX-PLUGIN.md#connect-the-runtime) as well.

## Hear your first update

1. **General → Setup Assistant** lets you choose an installed Windows voice or a local English voice. Piper and Kokoro download after license approval. Select **Start listening after setup**, review your choices and select **Apply setup**.
2. Open **Integrations**. For **Codex**, choose **Connect** if needed and review both commands in Codex under `/hooks`. The [optional Codex plugin](../../docs/CODEX-PLUGIN.md) is a separate way to connect. For **Claude Code**, choose **Connect** and confirm the opt-in.
3. Choose **Copy instructions** in the matching section. Paste the block into `AGENTS.md` for Codex or `CLAUDE.md` for Claude Code. Start a new local session.

## Desktop controls

Left-click the Jarvis Line icon beside the clock for the quick panel. Right-click for the Windows shortcut menu. Yellow and red hide Settings in the notification area. Green toggles maximized size. To launch directly in the notification area, run `JarvisLine.exe --tray`. **General → Show in taskbar** controls the taskbar button for the open window.

Use **Speech** for global controls and **Integrations** to set each assistant’s speech mode and **Include subagents** independently. Subagent speech defaults to off. **Voice → Voice options** manages models and fallback playback. **Reliability** shows deliveries, queue recovery actions and storage. [All desktop controls](../desktop/README.md#everyday-controls)

### 1.3.0 preview

Use **Ctrl + Alt + J** to stop speaking while the manager is running. Right-click the tray icon to pause or resume. **Speech → Focus** can limit full-screen interruptions to enabled attention alerts. Set the playback device and assistant voices under **Voice**. [See preview controls and limits](../desktop/README.md#version-130-preview)

## Remove Jarvis Line

Disconnect any direct hooks you installed. Stop listening and choose **Quit manager**. For an MSI installation, uninstall Jarvis Line in Windows Settings under **Apps → Installed apps**. For a portable copy, remove its extracted folder. Account settings and downloaded voices live separately. You can remove eligible voice downloads in **Voice → Voice options** before uninstalling. A [separately installed Codex plugin](../../docs/CODEX-PLUGIN.md#support-and-removal) has its own removal command.

## Build

The active desktop source is in [`apps/desktop`](../desktop/README.md#development). The Win32 interface under `apps/windows/src` is legacy source. The Windows installer still uses `apps/windows/installer`.

On Windows x64, build the complete ZIP from the repository root. With WiX Toolset 3.14 installed, use that ZIP to build the per-user MSI.

```powershell
cargo run --locked --manifest-path tools/package/Cargo.toml -- package
.\apps\windows\installer\build.ps1 -PortableZip .\dist\JarvisLine-windows-x86_64.zip -OutputDirectory .\dist
```
