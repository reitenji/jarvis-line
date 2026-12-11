# Jarvis Line for Windows

Jarvis Line for Windows speaks Codex updates from the notification area. The x64 installer and portable ZIP include the desktop app and native runtime, both at version 1.0.0. [Download the Windows packages](https://github.com/reitenji/jarvis-line/releases/tag/v1.0.0)

Run **JarvisLine-Windows-x64-Setup.msi** to install Jarvis Line for your Windows account. Open it from Start or the desktop. Windows Settings → Apps → Installed apps includes its uninstaller.

For portable use, extract **JarvisLine-windows-x86_64.zip** and open **JarvisLine.exe**. Keep its adjacent folders together. Both packages use your Windows account's Codex settings and cached voices. On another machine the English Piper model downloads on first setup after license approval.

An installation can add a UTF-8 `desktop.json` next to `JarvisLine.exe`. For example, `{"ui_language":"en","first_run_piper":true}` opens the English interface and offers to install the English Piper voice when there are no saved speech settings. Accepting the model license downloads and verifies the voice and starts listening. The manager reuses saved settings on later launches. Use `"tr"` for Turkish controls.

1. In **Voice**, select a backend, adjust the volume and apply your changes. Play a voice test to hear the result. Piper and Kokoro offer English model downloads after license approval. Use **Speech** to choose which updates to hear and whether to play a completion chime. Refreshing the status preserves your pending edits.
2. In **Advanced**, select **Connect Codex**. Review the two Jarvis hooks in Codex. Select **Copy instructions**, paste the block into your project or global `AGENTS.md`, and open a new Codex session.
3. Open the quick panel from the notification area, start listening and give Codex a short task. **Reliability** shows the watcher, audio worker, queue and most recent delivery. Use **Stop** to stop listening and **Disconnect Codex** to remove this installation’s hooks.

Hooks reference the absolute installation path. Disconnect and stop listening before moving the folder. Reconnect from the new location.

The update after v1.0.0 also supports the same optional Codex plugin used on Mac. Choose one owner for each event. If the app already handles the hooks, it can keep doing so. [Codex plugin setup](../../docs/CODEX-PLUGIN.md)

Left-click the icon beside the clock to open the quick panel. It shows the active voice, listening status, queue and attention alerts. Select **Settings** to open the full window. Right-click the icon for the Windows shortcut menu. The yellow and red window buttons hide Settings in the tray. Green toggles maximized size. **Quit manager** exits the desktop manager.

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
