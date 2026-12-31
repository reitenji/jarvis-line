# Jarvis Line desktop

Windows x64 and Apple silicon Macs ship the same Rust application built with [GPUI](https://gpui.rs/). The Windows v1.4.0 installer and portable archive and Mac v1.5.0 DMG include the speech runtime and an optional local Codex plugin marketplace.

[Windows setup](../windows/README.md) · [Mac setup](../macos/JarvisLine/README.md) · [Downloads and checksums](../../README.md#downloads-and-guides)

## First launch

These steps describe Mac v1.5.0 and Windows development builds. For the [v1.4.0 downloads](../../README.md#released-v140), use **General**, **Speech**, **Integrations** and **Reliability** for tasks now under **Overview**, **Assistants**, **Settings** and **Activity**. Linux uses the [CLI](../../docs/COMMANDS.md).

**Setup Assistant** opens when there are no settings. Reopen it from **Overview → Set up…**.

1. Pick an assistant, spoken language and voice. An installed system voice needs no download. Downloading English Piper or Kokoro requires a license review.
2. **Start listening after setup** is off by default. On a new Mac setup, leave it off to keep listening stopped until you explicitly start it. Reopening setup preserves an existing listener choice. **Waiting for session** means an authorized session can start listening. **Review a sample after setup** opens the sample text. Playback requires **Play sample**.
3. First setup proposes direct hooks for the selected assistant and **Automatic** instructions for Codex or Claude Code. If you already use the Codex plugin, turn off **Register direct Codex hooks** under **Advanced settings**. Choose **Review setup** to check account access and **Show instructions** to review the text when available.
4. Choose **Apply setup**. **Voice saved** confirms the selection. Review commands under `/hooks` in Codex or check Claude Code’s prompts. Approve only commands you trust. For manual instructions, including Antigravity on Mac, copy the block to the indicated file.
5. When ready for live updates, check **Overview** and choose **Start listening** if stopped. In your current local chat, try “What’s 2 + 2? Include the answer in your spoken summary.” Listen for the answer once. Settings can stay closed.

On **Connect your session** or the saved assistant tab under **Assistants**, **Playback completed** means the player finished a marked final summary from that assistant. A sample, permission alert or unmarked reply cannot confirm delivery. Another chat with the same assistant can produce this status. Check **Activity** for recent outcomes and listen for the words you requested. Only you can confirm you heard them.

Reopening setup preserves your instruction preference and leaves connection and startup changes unselected. You can add another assistant in **Assistants**. Hook registration applies to the account, including when manual instructions use a project folder. Setup never edits instruction files.

In v1.4.0, select **Start listening after setup** explicitly, connect your assistant and copy its instructions.

## Integrations

| Where | Scope |
| --- | --- |
| **Assistants** | Pick one assistant. The voice, style and instructions follow the language. Connection, speech, volume, spoken length, announcements and event choices apply to that assistant across languages. |
| **Settings** | Shared audio, device, focus and project rules. **Manual voice → Edit defaults** shows fallback values. On Mac, the details identify assistants that still use each saved default. Project rules can override volume. |

| Control | What it changes |
| --- | --- |
| **Connect** or **Disconnect** | Register or remove the assistant’s direct hooks. Connecting Claude Code also enables it. Disconnecting Claude Code disables its transcript speech. |
| **Check approval** | Read the current Codex approval status. Review changed or untrusted commands yourself in `/hooks`, then choose **Check again**. |
| **Start listening** or **Stop listening** | Control playback and automatic instructions. Stopping keeps hooks registered and prevents a new chat from restarting the listener. Starting again skips replies from the stopped interval. |
| **Assistants → [assistant] → Speech switch** | Enable or mute this assistant while keeping its hooks installed. Claude Code starts disabled. |
| **Assistants → When Codex speaks** (or the selected assistant) | Select progress and final summaries independently. Codex and Claude Code also have separate switches for permissions and questions. |
| **Assistants → Include subagents** | Allow eligible updates from this assistant’s delegated sessions. |
| **Assistants → View instructions** | Review this assistant’s instructions and choose how to deliver them. **Details** shows hook registration and the last session and playback times when available. |

Check **Unsaved** before applying. **Apply** saves a single target. **Apply all** saves the listed targets together. The speech switch and voice settings save together. Connect and disconnect require a separate confirmation. Jarvis asks for confirmation before enabling Claude Code. **Refresh** reads the latest settings. If a saved value conflicts with your edit, review the fresh values with **Revert** and apply the desired change again.

- **Codex** can use [automatic or manual instructions](../../docs/INSTRUCTIONS.md). Review the Jarvis commands in Codex under `/hooks`. If you already use the [Codex plugin](../../docs/CODEX-PLUGIN.md), keep a single handler per event. **Copy plugin setup** gives you the commands for your package.
- **Claude Code** supports [both instruction modes](../../docs/CLAUDE-CODE.md). Choose **Connect** and confirm the registration. Hook changes may need a session restart.

## Everyday controls

If **Listening · speech off** appears, open **Settings** and turn on **Audio enabled**. Review pending changes before applying.

**Test voice…** opens the exact sample, voice, language and output. Edit one line of up to 160 characters, then choose **Play sample**. On Mac, reopen the preview if the saved assistant voice, language, volume or output changes before playback. The app discards the test text. A preview neither enables assistant updates nor starts the listener. With **Settings → Audio enabled** off, **View sample** only shows the text. Turning speech on and choosing **Apply** also permits any enabled live updates. Check each assistant’s speech switch first if you want only a manual preview.

Use **Copy error** to copy a known message and its error code when available. For an unfamiliar runtime error, **Copy details** shares only the page, version and a generic failure description.

Click the Jarvis Line icon beside the Windows clock or in the Mac menu bar to check the queue, test speech or control listening. Right-click for the native shortcut menu. Closing Settings leaves Jarvis available when the tray or menu bar icon is present. **Quit manager** closes the interface. Use **Stop listening** separately to stop the runtime.

- **Overview** shows the listener and saved assistants. **Mute all** pauses speech for 15, 30 or 60 minutes without changing assistant choices.
- **Assistants** opens an [assistant tab](#assistant-profiles) with its own voice, volume, delivery settings and instructions.
- **Settings** contains the master switch, output device, quiet hours, project limits and manual playback defaults. On Mac, changing project rules can silence pending items even for other folders. The queue stores a fingerprint of the rules and does not keep the original folder path.
- **Voice Library → Engine settings** shows the saved default engine, fallback options and supported warm-up controls.
- On Mac, **Overview → Review voices** shows the [transfer from an earlier version](../../docs/STORAGE.md#voices-from-an-earlier-version) when earlier files are found. Verified downloads are copied locally. The original files and your selected voices stay in place. **Got it** dismisses the notice. Linux uses the CLI commands in the same guide. Windows has no such transfer.
- **Voice Library → My voices** distinguishes system voices from added models. **Earlier versions** reopens the transfer details. **Review link** lets you check an unrecognized preview before confirming a link. Incomplete or mismatched files stay inactive. Choose **Preview** to review a sample. **Manage** opens verification, file location and model settings. Higher Piper length scale slows speech. Kokoro has voice, pronunciation and speed controls.
- **Downloads** offers verified downloads. Review the source and license first. Cancel during transfer or retry a failed download. Downloading does not change the active selection. Repair checks or replaces managed files. Switch away from a primary, fallback or assistant voice before removing it.
- **Link files** uses trusted files in place. **Unlink** leaves your files intact. A missing verified link stays silent until you **Relink** the same pair or select another voice.
- **Copy files** checks the size and asks before saving a private copy. Identical pairs reuse the copy. **Delete copy** removes an unused copy after confirmation. See the [storage guide](../../docs/STORAGE.md#use-a-voice) for supported Piper and Kokoro pairs and the limits on file locations.
- **Activity** shows the listener, worker, queue, recent deliveries, recovery actions and storage review.
- **Settings → Advanced** controls queue size and a custom speech executable. [Custom command guide](../../docs/recipes/tts-command.md)

## Assistant profiles

![Mac preview of the Codex voice and event settings](../../docs/desktop-assistant-profiles.png)

In Mac v1.5.0 and Windows development builds, open **Assistants** and select **Codex**, **Claude Code** or, on Mac, **Antigravity**. Each tab starts with your existing settings. Switching languages recalls the last voice, style and directions for that assistant and language.

1. Choose **Spoken language** and **Voice and model**. Check that the installed voice speaks that language. Hover over a long name to read it. For a local model, **Show file** reveals its location.
2. For a verified English Piper or Kokoro voice, choose **Download voices**, review the license and download the model. Under **Voice Library → My voices → Assign to**, select your assistant. Choose **Use for Codex…** (or the assistant you selected), review the language change and choose **Apply**. For your own files, use **Link files…** under **My voices**.
3. In **When to speak**, choose **Progress**, **Final summaries**, **Permission requests** and **Questions** independently. Permission requests alert you when an action needs approval. Questions alert you when the assistant asks for input through a question form. Neither alert needs a visible summary line. **Summary length** clips only progress and final summaries, including the ellipsis. Questions still use a safety filter and a 160-character excerpt. Turn on **Include subagents** to select their events separately. Global mute, quiet hours and project limits still apply.
4. In **Style**, choose **Speaking style**. For a language missing from the list, use **Voice → Paste language**. Use **Paste** to add one direction of up to 500 characters, such as “Keep sentences short.” Avoid secrets. **Copy from…** takes another assistant’s active language, voice, style and directions. The copy is independent and keeps the destination’s volume, delivery settings and hook permissions.
5. Use **Test voice** and **Play sample** to hear your draft before saving. Select **Instructions**, review the text and choose **Instruction mode**. Review the listed changes and apply them. Check the next reply for a visible summary.

Language matches appear first. Other installed voices stay available. The language setting guides the assistant. It cannot teach a voice a new language. The test sentence falls back to English for languages without a sample.

The profile warns when a saved voice is unavailable or its language differs from the selection. System defaults can change outside the app. If the language is unknown, use **Test voice**. A warning leaves your saved selection intact.

### Speaker announcements

In **Assistants**, select an assistant. Below **Voice model**, choose **Announce speaker** and **Announce project** independently, then choose **Apply**.

| Mode | What you hear |
| --- | --- |
| Off (default) | The summary with your existing message template. |
| On change | Hear the speaker when the chat changes or the project when the working folder name changes. Switching chats in the same folder does not repeat its name. |
| Every update | Every eligible line gets a label. |

For two agents in one folder you might hear “Codex 1. Tests started.”, then “Codex, reviewer 2. Two tests failed.” and finally “Codex 1. I fixed both failures.” If the review is cancelled before playback, the last update needs no new label. A muted, failed or expired job also leaves the last speaker unchanged.

Enable **Include subagents** to hear child sessions. Each speaker has a local number. The app also uses recognized roles such as reviewer or worker. **Announce project** can say the working folder name even when **Announce speaker** is off. Neither option changes which messages qualify. An explicit [message template](../../docs/CONFIGURATION.md#message-template) can add labels independently.

### Instruction mode

In Mac v1.5.0 and Windows development builds, choose **View instructions** on the assistant’s **Assistants** tab.

| Mode | Behavior |
| --- | --- |
| Manual | Choose **Copy instructions** and replace the previous block in the indicated file. |
| Automatic | A connected, trusted SessionStart hook supplies the previewed instructions to Codex or Claude Code. |
| Off | The app sends no new instructions. Rules already loaded or saved in files can still produce spoken lines. |

The first setup proposes **Automatic** for Codex and Claude Code. An existing installation without a saved mode uses **Manual**. The choice applies across languages for that assistant. **Copy from…** leaves it unchanged. Antigravity supports manual instructions only.

For **Automatic**, enable updates in **Assistants** and connect the assistant. Codex also supports the updated plugin. Review the hook in Codex under `/hooks`. If you stopped listening, choose **Start listening**. A new session can start the listener before the first transcript exists. The app leaves instruction files intact. [Remove duplicate speech rules](../../docs/INSTRUCTIONS.md#moving-from-manual-to-automatic) from `AGENTS.md` or `CLAUDE.md` after checking delivery. Changing a setting takes effect on the next eligible session start. Muted speech or turning off both progress and final summaries suppresses new instructions. Switching to **Off** does not mute playback.

The preview includes your extra directions. They enter the assistant’s context and may be saved in the session transcript. Keep secrets out. For normal updates the assistant must write a visible one-sentence summary. The app reads only that marked line. Missing summaries, code examples in fenced blocks and HTML comments stay silent. Request alerts are separate.

The desktop checks standard [global instruction files](../../PRIVACY.md#what-jarvis-line-reads) for existing speech rules. Check any project files separately. **Assistants → Codex → Details → Check approval** reports what the installed Codex CLI sees for your account. It never approves commands. A registered hook can still need review. If the CLI is unavailable, use `/hooks`.

Resuming the same chat with unchanged automatic instructions normally adds no second copy. A new profile can follow older rules already in the chat. If earlier instructions still affect replies after a language or mode change, try a new chat.

**Reset** removes the displayed language profile when you apply the change. **Revert all** discards pending preferences across pages. Profiles stay out of portable exports. Switch or reset profiles using a model before removing it.

## Speech and playback

Upgrading to v1.4.0 keeps existing profiles. Game mode and repeat filtering start off. Jarvis follows the system audio output and appearance until you choose different settings. After editing a page, choose **Apply** to save your changes.

| Where | What you can do |
| --- | --- |
| Tray or menu bar | Pause all speech for 15, 30 or 60 minutes. **Resume** skips messages that arrived during the pause. The waveform moves while a voice is playing. |
| Settings → Focus → Game mode | **Full screen** uses the foreground window size to detect full-screen apps, including games and video. **Always** keeps game mode on. Both allow only attention alerts you already enabled. |
| Settings → Focus → Skip repeated lines | Suppress a repeated line from the same session for 5, 15, 30 or 60 seconds after successful playback. Another session can still say the same thing. |
| Settings → Projects | Add up to 64 folders. Click each folder’s mode and volume to cycle through the choices. When the session reports a working directory, the most specific matching folder wins. A disabled assistant, disabled subagent updates, a stricter assistant mode or quiet hours still take precedence. A project volume of zero silences that project. |
| Settings → Output device | Choose a device for Jarvis only. Jarvis skips playback if the selected device is unavailable. Reconnect it and choose **Refresh**, or select **System default**. External players that manage their own routing require the default route. |
| Voice Library → My voices | Download, link or copy a model, choose the assistant under My voices and apply the selection. |
| Activity | See why a line played or was skipped. Earlier entries can lack the new details. |
| Settings → Advanced → Appearance | Preview Light, Dark or System. Choose **Apply** to save or **Revert** to restore your previous choice. |

Press **Ctrl + Alt + J** on Windows or **Command + Option + J** on Mac while the manager is running to stop current and pending speech. Listening continues. This leaves an existing pause in place. If the shortcut is in use, choose **Stop speaking** from the native tray menu. External commands may manage their own volume or playback.

On macOS, **Stop speaking** works through the running service even when preferences cannot be saved. **Pause** and **Resume** still require writable preferences.

## Portable settings

1. Under **Settings → Advanced → Portable settings**, choose **Export** and use a new JSON file name. The file contains speech preferences, volumes, quiet hours, appearance, game mode, repeat filtering and maintenance settings.
2. On the destination computer, choose **Import** and select the file. Jarvis accepts backups up to 64 KiB.
3. Review the changes. Choose **Apply** to save them or **Revert** to discard the draft.

Portable settings include the global language and playback preferences. They exclude per-assistant language profiles, voice choices, speaking styles, instructions and delivery switches. Set those up again under **Assistants**. Model and project paths, devices, engines, custom commands, hook registrations and approvals, timers and history stay on the original computer.

## Keyboard controls

Use Ctrl on Windows and Command on Mac. These shortcuts work inside Settings.

| Keys | Action |
| --- | --- |
| Ctrl / Command + 1 through 6 | Open Overview, Assistants, Updates, Activity, Advanced or Assistants, respectively. The previous connections shortcut opens the selected assistant. |
| Ctrl / Command + 7 or 8 | Open Settings or Voice Library. |
| Ctrl / Command + C | Copy a displayed error or safe details when the sample editor has no focus. |
| Ctrl / Command + S | Apply changes on the current page. Required confirmations still appear. |
| Ctrl / Command + R | Refresh the current page. |
| Ctrl / Command + W | Close Settings and keep Jarvis available. |
| F6 / Shift + F6 | Jump to page controls / return to the sidebar. |
| Tab or Shift + Tab | Move forward or backward through controls. |
| Page Up, Page Down, Home or End | Scroll the page or move through the open list. |
| Up or Down, then Enter or Space | Preview a choice and accept it. Use Escape to leave the saved choice unchanged. |

## Updates

If you installed version 1.2.0 with Windows Setup, choose **Quit manager** from the tray and run the [1.4.0 MSI](https://github.com/reitenji/jarvis-line/releases/download/v1.4.0/JarvisLine-Windows-x64-Setup.msi) directly. Version 1.2.0 can select the portable ZIP for an installed copy. Version 1.3.0 corrects this for future updates.

On Mac v1.4.0 or earlier, [install the new DMG manually](../macos/JarvisLine/README.md#install-or-upgrade) once. On Mac v1.5.0, choose **Updates → Check now** for stable Mac releases. Windows v1.4.0 continues checking the shared release. The screen distinguishes the installed desktop, bundled speech runtime and public release. Automatic checks follow the interval you select. For a newer stable release, choose **Install update…**, review the target version and select **Download and install**.

Jarvis checks the selected release, package name, size and SHA-256 digest from GitHub. If verification fails, leave the installed copy in place and check the [release assets](https://github.com/reitenji/jarvis-line/releases). After verification, listening pauses. Follow the steps for your package.

| Package | After confirmation |
| --- | --- |
| Windows installer | Complete the interactive MSI wizard. Reopen Jarvis Line from Start. |
| Windows portable ZIP | Jarvis opens the new copy from a separate folder beside the old one. Keep the old folder until you check the new copy. Disconnect direct hooks from the old copy before reconnecting them in the new one. Update any plugin path pointing to the old folder. |
| macOS DMG | Jarvis stages and checks the replacement, swaps the application bundle and reopens it. The Applications folder must be writable. |

**Upgrading from 1.3.2 or earlier?** Check **Overview** and select **Start listening** if you were listening before. These versions cannot pass the previous state to their replacement.

**With the new updater on both sides**, an in-app update resumes a running listener only when the matching new version opens within 24 hours. A stopped listener stays stopped. A manual stop cancels the pending restart. Snooze keeps its original end time. On Windows, finish the MSI and reopen the app from Start. A cancelled installer does not count as an upgrade: start listening manually in the old version if needed.

Settings and downloaded models live outside the application package. Keep only one desktop manager running for the same user account.

For the Windows ZIP and macOS DMG, Jarvis keeps the previous copy while it checks that the replacement starts. If the new copy exits during that check, Jarvis attempts to restore the previous one. Windows Installer handles recovery for the MSI. For a later failure, reinstall a known working package from [GitHub Releases](https://github.com/reitenji/jarvis-line/releases).

## Development

The shipped UI is in `apps/desktop/src`. The older Win32 interface remains in `apps/windows` as legacy source. The platform directories also contain active installer or app-bundle resources.

Use stable Rust and the Windows SDK with MSVC on Windows, or Xcode on Apple silicon. Run from the repository root.

```sh
cargo fmt --manifest-path apps/desktop/Cargo.toml --check
cargo test --locked --manifest-path apps/desktop/Cargo.toml
cargo test --locked --manifest-path apps/desktop/Cargo.toml --features visual-tests --bin JarvisLine -- ui::fixtures
cargo build --locked --manifest-path apps/desktop/Cargo.toml --bins
```

On macOS add `--features gpui_platform/runtime_shaders` to the Cargo build and test commands. A bare build expects the packaged layout. During development, `--runtime` accepts the absolute path to a compatible packaged CLI. This mode uses the account’s actual settings, hooks and voice models. It leaves the global stop shortcut unregistered.

For an isolated visual check, build the `JarvisLine` binary with `--features visual-tests`, then run it with `--render-fixtures <new-directory>`. Use `--announcements` to preview speaker labels and hook status or `--conflict` for profile warnings. Append `--compact` to check a 640 × 440 Settings window and a 302 × 390 quick panel. Append `--claude` to preview the Claude Code setup steps. Use `--light` for light appearance, `--speaking` or `--snoozed` for playback states and `--end` to inspect the bottom of scrollable pages. The renderer draws sample data into hidden GPUI windows without running setup or accessing a live profile.

See [native build verification](../../docs/RUST-RUNTIME.md#verify-a-build) for packaging and runtime checks.
