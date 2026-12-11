# Jarvis Line for local Codex

The same `jarvis-line@jarvis-line` plugin connects Codex to the Jarvis Line runtime on Mac and Windows. It uses the voice and settings from your desktop app. If the app already handles both Codex hooks, you can keep using that setup.

**Published v1.0.0.** Use **Settings → Advanced → Connect Codex** with the Windows v1.0.0 installer or portable ZIP. On Mac the Setup Assistant can register the direct hooks, and a separately installed plugin can connect to the v1.0.0 Mac runtime.

## Install from a desktop package

The next desktop update includes a local marketplace in the Mac DMG, Windows installer and Windows portable ZIP. Open **Settings → General → Copy plugin setup** on Mac or **Settings → Codex → Copy plugin setup** on Windows. Paste the command into Terminal on Mac or PowerShell on Windows. For a portable Windows copy, open PowerShell in the extracted application folder and launch Codex from that shell.

The command registers the marketplace from the app package and installs `jarvis-line@jarvis-line`. Keep the application folder in place. Run `codex plugin list --marketplace jarvis-line --json` to see the installed entry, then review the hook commands in Codex.

## Install from a checkout

From the repository root (keep the checkout for later refreshes):

```sh
codex plugin marketplace add "$PWD"
codex plugin add jarvis-line@jarvis-line
codex plugin list --marketplace jarvis-line --json
```

Look for `installed: true`, `enabled: true`, and the version from the checked-out [plugin manifest](../plugins/jarvis-line/plugin.json). These commands install the plugin from this repository's marketplace.

## Connect the runtime

1. Install the desktop app, select a voice and add the spoken-line instructions to `AGENTS.md` if needed. On Mac the plugin finds the app in `/Applications`. On Windows it finds the per-user MSI installation in `%LOCALAPPDATA%\Programs\Jarvis Line`. For a new plugin-only setup, leave the Mac option to install the bundled hooks unchecked or skip **Connect Codex** on Windows. Enable attention alerts if you want permission announcements.
2. In Codex open `/hooks` (desktop: **Settings > Hooks**). If hooks are disabled
   by local settings or policy, installing the plugin does not enable them.
   Inspect the source of each `SessionStart` and `PermissionRequest` command. Both plugin commands should reference `hooks/dispatch.ps1` on Windows.
   Keep one owner per event. Where there is no existing owner, review and trust
   the plugin command. Do not remove an existing global hook just to install
   this plugin.
3. Start a new **local** session. The session-start hook calls the existing
   watcher launcher, which owns watcher and worker lifecycle and respects the
   runtime's stopped state. Permission requests go to the existing opt-in
   notification handler via stdin; the plugin never approves or denies them.
   Commentary, final lines and Plan-mode notifications still use the watcher,
   not additional plugin hooks.

For a portable Windows copy, set the full path to the executable in the extracted package before launching Codex from that PowerShell session:

```powershell
$env:JARVIS_LINE_PLUGIN_CLI = 'D:\Apps\Jarvis Line\bin\jarvis-line.exe'
```

For a relocated Mac app or a native Linux archive, pass its executable path to the process that starts Codex:

```sh
export JARVIS_LINE_PLUGIN_CLI="/absolute/path with spaces/to/JarvisLine/bin/jarvis-line"
```

For a relocated macOS app, point to `Contents/Resources/runtime/bin/jarvis-line`
inside the intact app. The plugin only forwards to a marked native runtime.
The override is a file path, not a shell command. GUI apps do not necessarily inherit
exports from a terminal.

## Coexistence and privacy

The adapter checks user and system `hooks.json`, inline `config.toml` hooks and local Codex requirements on each event. System configuration normally lives in `/etc/codex` on Mac and Linux and `%ProgramData%\OpenAI\Codex` on Windows. Windows also checks the managed requirements path when configured. If the runtime recognizes an existing Jarvis hook for an event, it leaves that event to its existing handler.
It conservatively defers even if the detected entry has
a narrower matcher or has not been trusted. It cannot identify arbitrary
wrapper scripts or enumerate project, MDM, and remote policy hooks: **leave the
corresponding plugin hook disabled or untrusted** if another such source owns
it. Managed policy takes precedence.

Missing/incompatible runtime, unreadable configuration, or nonstandard
`CODEX_HOME`? The plugin stays silent and normal approvals continue. The
runtime currently watches `~/.codex/sessions` only. Plugin hooks do not log
payloads, put them on the command line, send them to a service, or return
runtime output to Codex. The runtime's own [privacy and TTS settings](../PRIVACY.md)
still apply. Do not share raw transcripts or hook input to troubleshoot.

## Support and removal

- macOS: local Codex CLI installation and staged bundle dispatch tested;
  this is not an end-to-end desktop audio test.
- Windows: the plugin uses its Windows commands for `SessionStart` and `PermissionRequest`. It stays silent with older runtimes. The desktop app can continue handling these events directly.
- Linux: the POSIX adapter can use an explicit native archive path. See the [runtime support matrix](SUPPORT-MATRIX.md).
- To remove only the plugin, run `codex plugin remove jarvis-line@jarvis-line`.
  The app, CLI, instructions, and legacy global hooks remain independent.

On Windows, run `cargo test --locked --manifest-path tools/checks/Cargo.toml --test contracts` to exercise the plugin dispatcher, and `cargo test --locked --manifest-path native/Cargo.toml` for the runtime. On macOS or Linux, run
`cargo test --locked --manifest-path native/Cargo.toml --test plugin_hook`
to check event dispatch and coexistence with existing hooks. This test does not
install the plugin in Codex. To check installation, use the marketplace commands
above in a disposable Codex home. Keep the marketplace and plugin directory
together; the DMG and CLI archives are not plugin catalogs.

Official contracts: OpenAI's [plugin packaging and marketplace guide](https://developers.openai.com/plugins/build/plugins)
and [Codex hook locations, trust, and events](https://learn.chatgpt.com/docs/hooks).
