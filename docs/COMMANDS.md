# Jarvis Line Command Reference

Jump to [setup](#setup), [agent instructions](#instructions), [voice testing](#tts),
[status](#status), [diagnosis](#doctor), or [support reports](#support-report).
Outputs are examples; paths, voices and process IDs will vary.

Using the Mac DMG? It doesn't add a terminal command to your path. In the
examples, replace `jarvis-line` with `"/Applications/Jarvis Line.app/Contents/Resources/runtime/bin/jarvis-line"`.

Examples showing settings under `~/.codex/hooks/` refer to Windows or legacy
installs; Linux now uses the XDG config directory. See [Configuration](CONFIGURATION.md)
for each platform's active config and model paths.

## `help`

```bash
jarvis-line help
```

```text
usage: jarvis-line [-h] [--version] {help,setup,init,...} ...
Voice notifications for AI coding agents, powered by hook-driven TTS.
```

## `setup`

Recommended interactive setup:

```bash
jarvis-line setup
```

```text
Jarvis line language
  1. English
  2. Turkish
  ...
Choose a number [1]:

Voice backend
  1. Kokoro local (recommended) - ready
  2. System voice - say
  ...

Review setup:
  Language: English
  Voice backend: Kokoro local
  Speech mode: commentary_and_final
  Attention alerts: enabled
  Agent: Codex
  Instruction guidance: project AGENTS.md at /path/to/project
  Instruction files are guidance only and will not be written.
Apply this setup? [y/N]:

Setup complete.
Next: run `jarvis-line instructions print agents --language "English"`, review the output, and paste it into /path/to/project/AGENTS.md.
```

The wizard does not mutate config, install hooks, start runtime work, access the
network, or play audio before the final confirmation. `Ctrl-C` or EOF before
that confirmation prints `Setup cancelled. No changes were made.` Kokoro
downloads and a voice test are separate explicit choices. The default agent is
generic, and Codex hook installation appears only after Codex is selected.

When unavailable English Kokoro is selected, setup prints the pinned upstream
source, Apache-2.0 model license, and approximate 350 MB download size before
asking for explicit acceptance. Declining leaves network work unapproved.

For a non-interactive low-friction local default:

```bash
jarvis-line setup --default
```

```text
[OK] watcher script
[OK] audio worker script
Selected TTS: kokoro
Next: run `jarvis-line tts test` to hear a sample.
```

The default path chooses ready Kokoro for English and ready system TTS for other
languages. It stops without writing config when the compatible backend is not
ready.

### Machine Setup Interface

The following commands are for native apps and automation. Casual users should
prefer `jarvis-line setup` or the macOS Setup Assistant.

Inspect choices for a full language name:

```bash
jarvis-line setup inspect --language "Turkish" --json
```

```json
{
  "version": 1,
  "language": "Turkish",
  "config_exists": true,
  "current": {
    "tts": "system",
    "line_language": "Turkish",
    "speak_mode": "commentary_and_final",
    "attention_enabled": true
  },
  "backend_options": [
    {"id": "kokoro", "available": false, "recommended": false},
    {"id": "system", "available": true, "recommended": true}
  ]
}
```

Without `--language`, inspection uses the valid configured `line_language`, then
falls back to `English`. Invalid explicit input returns versioned JSON and exit
code `2`. With `--language`, the top-level `language` is the requested preview;
`current.line_language` continues to report the actual configured language.

Create a reviewed plan such as `plan.json`:

```json
{
  "version": 1,
  "language": "Turkish",
  "tts": "system",
  "speak_mode": "commentary_and_final",
  "agent_target": "codex",
  "instruction_scope": "global",
  "attention_enabled": true,
  "project_path": null,
  "install_kokoro": false,
  "accept_kokoro_license": false,
  "install_codex_hook": true,
  "start_runtime": true,
  "test_voice": false
}
```

Apply it through bounded standard input:

```bash
jarvis-line setup apply --stdin --json < plan.json
```

```json
{
  "version": 1,
  "ok": true,
  "steps": [
    {"name": "config_write", "ok": true},
    {"name": "codex_hook", "ok": true},
    {"name": "runtime", "ok": true},
    {"name": "doctor", "ok": true}
  ],
  "instruction": {
    "target": "codex",
    "filename": "AGENTS.md",
    "scope": "global",
    "destination": "~/.codex/AGENTS.md",
    "command": "jarvis-line instructions print codex --language \"Turkish\"",
    "text": "## Jarvis Line\n..."
  }
}
```

Setup plan input is limited to `65,536` UTF-8 bytes, rejects unknown fields,
and validates backend compatibility before config or network mutation. Failure
responses remain versioned JSON on stdout with a non-zero exit code. The machine
interface returns instruction text for manual paste; it does not create or edit
agent Markdown files. Inspection returns only the current TTS, language, speech
mode, and attention-alert switch; it never echoes custom commands, command
environments, working directories, model paths, or secrets.

For an English Piper download, both `install_piper` and
`accept_piper_license` must be `true` with `"tts": "piper"`.
For a Kokoro download, both `install_kokoro` and
`accept_kokoro_license` must be `true`; otherwise the plan is rejected before
network or file activity. The bridge also rejects a `command` field. Configure
custom TTS separately with `jarvis-line tts use command --command ...`, then use
`"tts": "command"` to select that existing reviewed command.

## `init`

```bash
jarvis-line init --codex --language "English"
```

```text
Config written: ~/.codex/hooks/jarvis_line_config.json
Installed or refreshed Codex SessionStart and PermissionRequest hooks.
Jarvis Line instructions were not written automatically.
Next: choose agent and project/global scope, then run `jarvis-line instructions print agents --language "English"` and paste the output into the instruction file your agent reads.
Jarvis Line init complete.
Next: run `jarvis-line doctor` to verify the install, or start using Codex.
```

## `doctor`

```bash
jarvis-line doctor
```

```text
Jarvis Line doctor
[OK] config - ~/.codex/hooks/jarvis_line_config.json
[OK] Codex hooks.json - ~/.codex/hooks.json
[OK] watcher process - pid=12345
[OK] audio worker process - pid=12346
Selected TTS: kokoro
Next: Jarvis Line is healthy. Use `jarvis-line tts test` to test speech.
```

## `status`

```bash
jarvis-line status
```

```text
Jarvis Line status
tts: kokoro
watcher: running 12345
audio_worker: running 12346
queue_jobs: 0
cached_sessions: 2
speak_mode: final_only
```

## `cleanup`

Inspect safe, reclaimable Jarvis Line runtime artifacts without changing files:

```bash
jarvis-line cleanup status
jarvis-line cleanup status --json
```

Remove the same eligible artifacts now:

```bash
jarvis-line cleanup run
jarvis-line cleanup run --json
```

`status` is read-only: it does not delete files or update cleanup scheduling
state. This is a current human-readable `status` result:

```text
Jarvis Line cleanup status
Eligible: 12 files
Reclaimable: 2.7 MB
Skipped: 0 files
Errors: 0
Last successful cleanup: never
```

`--json` writes one JSON object to standard output. Its stable public shape is
the following; it contains aggregate counters plus the same counters for each
allowlisted category, never filesystem paths or file contents:

```json
{
  "mode": "status",
  "eligible_files": 12,
  "eligible_bytes": 2844176,
  "removed_files": 0,
  "removed_bytes": 0,
  "skipped_files": 0,
  "error_count": 0,
  "errors": [],
  "already_running": false,
  "last_success_at": null,
  "categories": {
    "generated_audio": {"eligible_files": 12, "eligible_bytes": 2844176, "removed_files": 0, "removed_bytes": 0, "skipped_files": 0, "error_count": 0},
    "rotated_logs": {"eligible_files": 0, "eligible_bytes": 0, "removed_files": 0, "removed_bytes": 0, "skipped_files": 0, "error_count": 0},
    "runtime_temp": {"eligible_files": 0, "eligible_bytes": 0, "removed_files": 0, "removed_bytes": 0, "skipped_files": 0, "error_count": 0},
    "stale_locks": {"eligible_files": 0, "eligible_bytes": 0, "removed_files": 0, "removed_bytes": 0, "skipped_files": 0, "error_count": 0}
  }
}
```

`cleanup status` and `cleanup run` exit `0` on success. `cleanup run` also exits
`0` when another cleanup is already running and it performs a safe no-op. Either
command exits `1` when `error_count > 0`, including in `--json` mode. Partial
results report aggregate file and byte totals, including `eligible`, `removed`,
and `skipped` totals, plus the complete `error_count`; they do not report each
successful deletion. The `errors` field contains at most 50 redacted error
names. Human-readable output says `Cleanup already running; no action taken.`
for the safe no-op.

Cleanup only considers fixed Jarvis Line locations: generated audio older than
10 minutes for a manual run, recognized temporary artifacts older than one
hour, rotated logs older than seven days, and stale locks only when their owner
is proven dead. It skips symlinks, unknown names, nested content, and active
or changed entries. Configuration, hook definitions, queue/state/cache files,
current logs and trace, Kokoro models and voices, custom TTS/output paths,
support reports, and other user files are excluded. For the rare failed lock
recovery, cleanup uses a bounded fixed quarantine; manual intervention is only
needed if that recovery cannot complete.

## `update`

```bash
jarvis-line update check
```

```text
Current version: 0.1.0
Latest version: 0.1.0
Jarvis Line is up to date.
```

For GitHub tag-based installs, check tags from the configured git repository:

```bash
jarvis-line update check --source git --repo https://github.com/reitenji/jarvis-line.git
```

```text
Current version: 0.1.0
Latest version: 0.1.0
Jarvis Line is up to date.
```

To check and install the latest GitHub release tag in one step:

```bash
jarvis-line update apply
```

```text
Current version: 0.1.0b1
Latest version: 0.1.0
Installing the Jarvis Line update with pip.
Next: run `jarvis-line --version` and `jarvis-line doctor`.
```

## `start`

```bash
jarvis-line start
```

```text
Config written: ~/.codex/hooks/jarvis_line_config.json
Started Jarvis Line runtime.
Next: run `jarvis-line doctor` to verify the runtime.
```

## `stop`

```bash
jarvis-line stop
```

```text
Stop requested. New launches are disabled.
Next: run `jarvis-line start` to start it again.
```

The watcher and worker exit cooperatively. Audio that already started may
finish. If an unresponsive or pre-upgrade process is still alive, the CLI
reports it instead of killing an unverified PID or starting a second worker.
When upgrading from 0.8.3, stop the old runtime **before** installing the update.
If already upgraded and a legacy process is reported, quit the verified old
application/process or log out and back in before starting the new runtime.

## `restart`

```bash
jarvis-line restart
```

```text
Stop requested. New launches are disabled.
Selected TTS: kokoro
Config written: ~/.codex/hooks/jarvis_line_config.json
Watcher launch: OK
```

## `queue`

```bash
jarvis-line queue status
```

```text
Jarvis Line queue
jobs: 0
```

## `logs`

```bash
jarvis-line logs tail watcher --lines 40
```

```text
==> ~/.codex/hooks/jarvis_line_watcher.log <==
1715520000.123 watcher-start
1715520001.456 queued-audio phase=final message_id=...
```

## `trace`

Inspect the bounded, metadata-only runtime lifecycle:

```bash
jarvis-line trace --limit 12
```

```text
Jarvis Line trace
- 1715520001000 queued message_id=abc phase=commentary session_id=4f8c2f05a921
- 1715520001400 speaking message_id=abc phase=commentary queue_delay_ms=400 backend=kokoro
- 1715520005200 completed message_id=abc phase=commentary duration_ms=3800
```

Use `--json` for the macOS app or other tools, and `--clear` to remove the trace file.

## `diagnostics`

Read the versioned Reliability Center snapshot without changing runtime state:

```bash
jarvis-line diagnostics snapshot --json
```

```json
{
  "version": 1,
  "generated_at_ms": 1715520005200,
  "health": "healthy",
  "runtime": {
    "speech_enabled": true,
    "watcher": {"state": "running", "pid": 12345},
    "worker": {"state": "idle", "pid": null, "rss_mb": null}
  },
  "queue": {
    "total": 0,
    "active": 0,
    "expired": 0,
    "stale": 0,
    "oldest_age_ms": 0,
    "phase_counts": {},
    "max_size": 8
  },
  "tts": {"backend": "system", "ready": true, "reason": "ready"},
  "deliveries": [],
  "recommendations": []
}
```

The snapshot contains process state, aggregate queue facts, TTS readiness, and
bounded delivery metadata. Message identifiers are re-hashed and session
identifiers remain short hashes. Spoken content, transcripts, session paths,
custom commands, tool arguments, answers, environment values, and credentials
are excluded.

Run only the bounded recovery action recommended by the snapshot:

```bash
jarvis-line diagnostics recover prune-expired
```

```text
Removed 2 expired or stale queue entries.
```

```bash
jarvis-line diagnostics recover restart-runtime
```

```text
Restarted the voice runtime.
```

```bash
jarvis-line diagnostics recover test-tts
```

```text
Played the fixed voice test.
```

`prune-expired` preserves active queue work and returns immediately when the
runtime lock is busy. `restart-runtime` uses the existing tracked process path.
`test-tts` always uses the fixed local sample `Jarvis line test is ready.` and
does not accept arbitrary content. Add `--json` to any recovery command for a
versioned result containing `ok`, `changed`, a safe summary, and a fresh
snapshot. Full queue clearing remains the separate explicit `queue clear`
command.

## `emit`

Submit a spoken event from any agent adapter:

```bash
jarvis-line emit --source claude --session session-123 --phase final --line "The task is complete."
```

```text
Queued Jarvis Line event for claude.
```

For the versioned standard-input format, see [EVENT-PROTOCOL.md](EVENT-PROTOCOL.md).

Submit an explicit input-required alert from a third-party adapter:

```bash
jarvis-line emit \
  --source claude \
  --session session-123 \
  --phase attention \
  --attention-type input_required \
  --line "Your deployment choice is required."
```

```text
Queued Jarvis Line event for claude.
```

Attention events are accepted only when `attention_enabled` is true. A valid
event still exits `0` when speech, quiet-time, or runtime policy intentionally
skips playback.

## `piper`

The app can install the English voice without a terminal. The equivalent CLI
workflow is:

```bash
jarvis-line piper install --accept-license
jarvis-line piper verify
jarvis-line tts use piper
jarvis-line piper status
```

`install` downloads and verifies the voice files. The native package already
includes the inference library. `verify`
checks the downloaded assets; `status` checks readiness without speaking.
See the [Piper guide](TTS.md#piper) for the model source.

## `kokoro`

Fast readiness check:

```bash
jarvis-line kokoro status
```

```text
Kokoro: ready
```

Download the pinned upstream model assets after reviewing and accepting their
Apache-2.0 license:

```bash
jarvis-line kokoro download --accept-license
```

```text
Verified Kokoro model files.
```

Verify configured files against the pinned official size and SHA-256 manifest:

```bash
jarvis-line kokoro verify
```

```text
Kokoro: verified
```

`download` writes only to Jarvis Line's managed model directory and activates
those paths after both assets succeed. It preserves an existing mismatched
managed file unless `--force` is supplied. `--force` still replaces it only
after the new temporary file passes integrity verification. Custom models are
supported through manual configuration but will not match the official manifest
unless they are byte-for-byte the pinned release assets.

## `support-report`

```bash
jarvis-line support-report --output ./jarvis-line-issue.md
```

```text
Wrote support report: ./jarvis-line-issue.md
Next: review this markdown, then paste the relevant parts into your issue.
```

The shareable report includes aggregate queue counts and known diagnostic events,
not spoken-line previews, custom command arguments, or environment values.
It is never uploaded automatically.

## `install`

```bash
jarvis-line install codex
```

```text
Installed or refreshed Codex SessionStart and PermissionRequest hooks.
```

## `uninstall`

On macOS, use **Settings** in the installed app to remove a downloaded voice or perform a clean uninstall. Moving only the app to the Trash does not remove its downloaded models. The bundled CLI exposes the same data cleanup for advanced use:

```bash
jarvis-line voice list --json
jarvis-line voice uninstall piper --yes --json
jarvis-line voice uninstall-app --yes --json
```

The list reports which app-managed voices are removable. The two removal commands return an `ok` flag and a `detail` message; neither trashes the running app. Use the app for the final move to Trash. Unmanaged CLI installs, custom model paths and agent instructions are preserved.

To disconnect the standalone Codex integration only:

```bash
jarvis-line uninstall codex
```

```text
Removed 1 Codex hook(s).
```

## `migrate-config`

```bash
jarvis-line migrate-config
```

```text
Wrote migrated config: ~/.codex/hooks/jarvis_line_config.json
Next: run `jarvis-line doctor`.
```

## `config`

```bash
jarvis-line config get tts
```

```text
kokoro
```

```bash
jarvis-line config set final_chime_volume 0.6
```

```text
Set final_chime_volume = 0.6
```

## `instructions`

```bash
jarvis-line instructions print agents --language "English"
```

```markdown
## Jarvis Line

Jarvis Line is enabled for this agent.

Every final assistant response must include exactly one spoken status line using this format:

`Jarvis line: <one short spoken summary>`
```

## `tts`

To check native Piper or Kokoro synthesis **without playing sound**, use the
packaged CLI and choose a new file name:

```console
$ jarvis-line tts render --output sample.wav --text "The voice is ready."
Rendered sample.wav
```

Existing files are never overwritten. Normal in-memory playback does not
require this export.

```bash
jarvis-line tts test --text "Jarvis line test is ready."
```

```text
stream://played
*sound plays*
```

Some system TTS backends may simply play audio and exit without printing extra terminal output.

Timing notes:

- `jarvis-line tts test` measures the full command duration, including synthesis and playback.
- In local macOS dogfood testing, a short Kokoro test line took about `8.24s` end to end.
- The same short line with system TTS took about `3.94s` end to end.
- For queued Jarvis lines, Kokoro typically started the first audible audio chunk in about `2.1s` to `3.2s`; the remaining time was the spoken line itself.
