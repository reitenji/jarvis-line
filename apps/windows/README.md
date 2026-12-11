# Jarvis Line for Windows

Extract the entire Windows x64 ZIP to a permanent folder and open **JarvisLine.exe**. The manager launches the Rust CLI in the adjacent `bin` folder. Windows systems with Turkish display or regional settings show Turkish controls. Other systems show English controls.

An installation can add a UTF-8 `desktop.json` next to `JarvisLine.exe`. For example, `{"ui_language":"en","first_run_piper":true}` opens the English interface and offers to install the English Piper voice when there are no saved speech settings. Accepting the model license downloads and verifies the voice and starts listening. The manager reuses saved settings on later launches. Use `"tr"` for Turkish controls.

1. In **Voice**, choose the backend and spoken language. Select **Save settings**, then **Test voice**. Windows voice uses your installed default speech voice. Piper and Kokoro offer guided English model downloads after you accept the model license. Use **Speech** to choose which updates to hear.
2. In **Codex**, select **Connect Codex**. Review and trust the registered hooks in Codex. Select **Copy instructions**, paste the block into your project or global `AGENTS.md`, and open a new Codex session.
3. In **General**, select **Start listening** and give Codex a short task. This page shows the saved voice, watcher, worker and queue. **Refresh** reloads the saved settings and runtime status. Closing the manager leaves the running watcher available for future sessions. Use **Stop listening** to stop it and **Disconnect Codex** to remove this installation’s hooks.

Hooks reference the absolute installation path. Disconnect and stop listening before moving the folder. Reconnect from the new location.

## Build

On a Windows x64 Rust development machine, run this command from the repository root to produce the complete ZIP under `dist`.

```powershell
cargo run --locked --manifest-path tools/package/Cargo.toml -- package
```

For desktop-only development, run the commands below and place the resulting `JarvisLine.exe` in the root of an extracted Windows runtime archive. The desktop needs the Windows resource compiler supplied by the MSVC Windows SDK or MinGW-w64 toolchain.

```powershell
cargo test --locked --manifest-path apps/windows/Cargo.toml
cargo build --locked --release --manifest-path apps/windows/Cargo.toml
```
