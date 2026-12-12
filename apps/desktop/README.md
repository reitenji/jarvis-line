# Jarvis Line desktop

Windows x64 and Apple silicon Macs ship the same Rust application built with [GPUI](https://gpui.rs/). The v1.2.0 installer, portable archive and DMG include the speech runtime and an optional local Codex plugin marketplace.

[Windows setup](../windows/README.md) · [Mac setup](../macos/JarvisLine/README.md) · [Downloads and checksums](https://github.com/reitenji/jarvis-line/releases/tag/v1.2.0)

## First launch

**Setup Assistant** opens when the app finds no settings. Reopen it from **General → Setup Assistant**. Choose the language for spoken lines and a matching voice. The installed system voice works without downloading a model. English Piper and Kokoro require a separate license review before download.

Choose your startup actions. **Register direct Codex hooks**, **Start listening after setup** and **Play a voice test after setup** are separate choices. For a Claude Code session, leave the Codex connection off unless you plan to use both assistants. Choose **Review setup** and **Apply setup**.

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

Click the waveform beside the Windows clock or in the Mac menu bar to check the queue, test speech or control listening. Right-click for the native shortcut menu. Closing Settings leaves Jarvis available in the tray or menu bar. **Quit manager** closes the interface. Use **Stop listening** separately to stop the runtime.

- **General** shows the current voice and watcher. Control the taskbar or Dock icon here.
- **Speech** sets global speech, language, maximum length, quiet hours, attention alerts, and the completion chime and its volume.
- **Voice → Voice options** manages local downloads, fallback playback, system voices and Kokoro settings. **Test voice** uses saved settings.
- **Reliability** shows the watcher, worker, queue, recent deliveries, recovery actions and storage review.
- **Advanced** controls queue size, prefix handling and a custom speech executable. [Custom command guide](../../docs/recipes/tts-command.md)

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
cargo build --locked --manifest-path apps/desktop/Cargo.toml --bins
```

On macOS add `--features gpui_platform/runtime_shaders` to the Cargo build and test commands. A bare build expects the packaged layout. During development, `--runtime` accepts the absolute path to a compatible packaged CLI. It uses the account’s actual settings, hooks and voice models.

For an isolated visual check, build the `JarvisLine` binary with `--features visual-tests`, then run it with `--render-fixtures <new-directory>`. The renderer draws sample data into hidden GPUI windows without running setup or accessing a live profile.

See [native build verification](../../docs/RUST-RUNTIME.md#verify-a-build) for packaging and runtime checks.
