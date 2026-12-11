# Jarvis Line for Windows

Jarvis Line for Windows speaks Codex updates from the notification area. The x64 installer and portable ZIP include the desktop app and native runtime, both at version 1.0.0. [Download the Windows packages](https://github.com/reitenji/jarvis-line/releases/tag/v1.0.0)

Run **JarvisLine-Windows-x64-Setup.msi** to install Jarvis Line for your Windows account. Open it from Start or the desktop. Windows Settings → Apps → Installed apps includes its uninstaller.

For portable use, extract **JarvisLine-windows-x86_64.zip** and open **JarvisLine.exe**. Keep its adjacent folders together. Both packages use your Windows account's Codex settings and cached voices. On another machine the English Piper model downloads on first setup after license approval.

The Setup Assistant opens once when there are no saved settings. Choose **Quick start with English Piper**, use the installed Windows voice offline, or customize the language, voice, speech mode and agent. Review the actions before applying. A missing Piper model downloads after you accept its license. You can start listening, play a sample, or register direct Codex hooks during setup. Leave direct hooks off when using the Codex plugin. The assistant gives you the instructions to paste into the selected global or project file.

Return to **General → Open Setup Assistant** to review an existing configuration. **Show in taskbar** controls the settings window while it is open. Closing or minimizing it still leaves Jarvis in the notification area. **Uninstall Jarvis Line…** opens Windows Installer for an installed copy or the extracted folder for a portable copy. The default keeps shared settings and voices. Optional account-wide cleanup lists eligible and retained items before asking for separate confirmation.

The packaged `desktop.json` beside `JarvisLine.exe` uses `{"ui_language":"en","first_run_piper":true}` for English controls and the initial Piper selection. Use `"tr"` for Turkish controls. Saved voice and language settings take precedence when you reopen the manager.

1. In **Voice**, select a backend, adjust the volume and apply your changes. Play a voice test to hear the result. Piper and Kokoro offer English model downloads after license approval. Use **Speech** to choose which updates to hear and whether to play a completion chime. Refreshing the status preserves your pending edits.
2. In **Advanced**, select **Connect Codex**. Review the two Jarvis hooks in Codex. Select **Copy instructions**, paste the block into your project or global `AGENTS.md`, and open a new Codex session.
3. Open the quick panel from the notification area, start listening and give Codex a short task. **Reliability** shows the watcher, audio worker, queue and most recent delivery. Use **Stop** to stop listening and **Disconnect Codex** to remove this installation’s hooks.

Hooks reference the absolute installation path. Disconnect and stop listening before moving the folder. Reconnect from the new location.

Left-click the icon beside the clock to open the quick panel. It shows the active voice, listening status, queue and attention alerts. Select **Settings** to open the full window. Right-click the icon for the Windows shortcut menu. The yellow and red window buttons hide Settings in the tray. Green toggles maximized size. **Quit manager** exits the desktop manager.

## Next desktop update

The following controls are in the 1.1.0 development build. Launch `JarvisLine.exe --tray` to start it in the notification area without opening Settings.

- **General** opens the Setup Assistant. Review the selected voice and speech settings, where to put the Codex instructions and whether to install hooks or start listening.
- **Speech** sets the spoken language, length and quiet hours. Its main switch remembers the selected speak mode. Voice volume and final-chime volume have separate controls.
- **Advanced** sets the queue size and whether to speak updates without a Jarvis prefix. To set up a custom voice, choose an executable and edit its JSON arguments. An argument containing `{text}` receives the spoken text, and `{text_json}` receives its JSON string representation. Select **Custom voice** in Voice and apply the changes.
- **Codex** contains **Connect Codex**, **Copy instructions** and **Copy plugin setup**. The MSI and portable ZIP include the local marketplace. Copy the plugin command, run it in PowerShell and review the hooks in Codex. [Codex plugin setup](../../docs/CODEX-PLUGIN.md#install-from-a-desktop-package)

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
