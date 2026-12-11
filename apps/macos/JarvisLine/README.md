# Jarvis Line for macOS

The menu bar app speaks updates from Codex and includes the native CLI, session watcher and audio worker.

## Install or upgrade

[Download the Apple silicon DMG](https://github.com/reitenji/jarvis-line/releases/download/v1.1.0/JarvisLine-macOS.dmg) from the [v1.1.0 release](https://github.com/reitenji/jarvis-line/releases/tag/v1.1.0). Drag **Jarvis Line** into **Applications**, eject the disk, then open the installed copy. The app uses an ad-hoc signature and ships without Apple notarization.

When upgrading, stop the old runtime and quit the app first. Choose **Replace** if Finder asks. Replacing the app keeps your configuration and downloaded voices.

## Setup Assistant

On a fresh install the app offers setup. To run it later, open **Settings → General → Open Setup Assistant**.

1. **Choose a voice.** Use the installed Mac voice or download English Piper (about 64 MB) or Kokoro (about 354 MB) after reviewing the license. For another language, choose a matching voice in **System Settings → Accessibility → Read & Speak**.
2. **Connect Codex.** In quick setup, turn on **Connect Codex** to install the app’s direct hooks and start listening. Choose **Play a voice test** if you want a sample. To customize the spoken language, speech mode or instruction file, choose **Customize language, speech, or agent…** instead.
3. **Review and apply.** Choose **Copy Instructions** and paste the generated block into your project or global `AGENTS.md` if needed. Review and trust the two Jarvis commands in Codex `/hooks`, then open a new session. [Codex instructions](../../../docs/INSTRUCTIONS.md)

If you prefer the [bundled Codex plugin](../../../docs/CODEX-PLUGIN.md#install-from-a-desktop-package), leave the direct hooks off during setup. Choose **Settings → General → Copy plugin setup**, run the commands in Terminal and start listening from the menu bar. Existing direct connections can stay in place without installing the plugin.

## Everyday controls

Use the waveform icon in the menu bar to check listening status, test playback or start and stop listening. In **Settings → Speech**, choose completions only or progress and completions. You can also set quiet hours and adjust the final chime. **Settings → Voice** controls the speech engine and volume. Use **Apply** to save changes or **Revert** to discard them. **Settings → General → Show in Dock** controls whether the app appears in the Dock.

## When nothing speaks

- **No sound from a voice test?** Check the Mac’s output device and volume, then the selected voice and its download status. Try the system voice to isolate a model problem.
- **The test speaks, but Codex doesn’t?** Check that the watcher is running, the hooks are trusted and the new session read the instruction block. In completions-only mode, progress updates stay silent.
- **Need the CLI?** Installing the DMG leaves your shell path unchanged. Run the copy inside the app to avoid testing an older CLI.

```sh
CLI="/Applications/Jarvis Line.app/Contents/Resources/runtime/bin/jarvis-line"
"$CLI" status
"$CLI" tts test --text "The voice is ready."
```

## Storage and removal

Settings and profiles live under `~/Library/Application Support/Jarvis Line/`. App-managed models are in its `Voices/Piper` and `Voices/Kokoro` directories. Custom models can live elsewhere.

| To remove | Use |
| --- | --- |
| Old runtime files and logs | **Settings → Reliability → Storage & Cleanup**. Review the estimate before choosing **Clean Now**. |
| One downloaded voice | Choose another active voice, then remove the download in **Settings → Voice**. |
| App-managed settings and voices | **Settings → General → Uninstall Jarvis Line…**. Review the options. Moving the app to Trash alone keeps these files. A [separately installed plugin](../../../docs/CODEX-PLUGIN.md#support-and-removal) has its own removal command. |

## Build a DMG

To build and inspect the DMG, run these commands from the repository root.

```sh
bash scripts/verify-macos-artifacts.sh
open apps/macos/JarvisLine/dist/JarvisLine-macOS.dmg
```

This builds for the host architecture and checks the mounted app. See [native runtime verification](../../../docs/RUST-RUNTIME.md) for model tests and dependency details.
