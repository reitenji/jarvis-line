# Jarvis Line for local Codex

The same `jarvis-line@jarvis-line` plugin connects Codex to the Jarvis Line runtime on Mac and Windows. It uses the voice and settings from your desktop app. If the app already handles both Codex hooks, you can keep using that setup.

For direct hooks, use **Integrations → Codex → Connect** on either desktop. For a new plugin setup, leave direct hooks off in Setup Assistant. The plugin handles Codex events only. [Claude Code](CLAUDE-CODE.md) has its own connection and speech controls.

## Install from a desktop package

The [v1.4.0 release](https://github.com/reitenji/jarvis-line/releases/tag/v1.4.0) includes the same local plugin marketplace in the Apple silicon app, Windows installer and portable ZIP. Install or extract the app in its permanent location before copying the commands. You’ll need the Codex CLI available in your shell.

| Package | Copy the commands | Run them in |
| --- | --- | --- |
| Mac DMG | **Integrations → Copy plugin setup** | Terminal, after moving the app to Applications |
| Windows MSI | **Integrations → Copy plugin setup** | PowerShell |
| Windows portable ZIP | **Integrations → Copy plugin setup** | PowerShell in the extracted folder containing `JarvisLine.exe` |

The commands register the local marketplace and install `jarvis-line@jarvis-line`. Run `codex plugin list --marketplace jarvis-line --json` to verify the installation, then [connect the runtime](#connect-the-runtime). For a portable Windows copy or a Mac app outside Applications, the commands also set a runtime path for the current shell. Launch Codex from that shell so it inherits the path.

## Install from a checkout

Run these commands from the repository root and keep the checkout for later refreshes.

```sh
codex plugin marketplace add "$PWD"
codex plugin add jarvis-line@jarvis-line
codex plugin list --marketplace jarvis-line --json
```

Look for `installed: true`, `enabled: true`, and the version from the checked-out [plugin manifest](../plugins/jarvis-line/plugin.json). These commands install the plugin from this repository's marketplace.

## Connect the runtime

1. Select a voice, start listening and choose [automatic or manual instructions](INSTRUCTIONS.md). Automatic mode requires the updated plugin dispatcher and runtime. For permission announcements, enable attention alerts. The plugin finds the Mac app in `/Applications` or the Windows MSI installation in `%LOCALAPPDATA%\Programs\Jarvis Line`.
2. Open `/hooks` in Codex or **Settings → Hooks** on desktop. Review the `SessionStart` and `PermissionRequest` commands. The plugin uses `hooks/dispatch.ps1` on Windows and `hooks/dispatch.sh` on Mac. Trust the plugin commands for events without another handler. Leave any existing global hooks in place. Codex settings and managed policy still control whether hooks can run.
3. Start a new local session. The session-start hook launches the existing watcher and respects its stopped state. Permission requests go to the opt-in notification handler through standard input. The plugin never approves or denies them. The watcher handles progress updates, final lines and Plan-mode notifications.

When starting a new PowerShell session for a portable copy, set the path to the extracted runtime before launching Codex. Substitute the location of your own folder.

```powershell
$env:JARVIS_LINE_PLUGIN_CLI = 'D:\Apps\Jarvis Line\bin\jarvis-line.exe'
```

For a relocated Mac app or a native Linux archive, pass the executable path to the process that starts Codex.

```sh
export JARVIS_LINE_PLUGIN_CLI="/absolute/path with spaces/to/JarvisLine/bin/jarvis-line"
```

For a relocated macOS app, point to `Contents/Resources/runtime/bin/jarvis-line`
inside the intact app. The plugin only forwards to a marked native runtime.
Set the override to a file path. GUI apps do not necessarily inherit
exports from a terminal.

## Coexistence and privacy

The adapter checks user and system `hooks.json`, inline `config.toml` hooks and local Codex requirements on each event. System configuration normally lives in `/etc/codex` on Mac and Linux and `%ProgramData%\OpenAI\Codex` on Windows. Windows also checks the managed requirements path when configured. If the runtime recognizes an existing Jarvis hook for an event, it leaves that event to its existing handler.
It conservatively defers even if the detected entry has
a narrower matcher or has not been trusted. It cannot identify arbitrary
wrapper scripts or enumerate project, MDM, and remote policy hooks. **Leave the
corresponding plugin hook disabled or untrusted** if another such source owns
it. Managed policy takes precedence.

Missing/incompatible runtime, unreadable configuration, or nonstandard
`CODEX_HOME`? The plugin stays silent and normal approvals continue. The Codex watcher reads `~/.codex/sessions`. Plugin hooks do not log
payloads or put them on the command line. When you opt into Automatic mode the SessionStart adapter returns the spoken instructions to Codex as additional context. Permission hooks stay silent. The runtime's own [privacy and TTS settings](../PRIVACY.md)
still apply. Do not share raw transcripts or hook input to troubleshoot.

## Support and removal

- **macOS** supports the local Codex CLI and bundled runtime. Automated checks exercise plugin dispatch and rendering. Speaker playback depends on your audio device.
- **Windows** requires a compatible runtime from v1.1.0 or later. The plugin stays silent with older Windows runtimes.
- **Linux** can use the POSIX adapter with an explicit native archive path. See the [support matrix](SUPPORT-MATRIX.md).
- To remove only the plugin, run `codex plugin remove jarvis-line@jarvis-line`. This keeps the app, CLI, instructions and direct hooks in place.

On Windows, run `cargo test --locked --manifest-path tools/checks/Cargo.toml --test contracts` to exercise the plugin dispatcher and `cargo test --locked --manifest-path native/Cargo.toml` for the runtime. On macOS or Linux, run `cargo test --locked --manifest-path native/Cargo.toml --test plugin_hook` to check event dispatch and coexistence with existing hooks. These tests leave your installed Codex plugins alone. To check installation, use the marketplace commands above in a disposable Codex home.

Keep the marketplace and plugin directory together. The desktop packages include both in a `codex-plugin` folder. For Linux CLI archives, install the plugin from a checkout.

See OpenAI's [plugin packaging and marketplace guide](https://developers.openai.com/plugins/build/plugins)
and [Codex hook locations, trust, and events](https://learn.chatgpt.com/docs/hooks).
