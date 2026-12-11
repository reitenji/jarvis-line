# Jarvis Line for macOS

The menu bar app speaks updates from Codex and includes the native CLI, session watcher and audio worker.

## Install or upgrade

[Download the Apple silicon DMG](https://github.com/reitenji/jarvis-line/releases/download/v1.0.0/JarvisLine-macOS.dmg) from the [official release](https://github.com/reitenji/jarvis-line/releases/tag/v1.0.0). Drag **Jarvis Line** into **Applications**, eject the disk, then open the installed copy. The app uses an ad-hoc signature and ships without Apple notarization.

**Upgrading:** stop the old runtime and quit the app first. Choose **Replace** if Finder asks. Do not uninstall or remove voice downloads: replacing the app leaves your configuration and models intact.

## Setup Assistant

The next desktop update also bundles the local Codex plugin with the app. Choose **Settings → General → Copy plugin setup** to copy the installation command for that copy of Jarvis Line. The published v1.0.0 app offers direct Codex hooks in its Setup Assistant. [Codex plugin installation](../../../docs/CODEX-PLUGIN.md#install-from-a-desktop-package)

On a fresh install the app offers setup. To run it later, open **Settings > General > Open Setup Assistant**.

1. **Choose the spoken language and voice.** System voice uses your installed Mac voice. The built-in English voices download only model files: about 64 MB for Piper or 354 MB for Kokoro. The speech engine is included. For another language, select a matching voice under **System Settings > Accessibility > Read & Speak**.
2. **Decide when to hear speech.** Choose finals only or commentary and finals. Permission and input-request alerts are optional.
3. **Connect Codex.** Select **Connect Codex** and **Play a voice test**, then apply the reviewed settings.
4. **Add the instructions.** Use **Copy Instructions** and paste the generated block into your project or global `AGENTS.md`. Review and trust the hooks in Codex, then open a new session. [Codex instructions](../../../docs/INSTRUCTIONS.md)

## Everyday controls

Use the waveform icon in the menu bar for runtime status, playback testing and start/stop controls. Open **Settings** for voice, volume, speech mode and updates. Use **Apply** to save changes or **Revert** to discard them. **Settings > General > Show in Dock** controls whether the app appears in the Dock.

## When nothing speaks

- **No sound from a voice test:** check the Mac's output device and volume, then the selected voice and its download status. Try System voice to distinguish a model problem from an output problem.
- **The test speaks, but Codex doesn't:** check that the watcher is running, the hooks are trusted, and the new session read the instruction block. In finals-only mode, silent progress updates are expected.
- **Need the CLI?** Installing the DMG does not add a shell command to your path. Run the copy inside the app to avoid testing an older CLI:

```sh
CLI="/Applications/Jarvis Line.app/Contents/Resources/runtime/bin/jarvis-line"
"$CLI" status
"$CLI" tts test --text "The voice is ready."
```

## Storage and removal

Settings and profiles live under `~/Library/Application Support/Jarvis Line/`. App-managed models are in its `Voices/Piper` and `Voices/Kokoro` directories. Custom models can live elsewhere.

| To remove | Use |
| --- | --- |
| Old runtime files and logs | **Settings > Diagnostics > Storage & Cleanup**. Review the estimate before choosing **Clean Now**. |
| One downloaded voice | Choose another active voice, then remove the download in **Settings > Voice**. |
| App-managed settings and voices | **Settings > General > Uninstall Jarvis Line**. Review the options. Moving the app to Trash alone keeps these files. A [separately installed plugin](../../../docs/CODEX-PLUGIN.md#support-and-removal) has its own removal command. |

## Build a DMG

For contributors, run these commands from the repository root:

```sh
bash scripts/verify-macos-artifacts.sh
open apps/macos/JarvisLine/dist/JarvisLine-macOS.dmg
```

This builds for the host architecture and checks the mounted app. See [native runtime verification](../../../docs/RUST-RUNTIME.md) for model tests and dependency details.
