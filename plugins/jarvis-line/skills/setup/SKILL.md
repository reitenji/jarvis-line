---
name: jarvis-line-setup
description: Help a user connect the Jarvis Line Codex plugin to an installed local speech runtime and review hook ownership.
---

Ask whether the user already uses the macOS app or a separately installed CLI.
The plugin installs neither. For macOS, use a complete Jarvis Line.app in
`/Applications`, open its Setup Assistant, select speech and agent instructions,
and leave **Install or refresh the bundled Codex hook** unchecked for plugin-only
setup. For an external POSIX CLI, the Codex process must inherit
`JARVIS_LINE_PLUGIN_CLI` set to the trusted absolute path to its actual
`bin/jarvis-line` inside the complete native distribution, not a wrapper or
an old standalone launcher. Existing hook owners can keep their own hooks.
Windows users should continue with the existing CLI setup; plugin hooks are inert.

Ask the user to open `/hooks` (desktop: Settings > Hooks). Keep one active owner
for each of SessionStart and PermissionRequest. If managed, custom or project
hooks already handle an event, leave that plugin hook untrusted or disabled.
Otherwise review and trust the two bundled commands. Start a new local session
after setup. Enable attention notifications in the runtime for permission speech.
Keep any existing line instructions; the plugin does not install instructions,
install global hooks, approve requests, or enable speech settings.

When there is no sound, check runtime setup, path and hook trust before asking
for diagnostics. Do not request raw session logs, commands, or transcripts.
