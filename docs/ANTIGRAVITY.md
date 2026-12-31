# Jarvis Line for Antigravity

Available in macOS 1.5.0 and Linux source builds. The v1.4.0 downloads and Windows builds do not include this integration.

## Connect Antigravity

1. On Mac, choose **Assistants → Antigravity → Connect** and confirm the account-wide change. Alternatively, run the command below. Connecting enables Antigravity speech.

   ```bash
   jarvis-line install antigravity
   ```

   ```text
   Installed or refreshed Antigravity Stop and PostInvocation hooks.
   ```

2. Print the instruction block and paste it into your project’s `AGENTS.md`, which Antigravity reads. On Mac, use **Assistants → Antigravity → Instructions → Copy instructions**. Antigravity requires manual instructions.

   ```bash
   jarvis-line instructions print agents --language "English"
   ```

3. Start a new Antigravity conversation.

## What you hear

| Event | Source | Spoken when |
|---|---|---|
| Final reply | `Stop` hook | The turn ends normally, unless speech is off |
| Progress update | `PostInvocation` hook | The assistant and [project rules](CONFIGURATION.md) allow progress updates |

Antigravity's hook events do not carry the reply text. The hook reads the newest reply of the current turn from the conversation log that the event names. It accepts only `transcript.jsonl` or `transcript_full.jsonl` inside your `~/.gemini` folder, and it never looks past your latest message.

A turn that ends with an error, a cancellation or a limit is not announced. Delegated conversations stay silent unless you enable subagent speech. Antigravity has no permission-request event, so attention alerts are not available.

Antigravity has its own switch and speech mode, separate from Codex and Claude Code:

```bash
echo '{"antigravity":{"enabled":true,"speak_mode":"commentary_and_final","subagents":false}}' | jarvis-line integrations patch --stdin --json
```

## What the installer changes

`install antigravity` adds one entry named `jarvis-line` to `~/.gemini/config/hooks.json` and leaves every other entry in place. The first change saves the original file as `hooks.json.jarvis-line.bak` beside it. The installer stops without writing if the file is not valid JSON, changes during the edit, or already holds an unrelated entry with that name.

Refreshing or removing the hooks preserves other commands in the same event list. The hooks run `jarvis-line antigravity-hook <Event>`. They always print an empty JSON object and exit with code `0`, so they cannot continue, stop or change a turn. Antigravity runs hooks before it moves on, so the progress hook adds a short delay after each model call.

To disconnect:

```bash
jarvis-line uninstall antigravity
```

```text
Removed 2 Antigravity hook(s).
```

`jarvis-line doctor` reports whether the hooks are installed.

## Limits

- Verified with the Antigravity CLI (`agy`). The Antigravity app and IDE use the same hook file format but were not exercised.
- Jarvis reads `~/.gemini` only.
- The log reader is a fail-soft adapter over the format Antigravity writes today. If that format changes, updates may be skipped.
