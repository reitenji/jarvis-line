# Privacy

Last updated December 16, 2026

Jarvis Line provides local voice notifications for Codex, opt-in Claude Code and opt-in Antigravity on supported platforms. It does not require an account and the
core project does not include analytics, advertising, crash-reporting, or
telemetry SDKs.

## What Jarvis Line Reads

For Codex integration, the watcher reads session output under
`~/.codex/sessions` so it can find explicit `Jarvis line: ...` status lines.
It does not need to send session transcripts to the Jarvis Line project or its
maintainers.

With **Automatic** [instruction mode](apps/desktop/README.md#instruction-mode), the SessionStart hook passes spoken-line rules, language, style and any extra directions to the selected assistant. These can enter its model requests and transcript. First setup proposes Automatic and direct hooks for Codex or Claude Code. Use **Review setup → Show instructions** before applying. Change these choices in **Advanced settings**. Manual and Off send no hook instructions.

The development desktop checks standard account files for speech rules when loading voice profiles. It checks `~/.codex/AGENTS.override.md` or `~/.codex/AGENTS.md`, `~/.claude/CLAUDE.md` and `~/.gemini/GEMINI.md`. Only regular files of at most 1 MiB are eligible. The check reports recognized languages and warnings locally. It does not scan projects, rewrite instructions or send file contents to an assistant.

In the development build, **Check approval** starts the installed Codex CLI on demand and requests the hook list for your home directory. It does not change trust decisions. The optional Codex Stop adapter accepts a final message on standard input. Only a marked summary is eligible for playback.

When optional attention alerts are enabled, the Codex `PermissionRequest` hook
reads the bounded tool name and input needed for local intent classification.
The session watcher recognizes structured `request_user_input` and `request_user_input_async` calls. Only the first bounded question and header, or the first asynchronous title, are used for speech. The watcher matches reply identifiers to cancel pending audio. It does not read question options or answers aloud.

When you enable Claude Code, Jarvis can read local session records under `~/.claude/projects` and process `SessionStart`, `Stop` and `PermissionRequest` events through its hooks. Permission alerts describe the kind of action and omit raw commands, paths and URLs. The watcher can detect `AskUserQuestion` requests. The [Claude Code guide](docs/CLAUDE-CODE.md) explains the hook settings and backup.

On macOS and Linux, the optional [Antigravity hooks](docs/ANTIGRAVITY.md) use the conversation ID and transcript path from `Stop` and `PostInvocation` events. They read up to the last 1 MiB of a local conversation log under `~/.gemini` to find the latest model reply. The working directory can select a project rule.

Each assistant has its own speech and subagent controls. Delegated sessions are silent by default. Changing a speech preference leaves hook registrations alone.

Scripts can also submit a short event with `jarvis-line emit`. Each script controls which text it passes to the speech runtime.

### Optional audio ducking on macOS

**Settings → Sound → Audio ducking** is off by default.
After confirmation, this Mac remembers your choice across restarts and updates.
The choice is separate from macOS permission and is not exported with profiles.
Only after you confirm, Jarvis Line uses a private Core Audio tap to process
other applications on the default stereo output, including calls and notifications.
It processes audio in memory even between messages while enabled. It does not
record audio to disk, transmit it, use microphone input, or change system volume.

Closing Settings leaves the manager running. Switch ducking off or quit the
manager to end processing. Switching off also prevents automatic startup. To revoke permission separately, open System Settings
→ Privacy & Security → Screen & System Audio Recording. macOS can remember your
choice. The switch stays on during silence. Other apps are only attenuated
after the mixer receives an audio signal. An unsupported output pauses processing without clearing your choice.

## What Jarvis Line Stores Locally

Jarvis Line keeps runtime data on your machine:

| Location | Contents |
|---|---|
| `~/Library/Application Support/Jarvis Line/config.json` (macOS) | Per-user settings shared by the app and CLI |
| `~/Library/Application Support/Jarvis Line Import` (macOS development CLI) | An [explicitly staged, inactive copy](docs/COMMANDS.md#preview-an-isolated-settings-import-on-mac) of selected preferences and a receipt for the newly created file. A preview writes nothing. Interrupted staging can leave a private temporary directory beside the destination. |
| `~/Library/Application Support/Jarvis Line/Voices` (macOS app) | Optional downloaded voice models |
| `~/.codex/hooks/jarvis_line_config.json` | Windows settings and legacy settings on macOS or Linux |
| `$XDG_CONFIG_HOME/jarvis-line/config.json` (Linux) | Native settings; defaults to `~/.config/jarvis-line/config.json` |
| `~/.claude/settings.json` | Claude Code hook registrations if you choose to connect |
| `~/.claude/settings.json.jarvis-line.bak` | Backup of existing Claude Code settings on the first change |
| `~/.gemini/config/hooks.json` | Optional Antigravity hook registrations |
| `~/.gemini/config/hooks.json.jarvis-line.bak` | Backup of existing hooks on the first installation that changes the file |
| `~/.codex/hooks/jarvis_line_audio_queue.json` | Pending short lines and up to 4,096 timestamped hashes of session/message ID pairs for restart deduplication. Hashes contain no speech text, are used for 90 seconds and are pruned on the next nonempty claim. |
| `~/.codex/hooks/jarvis_line_latest_messages.json` | Latest-message cache used to avoid rescanning long sessions |
| `~/.codex/hooks/.jarvis_line_state.json` | Process state, transcript file positions and short hashes used to avoid repeating Codex completions after a restart. The positions and hashes contain no message text. |
| `~/.codex/hooks/jarvis_line_trace.jsonl` | Bounded lifecycle events and timing metadata |
| `~/.codex/hooks/*.log` | Watcher and audio-worker diagnostics |
| `~/.jarvis-line/tts` | Legacy model files and temporary audio |

Queue and cache files store the short line, not the rest of the assistant
message. On watcher startup, or when an adapter next writes the corresponding
store, redundant message bodies are removed from older files. An oversized
cache (over 16 MiB) is reset on the next write rather
than loaded into memory; pending jobs live in a separate file. Normal
logs avoid full content, but enabling `debug_content_logging` can write spoken
text to local logs. Leave that option disabled unless you are actively
diagnosing a problem.

Attention queue entries contain the safe spoken line, event type, expiry time,
and optionally a short one-way correlation token used to cancel an already
answered request. They do not contain the original Codex request or answer.

Temporary Kokoro audio is deleted after playback by default. A crash or forced
shutdown can leave temporary files behind under `~/.jarvis-line/tts/generated`.

### Playback controls and portable settings

Project rules store your selected folder paths in local settings. Queued rules use a folder fingerprint. The optional repeat filter remembers digests of completed lines. Delivery diagnostics use fixed labels for the assistant, speech mode, rule and outcome. A short-lived `.jarvis-speaking` marker in the hooks folder drives the waveform.

SessionStart records the latest event time and whether it sent new instructions. The app tracks the last successful playback time by assistant. To avoid repeating an unchanged profile on resume it keeps up to 512 session and profile fingerprints, pruned after 30 days. The fingerprints do not include readable prompt text or session identifiers.

Speaker announcements are off by default. When enabled, the app retains a bounded list of 128 session fingerprints with local number assignments, known roles and last-used times. A matching session keeps its number even after the audio worker restarts.

Enabling **Announce project** or adding `{project}` to the [message template](docs/CONFIGURATION.md#message-template) includes the working folder's name in the spoken text, even for folders without project rules. The pending audio queue stores that text on disk. Project announcements use a fingerprint of the last working folder name to detect changes after playback. A custom TTS command receives the same text and may send it to its provider. The default `{line}` template and default announcement settings add no folder name.

Full-screen detection compares window bounds with display bounds. It takes no screenshots and saves no titles. The desktop registers a single stop shortcut. Device names and identifiers come from the local operating system. A chosen output identifier and custom Piper paths stay in the local profile.

When macOS system speech needs a specific device or a volume adjustment, Jarvis can render a temporary WAV in a private directory before playback. Normal cleanup removes it. A crash may leave audio files behind.

Exported settings include speech choices and schedules. The export excludes commands, device identifiers, project folders, model paths, speech profiles, instruction modes, hook registrations, transcripts and timers. Import validates allowed fields before showing a draft.

## Network Activity

Jarvis Line's watcher, queue, and system/Kokoro speech paths run locally. The
following actions can use the network:

- Desktop release checks contact GitHub. After you confirm an update, Jarvis downloads the selected package and checks its size and SHA-256 digest. CLI version checks on macOS and Linux can read release tags from the configured HTTPS Git repository.
- `jarvis-line kokoro download --accept-license` downloads the pinned official
  Kokoro model release from GitHub and verifies its size and SHA-256 before use.
- Choosing an English model in Setup Assistant downloads
  verified voice assets after consent. Kokoro comes from GitHub and Piper from Hugging Face. Speech synthesis stays local. The system voice
  does not require a model download from Jarvis Line.
- A custom command or API-backed TTS wrapper can send the spoken line to its
  provider. Review that command and the provider's privacy terms before using
  it.

Jarvis Line does not add network transmission to a custom TTS command; the
command you configure defines that behavior. API keys should be supplied by
the wrapper's environment or credential store, not embedded in spoken lines or
public support reports.

## Support Reports

Keep raw `config get` and `setup inspect` output private. Windows setup inspection
can include custom speech command arguments used by the desktop editor.

`jarvis-line support-report` creates a Markdown report on your machine using
selected configuration indicators, queue counts, and known log event names.
It omits command arguments, environment values, and spoken-line previews.
`--full` includes more log history, not raw messages. Always open and review
the report before pasting any part of it into a public GitHub issue. Jarvis Line
does not upload the report for you.

## Reliability Diagnostics

`jarvis-line diagnostics snapshot --json` reads local runtime state on demand.
It reports process health, aggregate queue state, TTS readiness, bounded timing,
controlled failure reasons, re-hashed message identifiers, and hashed session
identifiers. It excludes spoken content, transcripts, local session paths,
custom commands, tool arguments, answers, environment values, and credentials.
The desktop periodically refreshes local listening status to keep the menu accurate while Settings is closed. **Reliability** retrieves detailed diagnostics when you open or refresh the page.

The three diagnostics recovery actions are explicit and allowlisted. Queue
pruning removes only expired or stale jobs, runtime restart targets only tracked
runtime processes, and the voice test uses a fixed local sample.

## Your Controls

- Pause speech with `jarvis-line config set speech_enabled false`.
- Disable attention only with `jarvis-line config set attention_enabled false`.
- Stop local processes with `jarvis-line stop`.
- Clear pending lines with `jarvis-line queue clear`.
- Clear lifecycle diagnostics with `jarvis-line trace --clear`.
- Remove direct Codex hooks with `jarvis-line uninstall codex`.
- Remove Claude Code hooks and disable its transcript speech with `jarvis-line uninstall claude`.
- Disconnect Antigravity and disable its speech with `jarvis-line uninstall antigravity`.
- Review each assistant’s speech and hook settings with `jarvis-line integrations get --json`.
- Delete local Jarvis Line runtime files manually after stopping the service if
  you want to remove retained configuration, logs, models, and queues.

On Mac, review [optional data removal](docs/COMMANDS.md#uninstall) before moving the app to Trash. App-managed voices can also be
removed individually. Removing a portable archive leaves settings and externally
stored voices on disk. App uninstall never removes agent instruction files.

## Security Reports

Report privacy or security vulnerabilities through GitHub's
[private vulnerability reporting form](https://github.com/reitenji/jarvis-line/security/advisories/new),
not a public issue. See [SECURITY.md](SECURITY.md) for the disclosure policy.
