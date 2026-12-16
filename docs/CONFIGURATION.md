# Jarvis Line Configuration

On macOS, the app and the CLI read the same per-user settings file:

```text
~/Library/Application Support/Jarvis Line/config.json
```

Windows uses `%USERPROFILE%\.codex\hooks\jarvis_line_config.json`. Native
Linux uses `$XDG_CONFIG_HOME/jarvis-line/config.json` (default
`~/.config/jarvis-line/config.json`) and reads the older hook configuration
when no native settings exist. Managed model downloads live separately:
`Voices/` under the macOS application support directory,
`%LOCALAPPDATA%\Jarvis Line\Voices` on Windows, or
`$XDG_DATA_HOME/jarvis-line/Voices` (default `~/.local/share/jarvis-line/Voices`)
on Linux. To inspect the actual settings without locating the file:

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

Choose **Integrations** in the Windows or Mac app. The CLI provides [the same settings](COMMANDS.md#integrations) on Windows, macOS and Linux. Defaults apply when a preference is absent. Explicitly saved values survive an upgrade.

| Setting | Codex | Claude Code |
| --- | --- | --- |
| Speak updates (`enabled`) | On | Off until you opt in |
| Speak mode (`speak_mode`) | `inherit` | `inherit` |
| Include subagents (`subagents`) | Off | Off |
| Direct hooks (`registered`) | Reports the actual registration | Reports the actual registration |

`inherit` follows the global speech mode. Choose `final_only` for completions, `commentary_and_final` for progress and completions, or `off` to silence that assistant. Global mute, global `off`, quiet hours and the attention setting still apply. A delegated session can stay silent while its parent announces the result.

**Apply** saves edited speech controls without changing hooks. **Connect** registers direct hooks. For Claude Code this also enables speech, and **Disconnect** disables it. The [Codex plugin](CODEX-PLUGIN.md) is an independent option for Codex.

## Desktop preferences

Set these in the [shared desktop](../apps/desktop/README.md#speech-and-playback). The table lists the stored values for troubleshooting.

| Key | Supported values |
| --- | --- |
| `desktop_theme` | `system` (default), `light` or `dark` |
| `game_mode` | `off` (default), `auto` for full-screen apps or `on` for attention alerts only |
| `repeat_window_seconds` | `0` (off by default), `5`, `15`, `30` or `60` |
| `output_device` | An [audio device ID](COMMANDS.md#audio-devices) or an empty string for the system default |
| `codex_piper_model`, `claude_piper_model` | Absolute path to a local `.onnx` model with its matching `.onnx.json` file alongside it. An empty string uses the shared voice. |
| `project_rules` | Up to 64 unique folders. Each rule has an absolute `path`, a `mode` (`inherit`, `off`, `final_only` or `commentary_and_final`) and optional `volume_percent` from 0 to 100. |

The runtime maintains `snooze_until_ms` and `silence_before_ms` for pauses and stopped speech. [Portable settings](../apps/desktop/README.md#portable-settings) leave these timestamps, model paths, project rules and device selections on the original machine.

## Common Settings

| Setting | Default | Meaning |
|---|---:|---|
| `tts` | `kokoro` | Runtime preset. On a fresh profile the desktop assistant offers the installed system voice first. |
| `speak_mode` | `final_only` | Speak final responses only, commentary and final, or off |
| `line_prefixes` | `["Jarvis line:"]` | Prefixes accepted as spoken lines |
| `speak_without_prefix` | `false` | Optional fallback: speak a short derived status from assistant messages that do not contain a prefix |
| `line_language` | `English` | Expected language for spoken lines |
| `max_spoken_chars` | `240` | Maximum spoken summary length |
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

On macOS and Linux, `message_template` shapes every spoken line. It accepts three placeholders.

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

## Storage Cleanup

Automatic cleanup is enabled by default. **Reliability** offers daily (`24`) or weekly (`168`) cleanup. Choose **Review storage** to see the eligible items before a manual cleanup. Turning off the schedule leaves manual cleanup available.

Windows cleanup covers eligible rotated logs. Mac cleanup can also include generated audio, temporary files and abandoned locks. [The CLI guide](COMMANDS.md#cleanup) explains the filters.

The cleanup allowlist is deliberately narrow. It never removes configuration,
hook definitions, queue/state/cache files, current logs or trace data, Kokoro
models or voices, custom TTS/output paths, support reports, user files,
symlinks, unknown entries, or nested content. See [the cleanup command
reference](COMMANDS.md#cleanup) for output, exit behavior, and privacy details.

## Attention Alerts

`attention_enabled` is a strict boolean and defaults to `false`, including when
an older configuration does not contain the key. Enable **Speech → Attention alerts** for eligible requests from assistants with speech enabled.

When enabled, Codex `PermissionRequest` hooks produce locally formatted
permission alerts only when approval is routed to the user. Requests handled by
Codex `auto_review` or the legacy `guardian_subagent` reviewer remain silent.
Blocking Plan-mode `request_user_input` calls produce input-required alerts
through the fail-soft session adapter; questions with an automatic resolution
timer remain silent. To test the same alert manually, submit an explicit
`attention` event with the CLI. [Event protocol](EVENT-PROTOCOL.md)

When [Claude Code](CLAUDE-CODE.md) is enabled, its permission requests and eligible `AskUserQuestion` events can also trigger attention alerts.

Attention uses the same TTS, volume, maximum length, quiet-time, queue, and
resource settings as status speech. `final_only` still allows enabled attention
alerts; `speak_mode = off` or `speech_enabled = false` suppresses them. The
toggle does not expose custom templates or raw request formatting rules.

## Final Chime

`final_chime_enabled` is a strict boolean and defaults to `true`, including for
existing configuration files that do not contain the key. The cue plays only
before an eligible final line; commentary, attention alerts, warm-up, replaced
jobs, and stale jobs remain silent. Disable it from **Speech → Completion chime** on Windows or Mac or with `jarvis-line config set
final_chime_enabled false`.

`final_chime_volume` controls the cue independently from spoken-output
`volume`. It accepts only numbers from `0.0` through `1.0`; for example,
`jarvis-line config set final_chime_volume 0.6` selects 60%. The default `1.0`
preserves the original gentle cue. The desktop app offers **Speech → Chime volume** in 5% steps.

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

The Kokoro preset starts with these settings.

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
  "model_path": "~/.jarvis-line/tts/kokoro-models/kokoro-v1.0.onnx",
  "voices_path": "~/.jarvis-line/tts/kokoro-models/voices-v1.0.bin",
  "voice": "bm_george:70,bm_lewis:30",
  "lang": "en-gb",
  "speed": 1.08,
  "volume": 0.7,
  "play_by_default": true,
  "final_trigger_mode": "notify",
  "playback_mode": "tempfile",
  "fallback_playback_mode": "tempfile",
  "delete_after_play": true,
  "temp_dir": "~/.jarvis-line/tts/generated"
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
  "temp_dir": "~/.jarvis-line/tts/generated",
  "system_voice": null,
  "system_rate": null
}
```

## Manual Config Editing

You can edit the active configuration file shown above directly, or use Settings in the app.

Rules:

- Keep it valid JSON.
- Run `jarvis-line doctor` after editing.
- Prefer CLI commands for normal changes.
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
  "temp_dir": "~/.jarvis-line/tts/generated",
  "system_voice": null,
  "system_rate": null
}
```

## Config Migration

Older prototypes used:

```text
~/.codex/hooks/kokoro_tts_config.json
```

Migration writes to the platform's active settings location listed above.

Migrate:

```bash
jarvis-line migrate-config
```

Remove the legacy file after a backup:

```bash
jarvis-line migrate-config --remove-legacy
```
