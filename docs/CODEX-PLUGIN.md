# Jarvis Line for local Codex

The plugin connects Codex to **one already-installed Jarvis Line runtime**. It
does not contain a speech engine, start an independent service, install agent
instructions, or change global hooks. You do not need it if your existing
Codex hooks already work.

## Install from a checkout

From the repository root (keep the checkout for later refreshes):

```sh
codex plugin marketplace add "$PWD"
codex plugin add jarvis-line@jarvis-line
codex plugin list --marketplace jarvis-line --json
```

Look for `installed: true`, `enabled: true`, and version `0.1.0`. No account
or API key is needed for local installation. This is a **repo marketplace**,
not a listing in the public plugin directory.

## Connect the runtime

1. On macOS, install the complete app at `/Applications/Jarvis Line.app`, open
   its Setup Assistant, choose a voice and review the agent instructions. Leave
   **Install or refresh the bundled Codex hook** unchecked for a plugin-only
   setup. Keep existing instructions if already configured. Enable attention
   notifications only if you want permission announcements.
2. In Codex open `/hooks` (desktop: **Settings > Hooks**). If hooks are disabled
   by local settings or policy, installing the plugin does not enable them.
   Inspect the source of each `SessionStart` and `PermissionRequest` command.
   Keep one owner per event. Where there is no existing owner, review and trust
   the plugin command. Do not remove an existing global hook just to install
   this plugin.
3. Start a new **local** session. The session-start hook calls the existing
   watcher launcher, which owns watcher and worker lifecycle and respects the
   runtime's stopped state. Permission requests go to the existing opt-in
   notification handler via stdin; the plugin never approves or denies them.
   Commentary, final lines and Plan-mode notifications still use the watcher,
   not additional plugin hooks.

For a relocated app or a **trusted native Linux archive**,
pass the absolute path to its real executable to the process that starts Codex:

```sh
export JARVIS_LINE_PLUGIN_CLI="/absolute/path with spaces/to/JarvisLine/bin/jarvis-line"
```

For a relocated macOS app, point to `Contents/Resources/runtime/bin/jarvis-line`
inside the intact app. The plugin only forwards to a marked native runtime;
it never starts Python. Older standalone users can keep their existing hooks. The override
is a file path, not a shell command. GUI apps do not necessarily inherit
exports from a terminal.

## Coexistence and privacy

The adapter checks user and system `hooks.json` and inline `config.toml` hooks,
and `/etc/codex/requirements.toml`, read-only on each event. It defers that
event when it recognizes the existing watcher module, legacy watcher script,
or permission module. It conservatively defers even if the detected entry has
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
- Linux: the POSIX adapter can use an explicit native archive path. No physical Linux
  Codex/audio acceptance is claimed here. Native Windows: the plugin hooks are
  intentionally no-ops. Keep using the existing Windows CLI integration.
  See the [runtime support matrix](SUPPORT-MATRIX.md).
- To remove only the plugin, run `codex plugin remove jarvis-line@jarvis-line`.
  The app, CLI, instructions, and legacy global hooks remain independent.

Maintainers: `python -m pytest -q tests/test_codex_plugin.py` covers discovery,
event dispatch and coexistence. On POSIX with a plugin-capable `codex` on PATH,
it also registers a checkout with spaces and installs/lists the plugin in an
empty temporary home without starting a chat. A normal pytest run without that
binary skips the install check. Keep the marketplace and plugin directory
together when distributing the repo; the wheel/DMG is not the plugin catalog.

Official contracts: OpenAI's [plugin packaging and marketplace guide](https://developers.openai.com/plugins/build/plugins)
and [Codex hook locations, trust, and events](https://learn.chatgpt.com/docs/hooks).
