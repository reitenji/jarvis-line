# Jarvis Line for macOS

The menu bar app includes the native CLI, watcher and audio worker. You don't need to build anything to use it.

## Install or upgrade

[Download the Apple silicon DMG](https://github.com/reitenji/jarvis-line/releases/download/v0.1.1/JarvisLine-macOS.dmg) from the [official release](https://github.com/reitenji/jarvis-line/releases/tag/v0.1.1). Drag **Jarvis Line** into **Applications**, eject the disk, then open the installed copy. The preview is ad-hoc signed, not Apple-notarized.

**Upgrading:** stop the old runtime and quit the app first. Choose **Replace** if Finder asks. Do not uninstall or remove voice downloads: replacing the app leaves your configuration and models intact.

## Setup Assistant

On a fresh install the app offers setup. To run it later, open **Settings > General > Open Setup Assistant**.

1. **Choose the spoken language and voice.** System voice uses your installed Mac voice. The built-in English voices download only model files: about 64 MB for Piper or 354 MB for Kokoro. The speech engine is included. For another language, select a matching voice under **System Settings > Accessibility > Read & Speak**.
2. **Decide when to hear speech.** Choose finals only or commentary and finals. Permission and input-request alerts are optional.
3. **Connect an agent.** Quick setup configures the voice only unless you select **Connect Codex**. Select **Play a voice test** and apply the reviewed settings.
4. **Add the instructions.** Use **Copy Instructions** and paste the generated block into the project or global file your agent reads. The Setup Assistant never edits agent Markdown. For Codex, review and trust the hooks and open a new session. See [agent instructions](../../../docs/INSTRUCTIONS.md) for other targets.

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
