# Jarvis Line desktop preview

This is a development build of the shared [GPUI](https://gpui.rs/) interface for Codex on Windows x64 and Apple silicon. The settings window, setup flow, notification panel and Mac audio helper are written in Rust. The current stable downloads still use the existing macOS and Windows managers.

## Try a packaged build

The **GPUI desktop preview** workflow creates a ZIP and SHA-256 checksum per platform as short-lived GitHub Actions artifacts. It does not publish a release. Verify the checksum and extract the entire ZIP. Open `JarvisLine.exe` on Windows or `Jarvis Line Preview.app` on macOS. The Mac preview is ad hoc signed. For a notification-area launch, pass `--tray` to the executable.

The preview uses the bundled native runtime and the same local settings, hooks and voice models as your stable installation. Use a separate OS account for testing or quit the other manager first. Review every setup choice before applying. No extra Codex plugin is required for an existing direct hook connection.

- Left-click the tray or menu bar icon to see the voice, queue and listening controls. Right-click it for the native menu.
- Close Settings to keep the manager in the background. Use **Quit manager** to exit the UI.
- **Updates** reports the desktop version, bundled runtime version and latest public release separately. Installation remains manual.
- The shared UI is English. The speech language can be configured independently.

## Development

Use current stable Rust, the Windows SDK with MSVC on Windows, or Xcode on Apple silicon. Run from the repository root.

```sh
cargo fmt --manifest-path apps/desktop/Cargo.toml --check
cargo test --locked --manifest-path apps/desktop/Cargo.toml
cargo build --locked --manifest-path apps/desktop/Cargo.toml --bins
```

On macOS add `--features gpui_platform/runtime_shaders` to the Cargo build and test commands to compile the embedded Metal shaders at runtime. A bare Cargo build needs the packaged directory layout for the CLI, voice libraries and Codex marketplace. The hosted workflow stages these dependencies and checks the extracted package.

For a visual check, build the `JarvisLine` binary with `--features visual-tests`, then run that binary with `--render-fixtures <new-directory>`. The renderer uses sample data and hidden GPUI windows. It does not run setup or access a live Codex profile.

## Before a stable rollout

Exercise notification-area and menu bar actions, multiple monitors, keyboard and assistive technology, real audio, upgrade and uninstall paths on each supported system. Verify the transition from the existing installer and Mac bundle before replacing them. The development version identifies this preview only.
