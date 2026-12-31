# Jarvis Line Command Reference

Jump to [setup](#setup), [integrations](#integrations), [agent instructions](#instructions), [voice testing](#tts),
[status](#status), [diagnosis](#doctor), or [support reports](#support-report).
Outputs are examples. Paths, voices and process IDs will vary.

Use the CLI bundled with your desktop app. On Mac, replace `jarvis-line` with
`"/Applications/Jarvis Line.app/Contents/Resources/runtime/bin/jarvis-line"`.
In Windows PowerShell, use `& "$env:LOCALAPPDATA\Programs\Jarvis Line\bin\jarvis-line.exe"`
for the MSI installation or `.\bin\jarvis-line.exe` from the extracted portable folder.

The storage examples use the development CLI on macOS. See [Storage](STORAGE.md)
for Windows and Linux paths. The v1.4.0 downloads predate the `storage` commands.

## `help`

```bash
jarvis-line help
```

Use `jarvis-line help COMMAND` for a command synopsis.

## `setup`

Recommended interactive setup:

```bash
jarvis-line setup
```

Choose Codex during guided setup to install its hooks. The CLI also asks for
the language, voice and speech mode. A missing managed English voice requires
separate download and license consent. Review the settings and type `yes` at
the final prompt to apply them. Setup prints agent instructions for you to
review and paste; it does not edit Markdown.

For non-interactive local defaults:

```bash
jarvis-line setup --default
```

On a fresh configuration this selects Kokoro when English is requested and the
model is ready; otherwise it selects the system voice. It starts the runtime
without downloading a voice.

### Machine Setup Interface

The following commands are for native apps and automation. For guided setup,
open **General → Setup Assistant** in the [Mac](../apps/macos/JarvisLine/README.md)
or [Windows](../apps/windows/README.md) desktop app.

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

Use `jarvis-line setup inspect --json --with-status` for a read-only desktop
refresh. The response includes the current controls and a `status` object
with watcher, audio worker and queue state. No voice test or repair runs.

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

The development desktop adds two optional fields together to the version 1 request. For example, `"profile_voice": {"tts":"system","system_voice":"Yelda"}` pairs with `"instruction_mode":"automatic"` for a Turkish Codex profile. The engine must match `tts`. Automatic and Off require global scope. Antigravity requires Manual. Reapplying a profile preserves existing global playback preferences and other assistants. The desktop checks model selections against the local library. Omitting both fields keeps the original global setup behavior.

Setup plan input is limited to `65,536` UTF-8 bytes, rejects unknown fields,
and validates backend compatibility before config or network mutation. Failure
responses remain versioned JSON on stdout with a non-zero exit code. The machine
interface returns instruction text for manual paste and leaves Markdown files
untouched. Windows inspection and Unix inspection with `--with-status` include
extra desktop settings such as
`current.command_editor`, which can contain your custom executable and
arguments. Keep raw inspection output private. Use a reviewed
[support report](#support-report) for issue reports.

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

This configures the native runtime, installs the Codex hooks and prints
instructions to review and paste. Run `jarvis-line doctor` to check it.

## `doctor`

```bash
jarvis-line doctor
```

```text
Jarvis Line doctor
[OK] config - ~/Library/Application Support/Jarvis Line/config.json
[OK] Codex hooks.json - ~/.codex/hooks.json
[OK] watcher process - pid=12345
[OK] audio worker process - pid=12346
Selected TTS: kokoro
Next: Jarvis Line is healthy. Use `jarvis-line tts test` to test speech.
```

## `audio devices`

```sh
jarvis-line audio devices --json
```

List local playback devices without playing a test tone. The `devices` array contains an `id` and display `name` for each endpoint on Windows or macOS. Linux returns an empty array. Use **Settings → Output device** to save a selection. An empty `output_device` follows the system default. If an explicit device is missing, Jarvis skips playback to avoid sending speech to other speakers.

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

On macOS and Linux, `jarvis-line maintenance status --json` checks only
whether cleanup or an update check is due. It does not scan generated files,
delete anything or contact GitHub.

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

Cleanup considers verified, abandoned private audio jobs after ten minutes,
recognized temporary writes after an hour and rotated logs after seven days.
It skips active files, changed entries, links and unrecognized content.
Settings, snapshots, backups, voices, retained exports and old model directories
stay in place. See [retention](STORAGE.md#retention) for details.

## `update`

On Windows and Mac, **Updates → Check now** in the desktop app checks the latest stable GitHub release. After confirmation, Jarvis verifies the download against the release asset’s size and SHA-256 digest. [Desktop upgrade steps](../apps/desktop/README.md#updates) vary by package.

The CLI offers a separate version check.

```bash
jarvis-line update check
```

```text
Current version: 1.4.0
Latest version: 1.4.0
Jarvis Line is up to date.
```

On macOS and Linux you can explicitly check the repository's release tags:

```bash
jarvis-line update check --source git --repo https://github.com/reitenji/jarvis-line.git
```

On macOS and Linux, checks read version tags from the configured HTTPS Git
repository. A stored `pypi` source now uses Git without rewriting the settings
file or contacting the old package index. The repository and ref are preserved;
as before, version checks compare tags rather than checking out the ref.
`update_git_repo` and the one-time `--repo` override must be HTTPS URLs
without user information, a query string, or a fragment. Use a repository
that can be read anonymously; set `update_git_repo` to `null` to restore the
default. An invalid stored URL is hidden from effective settings and rejected
before Git runs. Replace or clear it before saving other settings.
Windows checks the official GitHub release for the Windows archive regardless
of this setting and does not support a repository override.
The CLI commands `update apply` and `update install` print manual upgrade instructions and exit with status 1. For a manual upgrade, stop the runtime, quit the desktop app if open, and install the new package. For a portable archive, extract the whole package into a new folder and reconnect any hooks that refer to the previous path.

## `start`

```bash
jarvis-line start
```

Run `jarvis-line status` to check the listener. Use `jarvis-line storage paths --json` to inspect the active settings and runtime paths. Starting the listener does not migrate settings.

## `stop`

```bash
jarvis-line stop
```

Use `jarvis-line status` to confirm shutdown before migrating or updating.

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

This requests a restart using the current settings. For a storage transition, stop the runtime and follow the [reviewed procedure](STORAGE.md#switch-an-existing-installation).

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
==> ~/Library/Logs/Jarvis Line/jarvis_line_watcher.log <==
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

Use `--json` for structured output and `--clear` to remove the trace file.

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

## `notify`

The development runtime accepts a [Codex Stop](https://learn.chatgpt.com/docs/hooks) event on standard input. A custom Stop hook can run `jarvis-line notify` with the absolute path to the CLI. It must pass the original JSON on standard input. A valid session ID and a marked summary in `last_assistant_message` are required. Empty or unmarked Stop messages leave the queue unchanged.

On macOS and Linux, a legacy completion notification without an answer no longer replays the last cached summary. Keep the watcher running or send a fresh marked answer. Explicit progress phases are ignored by this command.

Direct setup and the bundled plugin still register SessionStart and PermissionRequest. Stop is optional. The watcher continues to handle progress and completions. Stop and the watcher share the same delivery checks and duplicate window. Leave duplicate filtering enabled when using both.

## `emit`

To test a Codex status update manually, submit a spoken event.

```bash
jarvis-line emit --source codex --session session-123 --phase final --line "The task is complete."
```

```text
Queued Jarvis Line event for codex.
```

For the versioned standard-input format, see [EVENT-PROTOCOL.md](EVENT-PROTOCOL.md).

To test an input-required alert, enable attention alerts and submit an explicit event.

```bash
jarvis-line emit \
  --source codex \
  --session session-123 \
  --phase attention \
  --attention-type input_required \
  --line "Your deployment choice is required."
```

```text
Queued Jarvis Line event for codex.
```

Attention events require enabled request alerts or the assistant’s `requests_only` mode. A valid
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

`download` installs the model pair in the managed voice directory.
Select the voice with `jarvis-line tts use kokoro`. The native CLI also
recognizes `kokoro install-deps` for compatibility; it reports that the
libraries are bundled and installs nothing. For custom model paths and
official asset verification, see the [Kokoro recipe](recipes/kokoro.md).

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

## `integrations`

Read speech preferences and direct hook registration for Codex and Claude Code on Windows, macOS or Linux.

```sh
jarvis-line integrations get --json
```

Patch only the settings you want to change. This example keeps Codex completions audible, silences delegated sessions, and sets the mode to use if you enable Claude Code later.

```sh
echo '{"codex":{"speak_mode":"final_only","subagents":false},"claude":{"speak_mode":"commentary_and_final"}}' | jarvis-line integrations patch --stdin --json
```

`enabled` and `subagents` take booleans. `speak_mode` accepts `inherit`, `final_only`, `commentary_only`, `commentary_and_final`, `requests_only` or `off`. Codex and Claude Code can report requests. `registered` is read-only. A patch returns the resulting state of both assistants. It leaves the hook registrations alone. See [assistant settings](CONFIGURATION.md#assistant-settings).

## `install`

Use this command for direct Codex hooks. If you already use the
[shared plugin](CODEX-PLUGIN.md), you can skip this step.

```bash
jarvis-line install codex
```

```text
Installed or refreshed Codex SessionStart and PermissionRequest hooks.
```

For [Antigravity](ANTIGRAVITY.md) on macOS and Linux from `main`, run `jarvis-line install antigravity` and paste the `agents` instruction block into `AGENTS.md`. This command is unavailable in v1.4.0 and on Windows.

For [Claude Code](CLAUDE-CODE.md), register its hooks and opt in to spoken updates. Review the printed block and paste it into `CLAUDE.md`.

```sh
jarvis-line install claude
jarvis-line instructions print claude --language "English"
```

Start a new local session after changing hooks or instructions. Use `jarvis-line start` if the watcher is stopped.

## `uninstall`

Remove Claude Code hooks and disable transcript speech for Claude Code with `jarvis-line uninstall claude`. This leaves Codex settings in place.

Use **Speech → Voice Library → Installed → Manage** to remove an eligible
download. On macOS the bundled CLI also provides a confirmed cleanup step
before removing the app. Review the list before running cleanup.

```bash
jarvis-line voice list --json
jarvis-line voice uninstall-app --yes --json
```

The default keeps settings, backups, personal voices and downloads.
Add `--remove-voices` only to remove verified, unused official downloads.
For a single eligible download use `jarvis-line voice uninstall piper --yes --json`.
Check `ok` and `detail` before moving the Mac app to Trash. On Windows use
[Windows Settings or the portable removal steps](../apps/windows/README.md#remove-jarvis-line).

To disconnect the standalone Codex integration only:

```bash
jarvis-line uninstall codex
```

```text
Removed 1 Codex hook(s).
```

## `storage`

```bash
jarvis-line storage paths --json
jarvis-line storage migrate --preview
```

Inspect the active settings, runtime and log locations. Stop the listener and
close every manager before a transition. Follow the [storage guide](STORAGE.md)
to review and apply a specific proof. To switch the runtime back, start with
`jarvis-line storage rollback --preview`. Both operations keep speech disabled.
The old command to remove legacy settings is retired.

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

### Recover a changed volume device number

Development CLI on macOS and Linux only. Use this only after a known volume remount where the settings directory and files kept their original inodes. Quit writers and back up the entire settings directory, including hidden files, before applying a repair.

1. Run `jarvis-line config recover-ownership --check`. This reads the existing ownership record, directory and recorded files. It checks ownership, permissions, inode identities and file hashes. A successful check prints a proof and a proposed backup name without writing either file.
2. Review that result. Only for the same confirmed remount, run `jarvis-line config recover-ownership --apply <proof>` with the returned proof. The CLI rechecks the evidence, backs up the exact old record and updates only the recorded device numbers. Keep the backup private.
3. Reopen Settings and confirm that a saved preference survives a restart. If either command fails, stop and inspect the original backup and any concurrent edits. Never delete or regenerate the ownership record to force a save.

An existing link to the exact primary settings path can coexist with ordinary saves. The app retains a previously recorded file only when its identity and contents still match. A link never proves ownership. If a competing legacy file or a changed link is detected, preserve both locations and review them before retrying.

In-place repair still refuses legacy settings links and files, including a separate legacy profile file. On Mac, use the isolated import below for portable preferences. If its destination is occupied, leave that copy intact. A separately reviewed backup can be imported in a fresh private staging area. Recheck project mute rules and select local models again while speech and connections are off.

### Preview an isolated settings import on Mac

Development CLI only. Use this when the original file cannot be proven to belong to the app. The active configuration and its ownership record stay in place. This flow has no activation step.

1. Run `jarvis-line config import-preferences --preview` to read only the primary `~/Library/Application Support/Jarvis Line/config.json`. Review the source, target, counts by category, excluded items and safety overrides. The preview prints a local proof without printing preference values. Keep the proof private. No directory is created.
2. Only after reviewing the preview and verifying a separate backup, use `jarvis-line config import-preferences --stage <proof>` to create an **inactive** copy in `~/Library/Application Support/Jarvis Line Import`. A changed source or existing destination stops the operation. Review a new preview if the source changed.
3. Leave the active directory and old hooks alone. To cancel, leave the inactive copy unused. Never merge the two directories, overwrite an existing file or transplant a receipt. An interruption can leave an ignored private staging directory. Inspect it separately before cleanup.

The reader requires a private, unlinked regular file (0600, at most 64 KiB) in the user's private app directory (0700). It rejects ambiguous JSON, invalid preference values and redirected paths. It never reads a fallback through legacy links. Only the new file receives a new ownership record. The new directory appears in one no-overwrite rename.

The copy can retain language, style, selected system voices, per-assistant speech options, volume and quiet hours. It starts with system TTS and disables speech, connections, scheduled cleanup and updates. Local model paths, external commands, custom instructions, project rules, named backup profiles, hook registrations and trust choices stay out. Select local voices again before any separately authorized activation.

## `instructions`

Choose the matching target and paste the printed block into `AGENTS.md` for Codex or `CLAUDE.md` for Claude Code.

```bash
jarvis-line instructions print codex --language "English"
jarvis-line instructions print claude --language "English"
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
jarvis-line tts test --assistant codex --text "Testing the saved Codex voice."
```

This tests the selected voice on the actual output device; terminal output
depends on the backend. Use `tts render` for a silent model check.
