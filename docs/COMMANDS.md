# Jarvis Line Command Reference

Jump to [setup](#setup), [integrations](#integrations), [agent instructions](#instructions), [voice testing](#tts),
[status](#status), [diagnosis](#doctor), or [support reports](#support-report).
Outputs are examples. Paths, voices and process IDs will vary.

Use the CLI bundled with your desktop app. On Mac, replace `jarvis-line` with
`"/Applications/Jarvis Line.app/Contents/Resources/runtime/bin/jarvis-line"`.
In Windows PowerShell, use `& "$env:LOCALAPPDATA\Programs\Jarvis Line\bin\jarvis-line.exe"`
for the MSI installation or `.\bin\jarvis-line.exe` from the extracted portable folder.

Examples showing settings under `~/.codex/hooks/` refer to Windows or legacy
installs; Linux now uses the XDG config directory. See [Configuration](CONFIGURATION.md)
for each platform's active config and model paths.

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
[OK] config - ~/.codex/hooks/jarvis_line_config.json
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

List local playback devices without playing a test tone. The `devices` array contains an `id` and display `name` for each endpoint on Windows or macOS. Linux returns an empty array. Use **Voice → Output device** to save a selection. An empty `output_device` follows the system default. If an explicit device is missing, Jarvis skips playback to avoid sending speech to other speakers.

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

Windows cleanup covers eligible rotated logs only. On Mac and Linux,
cleanup considers fixed Jarvis Line locations with generated audio older than
10 minutes for a manual run, recognized temporary artifacts older than one
hour, rotated logs older than seven days, and stale locks only when their owner
is proven dead. It skips symlinks, unknown names, nested content, and active
or changed entries. Configuration, hook definitions, queue/state/cache files,
current logs and trace, Kokoro models and voices, custom TTS/output paths,
support reports, and other user files are excluded. For the rare failed lock
recovery, cleanup uses a bounded fixed quarantine; manual intervention is only
needed if that recovery cannot complete.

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

`enabled` and `subagents` take booleans. `speak_mode` accepts `inherit`, `final_only`, `commentary_and_final` or `off`. `registered` is read-only. A patch returns the resulting state of both assistants. It leaves the hook registrations alone. See [assistant settings](CONFIGURATION.md#assistant-settings).

## `install`

Use this command for direct Codex hooks. If you already use the
[shared plugin](CODEX-PLUGIN.md), you can skip this step.

```bash
jarvis-line install codex
```

```text
Installed or refreshed Codex SessionStart and PermissionRequest hooks.
```

For [Antigravity](ANTIGRAVITY.md) on macOS and Linux, run `jarvis-line install antigravity` and paste the `agents` instruction block into `AGENTS.md`.

For [Claude Code](CLAUDE-CODE.md), register its hooks and opt in to spoken updates. Review the printed block and paste it into `CLAUDE.md`.

```sh
jarvis-line install claude
jarvis-line instructions print claude --language "English"
```

Start a new local session after changing hooks or instructions. Use `jarvis-line start` if the watcher is stopped.

## `uninstall`

Remove Claude Code hooks and disable transcript speech for Claude Code with `jarvis-line uninstall claude`. This leaves Codex settings in place.

Use **Voice → Voice options** on either desktop to remove an eligible download. On macOS, the bundled CLI also offers explicit app-data cleanup. Review the list first. The last command requests removal of all eligible app-managed data, including settings and models.

```bash
jarvis-line voice list --json
jarvis-line voice uninstall piper --yes --json
jarvis-line voice uninstall-app --yes --json
```

The list reports which app-managed voices are removable. Check the `ok` flag and `detail` in the result, then quit the Mac app and move it to Trash. Unmanaged CLI installs, custom model paths and agent instructions are preserved. On Windows, use [Windows Settings or the portable removal steps](../apps/windows/README.md#remove-jarvis-line).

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
```

This tests the selected voice on the actual output device; terminal output
depends on the backend. Use `tts render` for a silent model check.
