# Jarvis Line for Claude Code

Jarvis Line can speak when Claude Code finishes a turn or needs your input. The native runtime supports Claude Code on Windows, macOS and Linux.

## Connect Claude Code

On Mac 1.5.0, choose **Assistants → Claude Code → Connect** and confirm the account-wide connection. In v1.4.0 on Windows or Mac, use **Integrations → Claude Code → Connect**.

In Mac 1.5.0, open **Assistants → Claude Code → Instructions** and choose [**Automatic**](../apps/desktop/README.md#instruction-mode) to supply speech directions through SessionStart. Choose **Apply**. For **Manual**, copy the block into your project’s `CLAUDE.md` or `~/.claude/CLAUDE.md`. Start a new local session. You can also connect during [Setup Assistant](../apps/desktop/README.md#first-launch).

### Command line

1. Install the hooks.

   ```bash
   jarvis-line install claude
   ```

   ```text
   Installed or refreshed Claude Code SessionStart, Stop and PermissionRequest hooks.
   ```

2. Print the instruction block and paste it into the `CLAUDE.md` that Claude Code reads. Use `./CLAUDE.md` for one project or `~/.claude/CLAUDE.md` for every project.

   ```bash
   jarvis-line instructions print claude --language "English"
   ```

3. Start a new Claude Code session. Hooks and instructions load when a session starts.

`jarvis-line init --claude --language "English"` performs the first two steps and prints the block for you to paste.

## Choose which updates you hear

Claude speech starts disabled. Installing the Claude hooks enables it. You can also enable transcript speech through the integration settings while leaving hooks unregistered. Codex and Claude have separate controls.

```bash
jarvis-line integrations get --json
echo '{"claude":{"enabled":true,"speak_mode":"final_only","subagents":false}}' | jarvis-line integrations patch --stdin --json
```

`inherit` uses the global speech mode. Select `final_only`, `commentary_only`, `commentary_and_final`, `requests_only` or `off` for an assistant. The global speech switch, global off mode and quiet hours still apply. Subagent speech starts off.

## What you hear

| Event | Source | Spoken when |
|---|---|---|
| Final reply | `Stop` hook and the session transcript | **Final summaries** is on and the reply contains a marked summary |
| Progress update | Session transcript | **Progress updates** is on and the update contains a marked summary |
| Permission request | `PermissionRequest` hook | **Permission requests** is on |
| Question from Claude (`AskUserQuestion`) | Session transcript | **Questions for you** is on. An answer before playback cancels the alert. |
| Plan ready for approval (`ExitPlanMode`) | `PermissionRequest` hook | **Questions for you** is on |

The hook and transcript use the same session key to deduplicate a final reply. Permission alerts describe the kind of action and omit raw commands, paths and URLs.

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

`jarvis-line uninstall claude` also disables Claude transcript speech for the running watcher. `jarvis-line integrations get --json` reports the independent speech and hook registration states for both assistants.

## Limits

- Jarvis reads `~/.claude` only. A custom `CLAUDE_CONFIG_DIR` is not followed.
- The transcript reader is a fail-soft adapter over the format Claude Code writes today. If that format changes, progress updates and question alerts may be skipped; the `Stop` and `PermissionRequest` hooks keep working.
- Runtime state stays in `~/.codex/hooks/`, the same place the Codex integration uses.
