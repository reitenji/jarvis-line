# Jarvis Line event protocol

The watcher and hooks deliver eligible updates from local [Codex](INSTRUCTIONS.md) and opt-in [Claude Code](CLAUDE-CODE.md) sessions. The optional `emit` command accepts versioned events from local
scripts for the same queue and speech runtime. Protocol version `1` supports
status updates and opt-in attention alerts.

## Direct Command

```bash
jarvis-line emit \
  --source codex \
  --session "session-123" \
  --phase commentary \
  --line "The test suite is running."
```

```text
Queued Jarvis Line event for codex.
```

Use `--phase final` for the completion line. `final_answer`, `final_response`, and `final-response` are normalized to `final` by the protocol.

Submit an attention event with an explicit type:

```bash
jarvis-line emit \
  --source codex \
  --session "session-123" \
  --phase attention \
  --attention-type input_required \
  --line "Your deployment choice is required."
```

```text
Queued Jarvis Line event for codex.
```

## JSON On Standard Input

```bash
printf '%s' '{"version":1,"source":"codex","session_id":"session-123","phase":"final","line":"The implementation is complete."}' \
  | jarvis-line emit --stdin
```

The event shape is:

```json
{
  "version": 1,
  "source": "codex",
  "session_id": "stable-session-id",
  "phase": "commentary",
  "attention_type": null,
  "line": "One short spoken status."
}
```

Required fields:

| Field | Meaning |
|---|---|
| `version` | Protocol version. The current value is `1`. |
| `source` | Caller-provided source identifier, such as `codex`. Existing scripts can retain their own source identifiers. |
| `session_id` | Stable identifier supplied by that source. |
| `phase` | `commentary`, `final`, or `attention`. |
| `line` | Short text that should be spoken. |

`attention_type` is required only when `phase` is `attention`. Supported values:

| Type | Meaning |
|---|---|
| `permission_request` | An operation needs the user's approval. |
| `input_required` | The agent needs an answer or choice before continuing. |

Version 1 still accepts an optional `text` field, but it is not used for playback
or saved to the cache, queue, or trace. Adapters should send only `line`.

## Validate Without Speaking

Use the native executable's `check-event --stdin` diagnostic to validate one
UTF-8 JSON object (64 KiB maximum, including trailing whitespace). It requires
no Python, writes no state, and does not queue or speak the event.

```bash
printf '%s' '{"version":1,"source":"codex","session_id":"demo","phase":"final_answer","line":"Ready."}' \
  | jarvis-line check-event --stdin
```

On success, stdout contains only a normalized receipt, for example
`{"ok":true,"version":1,"phase":"final","attention_type":null}`, and the exit
code is `0`. On invalid input, stderr contains a JSON error and the exit code
is `2`. Neither output includes the source, session ID, spoken line, or text.
Supply an integer `version` and string fields. A valid receipt is not a
delivery confirmation.

## Delivery

When calling `emit` manually, give each session a stable source and session ID.
Pass one short spoken line using CLI arguments or a single JSON object on stdin.

Jarvis Line then applies quiet hours, speech mode, duplicate suppression, final-safe queueing, single-worker playback, fallback TTS, and diagnostics. A valid event returns exit code `0` even when runtime policy intentionally skips playback. Invalid input returns exit code `2` and is not queued.

Attention events also require `attention_enabled = true`. They expire after 30
seconds, take priority over queued final/commentary speech, and never interrupt
audio that is already playing. A final event removes older queued work from the
same session.

## Automatic Codex events

The bundled Codex installer adds `SessionStart` and the official
`PermissionRequest` hook. The permission hook classifies a bounded request
locally and never approves or denies it. Permission requests handled by Codex's
automatic reviewer stay silent; requests routed to the user retain their spoken
alert.

A normal Plan-mode question is different: Codex records it as a structured
`request_user_input` function call rather than a lifecycle hook. The existing
session watcher recognizes that exact shape, uses only the first bounded
`header` and `question`, and emits `input_required`. When the matching result is
observed before playback, the queued alert is cancelled. Entering Plan mode by
itself is not an attention event.

This Plan-mode parser is a fail-soft compatibility adapter over the observed
session format. If Codex changes the shape, the question alert may be skipped;
permission hooks and ordinary commentary/final speech continue to work.

## Automatic Claude Code events

The opt-in [Claude Code connection](CLAUDE-CODE.md) registers `SessionStart`, `Stop` and `PermissionRequest` hooks. The watcher also reads eligible local transcript entries for progress, completions and `AskUserQuestion`. It uses the same session key to deduplicate final replies received by hook and transcript. See [assistant settings](CONFIGURATION.md#assistant-settings) for independent modes and the subagent switch.

## Limits And Privacy

- Source and session identifiers are limited to 128 characters and reject control characters.
- Spoken lines are limited to 4,096 input characters before normal Jarvis Line trimming.
- Standard-input payloads are limited to 64 KiB.
- The Codex watcher reads at most 1 MiB per live transcript record or notification.
  A larger record is skipped; subsequent records are still processed. A completion
  notification without a known session is ignored instead of borrowing another chat's final.
- Structured diagnostics hash the source/session key and omit `line`, `text`, and transcript content.
- Codex raw tool arguments, question options, answers, and call IDs are not persisted.
- A one-way correlation token may be retained briefly to cancel an answered input request.
- When submitting an event yourself, put only the intended spoken words in `line`.
