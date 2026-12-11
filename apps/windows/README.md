# Jarvis Line for Windows

Jarvis Line reads Codex updates aloud while you work. The Windows x64 app, native runtime and optional Codex plugin share version 1.1.0.

[Download the installer](https://github.com/reitenji/jarvis-line/releases/download/v1.1.0/JarvisLine-Windows-x64-Setup.msi) · [Download the portable ZIP](https://github.com/reitenji/jarvis-line/releases/download/v1.1.0/JarvisLine-windows-x86_64.zip) · [Release notes and checksums](https://github.com/reitenji/jarvis-line/releases/tag/v1.1.0)

## Install or upgrade

- **Installer** — Run the MSI for your Windows account. Open Jarvis Line from Start or the desktop.
- **Portable ZIP** — Extract the entire archive and open `JarvisLine.exe`. Keep its adjacent folders together.
- **Upgrading** — Stop listening and choose **Quit manager** before running the new MSI or replacing the extracted folder. Both packages use the same account settings and downloaded voices. If you move a portable copy, disconnect any direct hooks before moving it and reconnect them from the new location.

## Hear your first Codex update

The Setup Assistant opens on a normal first launch with no saved settings. Reopen it any time from **General → Open Setup Assistant**.

1. Choose **Quick start with English Piper**, **Use the installed Windows voice** for offline setup, or **Customize…** to choose a language, speech mode and instruction file. Quick start uses your global `AGENTS.md`.
2. For a direct connection, turn on **Install or refresh direct Codex hooks**. If you prefer the [bundled plugin](../../docs/CODEX-PLUGIN.md#install-from-a-desktop-package), leave direct hooks off and follow the plugin instructions after setup.
3. Choose **Start listening after setup** and optionally **Play a voice test after setup**. Review your choices and select **Apply**. A missing Piper or Kokoro model downloads after you approve its license.
4. Choose **Copy instructions** and paste the block into the indicated `AGENTS.md` if needed. Review the two Jarvis commands in Codex `/hooks`, trust the ones you intend to use and start a new session.

## Desktop controls

Left-click the icon beside the clock to see the voice, listening status, queue and attention alerts. Choose **Settings** for the full window. Right-click for the Windows shortcut menu. Yellow and red hide Settings in the notification area. Green toggles maximized size. To start directly in the notification area, run `JarvisLine.exe --tray`.

- **General** lets you test the voice, start or stop listening, reopen setup and choose **Show in taskbar** for the open settings window.
- **Speech** controls which updates you hear, the spoken language, length, quiet hours, attention alerts and final chime. You can mute speech without changing your mode.
- **Voice** controls the engine and voice volume independently of the chime. Choose **Voice options & downloads…** for local models, fallback playback and Windows voice settings.
- **Updates → Check now** compares your version with the latest GitHub release. You can schedule automatic checks. **View releases** opens GitHub so you can download the MSI or portable ZIP. Jarvis Line does not install updates automatically.
- **Reliability** shows the watcher, audio worker and queue. Open **Reliability Center** for delivery history, recovery actions and logs. **Review storage** estimates the space you can reclaim.
- **Advanced** sets the queue size and whether to speak updates without a Jarvis prefix. For a custom voice, choose an executable and edit its JSON arguments. Use `{text}` for the spoken text or `{text_json}` for its JSON string representation. Select **Voice → Custom voice** and apply your changes.
- **Codex** contains **Connect Codex**, **Copy instructions** and **Copy plugin setup**. Use **Disconnect Codex** to remove the app’s direct hooks.

Choose **Apply** to save changes across pages or **Revert** to discard them. Refreshing status keeps pending edits.

The packaged `desktop.json` beside `JarvisLine.exe` uses `{"ui_language":"en","first_run_piper":true}`. Set `ui_language` to `"tr"` for Turkish controls. Saved voice and language settings take precedence when you reopen the manager.

## Remove Jarvis Line

**General → Uninstall Jarvis Line…** opens Windows Installer for an installed copy or the extracted folder for a portable copy. The default keeps shared settings and voices. Optional account-wide cleanup lists eligible and retained items before asking for separate confirmation. A [separately installed plugin](../../docs/CODEX-PLUGIN.md#support-and-removal) has its own removal command.

## Build

On a Windows x64 Rust development machine, run this command from the repository root to produce the complete ZIP under `dist`.

```powershell
cargo run --locked --manifest-path tools/package/Cargo.toml -- package
```

With WiX Toolset 3.14 installed, build the per-user Windows Installer package from that ZIP.

~~~powershell
.\apps\windows\installer\build.ps1 -PortableZip .\dist\JarvisLine-windows-x86_64.zip -OutputDirectory .\dist
~~~

For desktop-only development, run the commands below and place the resulting `JarvisLine.exe` in the root of an extracted Windows runtime archive. The desktop needs the Windows resource compiler supplied by the MSVC Windows SDK or MinGW-w64 toolchain.

```powershell
cargo test --locked --manifest-path apps/windows/Cargo.toml
cargo build --locked --release --manifest-path apps/windows/Cargo.toml
```
