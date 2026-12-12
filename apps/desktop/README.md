# Jarvis Line desktop

Windows x64 and Apple silicon Macs ship the same Rust application built with [GPUI](https://gpui.rs/). The v1.2.0 installer, portable archive and DMG include the speech runtime and an optional local Codex plugin marketplace.

[Windows setup](../windows/README.md) · [Mac setup](../macos/JarvisLine/README.md) · [Downloads and checksums](https://github.com/reitenji/jarvis-line/releases/tag/v1.2.0)

## First launch

**Setup Assistant** opens when the app finds no settings. Reopen it from **General → Setup Assistant**. Choose the language for spoken lines and a matching voice. The installed system voice works without downloading a model. English Piper and Kokoro require a separate license review before download.

Choose startup actions separately. **Start listening after setup** and **Play a voice test after setup** both start off. Choose **Review setup** and **Apply setup**. On v1.2.0, connect Claude Code from **Integrations** after setup.

In development builds, **Setup Assistant → Assistant** also lets you choose which instructions to copy. Select Codex for `AGENTS.md` or Claude Code for `CLAUDE.md`. The scope tells you where to paste the instructions. Jarvis leaves existing instruction files alone.

- Keep **Register direct Codex hooks** off if you use the Codex plugin.
- **Connect Claude Code** asks for confirmation before registering hooks for your account and enabling speech from local Claude Code sessions. This applies across projects even if you picked project instructions.
- Switching assistants clears the pending hook choices. Leave both off to keep existing registrations unchanged. After setup, use **Integrations** to connect another assistant.

## Integrations

Open **Integrations**. Each assistant has a separate connection and three speech controls.

| Control | What it changes |
| --- | --- |
| **Connect** or **Disconnect** | Register or remove the assistant’s direct hooks. Connecting Claude Code also enables it. Disconnecting Claude Code disables its transcript speech. |
| **Speak updates** | Enable or mute this assistant while keeping its hooks installed. Claude Code starts disabled. |
| **Speak mode** | Inherit the global setting, hear completions only, follow progress and completions, or switch this assistant off. Global mute and global **Off** take precedence. |
| **Include subagents** | Speak eligible updates from delegated sessions. Both assistants start with this off. |
| **Copy instructions** | Copy a spoken-line block to paste into the assistant’s project or global instruction file. |

Use **Apply** to save edited controls. Jarvis asks for confirmation before enabling Claude Code. **Refresh** reads the latest settings. If a saved value conflicts with your edit, review the fresh values with **Revert** and apply the desired change again.

- **Codex** uses [`AGENTS.md`](../../docs/INSTRUCTIONS.md). Review the Jarvis commands in Codex under `/hooks`. If you already use the [Codex plugin](../../docs/CODEX-PLUGIN.md), keep a single handler per event. **Copy plugin setup** gives you the commands for your package.
- **Claude Code** uses [`CLAUDE.md`](../../docs/CLAUDE-CODE.md). Choose **Connect** and confirm the registration. Start a new local session after changing hooks or instructions.

## Everyday controls

Click the Jarvis Line icon beside the Windows clock or the waveform in the Mac menu bar to check the queue, test speech or control listening. Right-click for the native shortcut menu. Closing Settings leaves Jarvis available in the tray or menu bar. **Quit manager** closes the interface. Use **Stop listening** separately to stop the runtime.

- **General** shows the current voice and watcher. Control the taskbar or Dock icon here.
- **Speech** sets global speech, language, maximum length, quiet hours, attention alerts, and the completion chime and its volume.
- **Voice → Voice options** manages local downloads, fallback playback, system voices and Kokoro settings. **Test voice** uses saved settings.
- **Reliability** shows the watcher, worker, queue, recent deliveries, recovery actions and storage review.
- **Advanced** controls queue size, prefix handling and a custom speech executable. [Custom command guide](../../docs/recipes/tts-command.md)

## Version 1.3.0 preview

The following controls are in development for Windows and macOS. Upgrading keeps existing profiles. New rules start off, audio follows the system output and the theme follows system appearance.

| Where | What you can do |
| --- | --- |
| Tray or menu bar | Pause all speech for 15, 30 or 60 minutes. **Resume** skips messages that arrived during the pause. The waveform moves while a voice is playing. |
| Speech → Focus | **Full screen** uses the foreground window size to detect full-screen apps, including games and video. **Always** keeps game mode on. Both allow only attention alerts you already enabled. |
| Speech → Skip repeated lines | Suppress a repeated line from the same session for 5, 15, 30 or 60 seconds after successful playback. Another session can still say the same thing. |
| Speech → Projects | Add a folder, then click the mode and volume to cycle through the choices. The most specific matching folder wins. A disabled assistant, disabled subagent updates, a stricter assistant mode or quiet hours still take precedence. A project volume of zero silences that project. |
| Voice → Output and assistant voices | Choose a device for Jarvis only. If it disappears, reconnect it or choose **System default**. External players that manage their own routing require the default route. |
| Voice → Codex or Claude Code | Choose a trusted local Piper model with its matching `.onnx.json` sidecar. This overrides the engine for that assistant. **Reset** returns to the shared voice. Review each model’s license before use. |
| Reliability | See why a line played or was skipped. Earlier entries can lack the new details. |
| Advanced → Desktop | Preview Light, Dark or System. Apply to save, or Revert to restore your previous choice. |

Press **Ctrl + Alt + J** on Windows or **Command + Option + J** on Mac while the manager is running to stop current and pending speech. Listening continues. This leaves an existing pause in place. If the shortcut is in use, choose **Stop speaking** from the native tray menu. External commands may manage their own volume or playback.

**Advanced → Portable settings** exports the current form to a new JSON file. It includes speech preferences, volumes, quiet hours, appearance, game mode, repeat filtering and maintenance. Import stages those preferences until you choose **Apply**. It leaves model and project paths, devices, engines, custom commands, assistant registrations, timers and history on the original machine. Keep the new file under 64 KiB.

The portable Windows and Mac updater keeps the previous copy while checking for an early exit from the replacement. If launch fails it attempts to restore the previous state. Windows Installer handles its own transaction. A later failure still requires manual recovery.

## Keyboard controls in development builds

Use Ctrl on Windows and Command on Mac. These shortcuts work inside Settings.

| Keys | Action |
| --- | --- |
| Ctrl / Command + 1 through 7 | Open General, Speech, Voice, Updates, Reliability, Advanced or Integrations in sidebar order. |
| Ctrl / Command + S | Apply changes on the current page. Required confirmations still appear. |
| Ctrl / Command + R | Refresh the current page. |
| Ctrl / Command + W | Close Settings and keep Jarvis available. |
| Tab or Shift + Tab | Move forward or backward through controls. |
| Page Up, Page Down, Home or End | Scroll the page or move through the open list. |
| Up or Down, then Enter or Space | Preview a choice and accept it. Use Escape to leave the saved choice unchanged. |

## Updates

Choose **Updates → Check now** to check the stable GitHub release. The screen distinguishes the installed desktop, bundled speech runtime and public release. Automatic checks follow the interval you select. For a newer stable release, choose **Install update…**, review the target version and select **Download and install**.

Jarvis checks the selected release, package name, size and SHA-256 digest from GitHub. If verification fails, leave the installed copy in place and check the [release assets](https://github.com/reitenji/jarvis-line/releases). After verification, listening pauses. Follow the steps for your package.

| Package | After confirmation |
| --- | --- |
| Windows installer | Complete the interactive MSI wizard. Reopen Jarvis Line from Start. |
| Windows portable ZIP | Jarvis opens the new copy from a separate folder beside the old one. Keep the old folder until you check the new copy. Disconnect direct hooks from the old copy before reconnecting them in the new one. Update any plugin path pointing to the old folder. |
| macOS DMG | Jarvis stages and checks the replacement, swaps the application bundle and reopens it. The Applications folder must be writable. |

Check **General** and select **Start listening** if stopped. Settings and downloaded models live outside the application package. Keep only one desktop manager running for the same user account.

## Development

The shipped UI is in `apps/desktop/src`. The older Win32 and SwiftUI interfaces remain in the platform directories as legacy source. Those directories also contain active installer or app-bundle resources.

Use stable Rust and the Windows SDK with MSVC on Windows, or Xcode on Apple silicon. Run from the repository root.

```sh
cargo fmt --manifest-path apps/desktop/Cargo.toml --check
cargo test --locked --manifest-path apps/desktop/Cargo.toml
cargo test --locked --manifest-path apps/desktop/Cargo.toml --features visual-tests --bin JarvisLine -- keyboard_tests
cargo build --locked --manifest-path apps/desktop/Cargo.toml --bins
```

On macOS add `--features gpui_platform/runtime_shaders` to the Cargo build and test commands. A bare build expects the packaged layout. During development, `--runtime` accepts the absolute path to a compatible packaged CLI. It uses the account’s actual settings, hooks and voice models.

For an isolated visual check, build the `JarvisLine` binary with `--features visual-tests`, then run it with `--render-fixtures <new-directory>`. Append `--compact` to check a 640 × 440 Settings window and a 302 × 390 quick panel. Append `--claude` to preview the Claude Code setup steps. The renderer draws sample data into hidden GPUI windows without running setup or accessing a live profile.

See [native build verification](../../docs/RUST-RUNTIME.md#verify-a-build) for packaging and runtime checks.
