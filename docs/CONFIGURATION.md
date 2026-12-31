# Jarvis Line Configuration

The development desktop and CLI share one active settings file. Run
`jarvis-line storage paths --json` to see `active_config` and the default locations.
The v1.4.0 downloads predate this command.

| Platform | Default settings |
| --- | --- |
| macOS | `~/Library/Application Support/Jarvis Line/config.json` |
| Windows | `%LOCALAPPDATA%\Jarvis Line\config.json` |
| Linux | `$XDG_CONFIG_HOME/jarvis-line/config.json` or `~/.config/jarvis-line/config.json` |

The [storage guide](STORAGE.md) covers linked files, private copies, managed
downloads, legacy settings and rollback. Use these commands to inspect your settings.

```bash
jarvis-line config get
jarvis-line config get tts
jarvis-line config get speak_mode
```

Inspect default configs and supported fields:

```bash
jarvis-line config defaults
jarvis-line config defaults kokoro
jarvis-line config schema
jarvis-line config schema system
jarvis-line config contract
```

`config contract` prints the versioned defaults, field metadata, backend capabilities, and controlled UI options used by the CLI and shared Windows and Mac desktop.

Change common settings:

```bash
jarvis-line config set speak_mode final_only
jarvis-line config set line_prefixes "Jarvis line:,Friday line:"
jarvis-line config set quiet_hours 22:00-08:00
jarvis-line config set max_spoken_chars 240
jarvis-line config set volume 0.7
jarvis-line config set message_template "Jarvis says: {line}"
jarvis-line config set fallback_tts system
jarvis-line config set quiet_days saturday,sunday
jarvis-line config set speech_enabled false
jarvis-line config set attention_enabled true
jarvis-line config set final_chime_enabled false
jarvis-line config set final_chime_volume 0.6
jarvis-line config set cleanup_enabled false
jarvis-line config set cleanup_interval_hours 168
```

## Assistant settings

