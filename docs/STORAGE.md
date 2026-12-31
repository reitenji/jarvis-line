# Storage, voice files and a safe change of location

This guide covers the development CLI and desktop. The v1.4.0 downloads predate
these commands. Check `jarvis-line storage --help` in the same installation as
your manager before using this guide.

## Find your files

Run `jarvis-line storage paths --json` to see the platform defaults and the
current locations in `active_config`, `active_runtime` and `active_logs`.
The command creates no directories.
Treat these paths as private. They can contain the name of your account.

| Platform | Settings and snapshots | Voices and backups | Runtime and logs | Cache root |
| --- | --- | --- | --- | --- |
| macOS | `~/Library/Application Support/Jarvis Line/` | Same directory | `Runtime/` there and `~/Library/Logs/Jarvis Line/` | `~/Library/Caches/Jarvis Line/` |
| Windows | `%LOCALAPPDATA%\Jarvis Line\` | Same directory | `Runtime\` and `Logs\` there | `Cache\` there |
| Linux | `~/.config/jarvis-line/` | `~/.local/share/jarvis-line/` | `Runtime/` and `Logs/` in `~/.local/state/jarvis-line/` | `~/.cache/jarvis-line/` |

Absolute `XDG_CONFIG_HOME`, `XDG_DATA_HOME`, `XDG_STATE_HOME` and
`XDG_CACHE_HOME` override the Linux defaults. Windows uses the account's known
folders even for a portable installation. The application package contains
executables, libraries and dictionaries. Keep the package intact when updating.

- **config.json** holds current preferences, assistant and language choices,
  and the voice catalog. **profiles.json** holds named snapshots. Loading a
  snapshot keeps the current catalog. A portable settings export omits local
  paths and assistant profiles.
- **Runtime** contains the queue, state, latest messages and locks. It may
  contain private content. Only share a reviewed support report. Logs retain
  event metadata. The report omits personal paths and spoken text.
- **Backups** holds the settings and any ownership record saved at each
  transition. Preserve hidden ownership and layout records alongside your
  files. Copying a record to another folder will fail its identity check.

## Use a voice

Open **Voice Library → My voices**. For Piper, choose a single-speaker eSpeak
`.onnx` file with its matching `.onnx.json` beside it. For Kokoro, choose
both the compatible `.onnx` and the `.bin` voice bank. On macOS and Linux,
place external files under your home directory. Use trusted local files and
ordinary directories. Linked or redirected paths and unsafe files are rejected.

| Action | Result | Removal |
| --- | --- | --- |
| **Link files** | Reads the pair in place. Keep both originals available. | **Unlink** removes only the reference. |
| **Copy files** | Shows the size before confirmation. Publishes a verified pair and manifest in `Voices/Custom/<pair-id>/`. | **Delete copy** removes that verified copy with confirmation. The originals stay in place. |
| **Download** | Requires an explicit choice and license acceptance. Uses `Voices/Piper/models/` or `Voices/Kokoro/models/`. | **Remove** applies only to an eligible managed download. |

Choose the assistant and assign the model under **My voices**. Linking and
copying perform a silent compatibility check and leave the active voice alone.
A pair is identified by the engine and both files in their respective roles.
Changing the sidecar or bank makes a different pair. Copying the same pair again
reuses its verified copy. A link and a copy of the same pair stay independent.

If a registered link breaks, that voice stays silent. Use **Manage → Relink**
and choose the original pair in its new location. A link without a previously
verified fingerprint must be restored in place or added again. If a saved
snapshot still refers to it, update the snapshot first. For changed files,
review and add a trusted compatible pair. There is no automatic download or
switch to a matching copy. Switch away from all references before removal.
Updating the package or removing official downloads leaves personal models alone.

**Warm TTS** is an application preference. A process keeps at most one native
ONNX session in this cache. Choosing two assistant voices does not pre-load
both into that session. A separate preview process can have its own session.

## Voices from an earlier version

When the development desktop opens with native settings, **Overview → Review
voices** shows any previous files and their locations. **Got it** hides the
current notice. Find it again in **Voice Library → My voices → Earlier
versions**. A changed result appears again.

On macOS and Linux the local transfer checks only the recognized slots under
`~/.jarvis-line/tts/`. It accepts the release pair in `piper-models/` or
`kokoro-models/`. The `piper-vishal/` preview also needs both known helper
fingerprints. No old script runs. Linked files and existing profile paths
stay in place. **Voice bank mismatch** means the older model matches the
official weights but its voice bank differs. You can install the official pair
from **Downloads**. Once both managed files pass verification, **Verified
bank installed** replaces the warning. Older profiles keep their original
paths. To switch an assistant, select the new Kokoro entry in **My voices**.

The transfer checks both file sizes and SHA-256 hashes, then publishes the
verified pair together in `Voices/Piper/models/` or `Voices/Kokoro/models/`.
It reuses an identical verified copy. Older versions can still use the
original files. The app keeps your current selections and downloads nothing.
After interruption, check available space and choose **Retry transfer**.
An occupied or unrecognized folder is preserved. Keep the private
`Voices/.previous-voices-v1.json` record so a removed model stays removed.

On a headless Unix installation, use the same development CLI after the
settings switch. The first command is read-only. The second copies eligible
pairs. Neither starts the listener.

```sh
printf '%s\n' '{"op":"list","include_previous":true}' | jarvis-line voice library --stdin
printf '%s\n' '{"op":"migrate_previous"}' | jarvis-line voice library --stdin
```

This transfer is unavailable in the Windows runtime and the v1.4.0 downloads.

## Switch an existing installation

Fresh installations already use the native layout. Before switching an older
one, stop listening and wait for the worker and queue to drain. Quit all
managers and keep older executables closed. Keep a private backup of the
original directory. Use the development CLI throughout the operation.

1. Run `jarvis-line storage migrate --preview`. Review the destination with
   `storage paths --json`, the estimated `required_bytes`, the mode and the
   snapshot flag. Preview does not write or start anything.
2. To approve exactly that preview, run `jarvis-line storage migrate --apply PROOF`
   with the returned proof. Free space is checked at the destinations.
   Changed inputs or destination folders, busy locks, unknown ownership,
   conflicting files or an occupied runtime stop the operation. Recheck the sources before retrying.
3. Verify `applied`, `muted`, `stopped`, the backup name and the active paths.
   Open the same manager, save one preference and reopen it. Check your
   languages, models and project rules before explicitly resuming speech.

The switch leaves legacy settings and model files in place. It does not install
hooks, grant approvals or import old Python environments. It carries forward
recent delivery receipts and a silence boundary. It does not replay a queue or
copy chat history, running process IDs or live locks to the new runtime.
Speech, scheduled cleanup and update checks start disabled.

## Roll back safely

Stop and close the manager again. Run `jarvis-line storage rollback --preview`
and then `jarvis-line storage rollback --apply PROOF` using that new proof.
This switches the **runtime location** back, saves the latest settings in a
separate backup and keeps current preferences in the canonical file. The
listener stays stopped and speech stays off. This command does not install
an older executable or authorize that executable to read the new settings.

A failed commit attempts to restore the previous files. A power loss can
leave mismatched records or a private staging directory. If either side is
missing or changed, keep listening stopped. Preserve both directories and
backups for review. Do not delete a receipt, create a redirect, copy over an
existing file, or use a second binary to force startup. A verified device-number
change has a [separate recovery procedure](COMMANDS.md#recover-a-changed-volume-device-number).

## Retention

Private audio jobs are discarded on normal completion and cancellation. A
verified abandoned job can be removed after ten minutes. Temporary writes
become eligible after one hour. Rotated logs become eligible after seven days.
Use `cleanup status --json` before `cleanup run --json`. Explicitly kept audio,
model files, settings, backups, legacy sources and unknown entries stay out
of routine cleanup.

The latest-message store keeps up to 128 sessions and expires entries older
than 24 hours on the next maintenance pass. Duplicate receipts last up to
90 seconds. Each runtime log rotates at 2 MiB with one previous file. The
event trace trims at 256 KiB and retains about 128 KiB. The cache root is
reserved for regenerable files. This version has no model-cache sweeper.
