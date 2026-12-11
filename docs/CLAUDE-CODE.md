# Jarvis Line for Claude Code

Jarvis Line can speak when Claude Code finishes a turn or needs you. The integration is part of the native runtime on macOS and Linux. Windows does not support it yet.

## Connect Claude Code

1. Install the hooks.

   ```bash
   jarvis-line install claude
   ```

   ```text
   Installed or refreshed Claude Code SessionStart, Stop and PermissionRequest hooks.
   ```

2. Print the instruction block and paste it into the `CLAUDE.md` that Claude Code reads: `./CLAUDE.md` for one project, or `~/.claude/CLAUDE.md` for every project.

   ```bash
   jarvis-line instructions print claude --language "English"
   ```

3. Start a new Claude Code session. Hooks and instructions load when a session starts.

`jarvis-line init --claude --language "English"` performs the first two steps and prints the block for you to paste.

## What you hear

| Event | Source | Spoken when |
|---|---|---|
| Final reply | `Stop` hook and the session transcript | Always, unless speech is off |
| Progress update | Session transcript | `speak_mode` includes commentary |
| Permission request | `PermissionRequest` hook | `attention_enabled` is on |
| Question from Claude (`AskUserQuestion`) | Session transcript | `attention_enabled` is on. An answer given before playback cancels the alert. |
| Plan ready for approval | `PermissionRequest` hook | `attention_enabled` is on |

A reply is spoken once even though the hook and the transcript both report it. Subagents stay silent; the session you started announces the result. Permission alerts name the kind of action, never the command, path or URL.

## What the installer changes

`install claude` edits only the `hooks` entry of `~/.claude/settings.json`. Your other settings keep their order and formatting. The first change saves the original file as `settings.json.jarvis-line.bak` beside it. The installer stops without writing if the file is not valid JSON or changes while it is being edited.

The three hooks run `jarvis-line claude-hook <Event>`. They read the event from standard input, print nothing and always exit with code `0`, so they cannot block Claude Code, approve a request or add text to the conversation.

To disconnect:

```bash
jarvis-line uninstall claude
```

```text
Removed 3 Claude Code hook(s).
```

`jarvis-line doctor` reports whether the hooks are installed.

## Limits

- Jarvis reads `~/.claude` only. A custom `CLAUDE_CONFIG_DIR` is not followed.
- The transcript reader is a fail-soft adapter over the format Claude Code writes today. If that format changes, progress updates and question alerts may be skipped; the `Stop` and `PermissionRequest` hooks keep working.
- The desktop apps do not offer a Claude Code button yet. Use the commands above.
- Runtime state stays in `~/.codex/hooks/`, the same place the Codex integration uses.