Choose **Integrations** for connections and **Speech** for each assistant’s tab. The CLI provides [the same settings](COMMANDS.md#integrations) on Windows, macOS and Linux. Defaults apply when a preference is absent. Explicitly saved values survive an upgrade.

| Setting | Codex | Claude Code |
| --- | --- | --- |
| Speak updates (`enabled`) | On | Off until you opt in |
| Speak mode (`speak_mode`) | `inherit` | `inherit` |
| Include subagents (`subagents`) | Off | Off |
| Direct hooks (`registered`) | Reports the actual registration | Reports the actual registration |

`inherit` follows the global speech mode. Choose `commentary_only` for progress, `final_only` for completions, `commentary_and_final` for progress and completions, `requests_only` for permission and input requests on Codex or Claude Code, or `off` to silence that assistant. Global mute, global `off` and quiet hours still apply. A delegated session can stay silent while its parent announces the result.

**Apply** saves edited speech controls without changing hooks. **Connect** registers direct hooks and enables speech for that assistant. First setup for another assistant leaves Codex disabled until you connect or enable it. The [Codex plugin](CODEX-PLUGIN.md) is an independent option for Codex.

## Desktop preferences

Set these in the [shared desktop](../apps/desktop/README.md#speech-and-playback). The table lists the stored values for troubleshooting.

| Key | Supported values |
| --- | --- |
| `desktop_theme` | `system` (default), `light` or `dark` |
| `game_mode` | `off` (default), `auto` for full-screen apps or `on` for attention alerts only |
| `repeat_window_seconds` | `0` (off by default), `5`, `15`, `30` or `60` |
| `output_device` | An [audio device ID](COMMANDS.md#audio-devices) or an empty string for the system default |
| `integration_<agent>_volume_percent` | Assistant volume from 0 to 100. A matching project volume takes priority. |
| `integration_<agent>_announce_speaker` | `off` (default), `on_change` or `every_update`. This setting is independent for `codex`, `claude` and `antigravity`. |
| `integration_<agent>_announce_project` | `off` (default), `on_change` or `every_update`. The working folder name is independent of the speaker label. |
| `integration_<agent>_attention_enabled` | Boolean request preference for Codex or Claude Code. |
| `integration_<agent>_request_kind` | `both` (default), `permission_request` or `input_required`. Applies to enabled requests, including in `requests_only` mode. |
| `integration_codex_instruction_mode`, `integration_claude_instruction_mode` | [Instruction mode](../apps/desktop/README.md#instruction-mode) for each assistant. An absent field means `manual`. First desktop setup proposes `automatic`. Choose `automatic` to share speech directions at session start or `off` to stop sending them. |
| `speech_profiles` | Local [assistant profiles](../apps/desktop/README.md#assistant-profiles), keyed by assistant and language. A pinned language overrides the shared language for one assistant. A profile voice takes priority over its Piper override. Style and extra directions go into copied instructions or the optional SessionStart context. |
| `codex_piper_model`, `claude_piper_model` | Legacy fallback path to a local `.onnx` model with its matching `.onnx.json` file alongside it. An empty string uses the shared voice. |
| `project_rules` | Up to 64 unique folders. Each rule has an absolute `path`, a `mode` (`inherit`, `off`, `final_only` or `commentary_and_final`) and optional `volume_percent` from 0 to 100. |

The runtime maintains `snooze_until_ms` and `silence_before_ms` for pauses and stopped speech. [Portable settings](../apps/desktop/README.md#portable-settings) leave these timestamps, model paths, project rules and device selections on the original machine.

## Common Settings

| Setting | Default | Meaning |
|---|---:|---|
| `tts` | `kokoro` | Runtime preset. On a fresh profile the desktop assistant offers the installed system voice first. |
| `speak_mode` | `final_only` | Speak final responses only, commentary and final, or off |
| `line_prefixes` | `["Jarvis line:"]` | Prefixes accepted as spoken lines |
| `speak_without_prefix` | `false` | Retired. Old values are ignored. Normal replies must have a visible, marked summary. |
| `line_language` | `English` | Expected language for spoken lines |
| `max_spoken_chars` | `240` | Fallback character limit for spoken summaries |
| `integration_<assistant>_max_spoken_chars` | Inherited | Per-assistant limit for progress and final summaries across languages. Permission alerts and questions retain their own input safeguards and ignore this limit. Replace `<assistant>` with `codex`, `claude` or `antigravity`. The desktop offers 120, 180, 240 and 300. Zero disables clipping. |
| `quiet_hours` | `null` | Optional time range where speech is skipped |
| `quiet_days` | `[]` | Optional days where speech is skipped |
| `message_template` | `{line}` | Template for spoken output. See [message template](#message-template). |
| `fallback_tts` | `null` | Fallback backend if the selected TTS fails |
| `max_queue_size` | `8` | Maximum queued audio jobs |
| `dedupe_window_seconds` | `null` | Optional duplicate suppression override |
| `warm_tts` | `true` | Prepare the selected Piper or Kokoro voice while listening. Disable to release the model after synthesis. |
| `audio_worker_idle_exit_seconds` | `60` | Idle worker timeout in seconds. Suspended while keeping a working local model ready for a live watcher. |
| `audio_worker_max_rss_mb` | `512` | Soft memory threshold in MiB. Finish the current line and hand pending work to a new worker. Set to `0` to disable. |
| `speech_enabled` | `true` | Global/project switch for speech |
| `attention_enabled` | `false` | Speak opt-in permission and input-required alerts |
| `final_chime_enabled` | `true` | Play a short, gentle cue immediately before final speech |
| `final_chime_volume` | `1.0` | Independent final cue volume from `0.0` (silent) to `1.0` (original level) |
| `cleanup_enabled` | `true` | Run bounded automatic cleanup when maintenance is due |
| `cleanup_interval_hours` | `24` | Automatic cleanup frequency: Daily (`24`) or Weekly (`168`) |
| `debug_content_logging` | `false` | Include spoken text in local legacy logs; the structured trace remains metadata-only |
| `volume` | `0.7` | Playback volume where supported |
| `final_trigger_mode` | `notify` | Trigger strategy for final responses |


## Message template

On macOS, Linux and Windows, `message_template` shapes every spoken line. It accepts three placeholders.

| Placeholder | Spoken as |
|---|---|
| `{line}` | The sentence from the assistant |
| `{assistant}` | `Codex`, `Claude` or `Antigravity` |
| `{project}` | The name of the session's working folder, for example `jarvis line` for `~/dev/jarvis-line` |

```bash
jarvis-line config set message_template "{assistant} in {project}: {line}"
```

With that template you hear “Claude in jarvis line: The tests pass.”

The default `{line}` leaves out both labels. If you include `{project}`, the spoken line contains up to 48 characters of the working folder's name. Hyphens, underscores and dots become spaces. The full path is excluded. The [local queue and any custom TTS provider](../PRIVACY.md#playback-controls-and-portable-settings) receive the rendered line, including any labels.

With the example above, a missing project gives “Claude: The tests pass.” If neither label is known, only the sentence remains. Events sent with `emit` have no working folder. A recognized `--source` such as `codex` supplies the assistant label. Other sources leave it blank.

### Speaker announcements

In the development build, use [Assistants → Announce speaker or Announce project](../apps/desktop/README.md#speaker-announcements) or set the corresponding keys. For example, to identify Codex on switches without naming a folder, use the following command.

```bash
jarvis-line config set integration_codex_announce_speaker on_change
jarvis-line config set integration_codex_announce_project off
```

The old project toggle inherits its previous effective frequency. If either setting was off, the old toggle stays silent. **On change** compares spoken folder names across chats. Unavailable folder names are skipped.

The current speaker changes only after successful playback. The app reuses local numbers for up to 128 recent speakers. A number belongs to a session, including a separate session for a subagent. Roles come from recognized metadata. The app never reads a raw session ID or an arbitrary nickname aloud.

Explicit `{assistant}` and `{project}` placeholders still apply to every eligible message. They suppress the corresponding extra label in the announcement. The summary limit applies only to the progress or final message inside `{line}`. Speaker names, chat numbers, project names and other template text do not use any of that allowance.

## Storage Cleanup

Automatic cleanup is enabled by default. **Reliability** offers daily (`24`) or weekly (`168`) cleanup. Choose **Review storage** to see the eligible items before a manual cleanup. Turning off the schedule leaves manual cleanup available.

Use [the cleanup command](COMMANDS.md#cleanup) to review eligible temporary
files and rotated logs. [Retention rules](STORAGE.md#retention) protect
models, settings, backups and retained exports. A storage switch turns off
scheduled cleanup until you enable it again.

## Attention Alerts

The global `attention_enabled` flag defaults to `false`. Under **Speech → When to speak**, enable **Permission requests** and **Questions for you** separately for Codex or Claude Code. If only requests are selected, the assistant uses `requests_only`. An assistant’s explicit preference overrides the global alert preference. Older setups with alerts enabled keep both types.

Codex `PermissionRequest` hooks announce actions routed to the user. Requests handled by `auto_review` or the legacy `guardian_subagent` remain silent. The watcher recognizes structured `request_user_input` and `request_user_input_async` questions. Answering before playback cancels queued question audio. See the [event protocol](EVENT-PROTOCOL.md).

When [Claude Code](CLAUDE-CODE.md) is enabled, its permission requests and eligible `AskUserQuestion` events can also trigger attention alerts.

Questions and permission alerts ignore the summary length limit. A question starts with a localized prompt, such as “Your input is needed”. The input safety checks still apply before adding that prompt.

`final_only` still allows enabled attention alerts. Setting `speak_mode = off` or `speech_enabled = false` suppresses them. The
toggle does not expose custom templates or raw request formatting rules.

## Final Chime

`final_chime_enabled` is a strict boolean and defaults to `true`, including for
existing configuration files that do not contain the key. The cue plays only
before an eligible final line; commentary, attention alerts, warm-up, replaced
jobs, and stale jobs remain silent. Disable it from **Settings → Completion chime** on Windows or Mac or with `jarvis-line config set
final_chime_enabled false`.

`final_chime_volume` controls the cue independently from spoken-output
`volume`. It accepts only numbers from `0.0` through `1.0`; for example,
`jarvis-line config set final_chime_volume 0.6` selects 60%. The default `1.0`
preserves the original gentle cue. The desktop app offers **Settings → Chime volume** in 5% steps.

The short waveform is generated locally, uses no network service or additional
TTS model, and leaves no retained audio file after playback. Volume is encoded
into the generated WAV, so it does not depend on platform-player volume support
and behaves consistently on macOS, Windows, and Linux. A chime playback failure
is logged and does not prevent final speech.

## Prefixes

```bash
jarvis-line config prefix list
jarvis-line config prefix add "Friday line:"
jarvis-line config prefix remove "Friday line:"
```

## Profiles

```bash
jarvis-line config profile save work
jarvis-line config profile list
jarvis-line config profile use work
jarvis-line config profile delete work
```

## Default Kokoro Config

This example uses the managed macOS model paths. Check `config defaults kokoro` on your platform.

```json
{
  "tts": "kokoro",
  "speak_mode": "final_only",
  "attention_enabled": false,
  "final_chime_enabled": true,
  "final_chime_volume": 1.0,
  "cleanup_enabled": true,
  "cleanup_interval_hours": 24,
  "line_prefixes": ["Jarvis line:"],
  "speak_without_prefix": false,
  "line_language": "English",
  "max_spoken_chars": 240,
  "quiet_hours": null,
  "audio_worker_idle_exit_seconds": 60,
  "audio_worker_max_rss_mb": 512,
  "debug_content_logging": false,
  "model_path": "~/Library/Application Support/Jarvis Line/Voices/Kokoro/models/kokoro-v1.0.onnx",
  "voices_path": "~/Library/Application Support/Jarvis Line/Voices/Kokoro/models/voices-v1.0.bin",
  "voice": "bm_george:70,bm_lewis:30",
  "lang": "en-gb",
  "speed": 1.08,
  "volume": 0.7,
  "play_by_default": true,
  "final_trigger_mode": "notify",
  "playback_mode": "tempfile",
  "fallback_playback_mode": "tempfile",
  "delete_after_play": true
}
```

## Default System Fallback Config

If Kokoro is not ready, or if the user chooses not to use Kokoro, `system` is the recommended default fallback. `setup --default` keeps the behavior defaults and switches only the TTS-specific shape:

```json
{
  "tts": "system",
  "speak_mode": "final_only",
  "attention_enabled": false,
  "final_chime_enabled": true,
  "final_chime_volume": 1.0,
  "cleanup_enabled": true,
  "cleanup_interval_hours": 24,
  "line_prefixes": ["Jarvis line:"],
  "speak_without_prefix": false,
  "line_language": "English",
  "max_spoken_chars": 240,
  "quiet_hours": null,
  "volume": 0.7,
  "play_by_default": true,
  "final_trigger_mode": "notify",
  "delete_after_play": true,
  "system_voice": null,
  "system_rate": null
}
```

## Changing settings safely

Use Settings or `jarvis-line config set` to change a preference. A direct edit
can invalidate an ownership record and block further changes. Keep both files
if validation fails and run `jarvis-line doctor` before proceeding.

- Do not store API keys directly in the config.
- Keep `debug_content_logging` disabled unless you are actively diagnosing a local problem.
- Put API keys in environment variables or in your own wrapper script.
- Use `jarvis-line tts capabilities` before adding backend-specific fields.

Example quieter config:

```json
{
  "tts": "system",
  "speak_mode": "final_only",
  "attention_enabled": false,
  "line_prefixes": ["Jarvis line:"],
  "speak_without_prefix": false,
  "line_language": "English",
  "max_spoken_chars": 160,
  "quiet_hours": "22:00-08:00",
  "volume": 0.5,
  "play_by_default": true,
  "final_trigger_mode": "notify",
  "delete_after_play": true,
  "system_voice": null,
  "system_rate": null
}
```

## Config Migration

If the development CLI finds a single legacy settings file, it can read it.
To make changes, follow the [reviewed switch](STORAGE.md#switch-an-existing-installation)
starting with `jarvis-line storage migrate --preview`. Keep the original files
and the backup. The [rollback](STORAGE.md#roll-back-safely) also starts muted.
