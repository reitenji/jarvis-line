# Desktop and CLI release checklist

Use a disposable account with a fresh profile. Record the candidate revision, package digest, OS, assistant version, device, pass or failure and redacted evidence for each run. Leave untested items open. Synthetic transcripts and successful synthesis cannot establish hardware playback or consent.

## Required on each supported platform

- [ ] Run the [native and applicable desktop suites](../CONTRIBUTING.md#verification), formatting and package verification on the target OS. Report ignored cases separately. Check the [support matrix](SUPPORT-MATRIX.md) against the actual downloads.
- [ ] Start from a clean account and repeat from a copy of v1.4.0 settings. Save, reopen, change one preference and reopen again. Preserve personal instructions, unrelated hooks, existing approval choices, downloaded models and per-assistant profiles. Confirm portable export omits profiles, paths, secrets and hook data.
- [ ] Reject malformed ownership records, replaced files, path redirects and concurrent edits. A failed setup or connection must leave existing settings and assistant files intact. On Unix, exercise the [device-number recovery](COMMANDS.md#recover-a-changed-volume-device-number) with a disposable fixture. Check the backup bytes and reject expired proof.
- [ ] Pause and resume, cancel mid-sentence, repeat a message and disconnect the chosen output. Confirm accurate status, no replay of skipped lines and recovery on the next eligible reply. Run two assistants concurrently and verify ordering, voice and isolation.
- [ ] Stop listening, close Settings and start another chat. Confirm the explicit stop persists. Restart listening and check that only new summaries play. Verify quit, restart, upgrade, rollback and uninstall with personal files preserved. Review diagnostic exports for transcript text and credentials.

## Storage and model safety

- [ ] On macOS and Linux, start the installed manager with a verified older Piper pair, a mismatched Kokoro bank and saved voice references. Check **Review voices**, both paths, a single verified copy and unchanged originals, selections and listener state. Acknowledge and reopen, retry after an interrupted copy and low space, then remove the copy and confirm it stays removed. Reopen the previous build in isolation.

- [ ] In disposable accounts, compare the CLI and desktop active paths on Apple silicon, Intel Mac, Windows MSI and portable, and Linux with absolute XDG overrides. Verify private access including the Windows owner and DACL. A read-only inspection should create no files.
- [ ] Preview, replace an empty destination, and confirm that applying the old proof fails. Run a [fresh migration and rollback](STORAGE.md#switch-an-existing-installation). Simulate interruption, disk exhaustion and busy stores. Verify one active store or a blocked startup, intact originals, muted recovery, an empty queue and no replay.
- [ ] Link and copy one pair, then take the external files offline. Verify silence on the linked profile, successful playback on the copy, and explicit relinking. Test the same weights with a different valid sidecar or bank. Check deduplication, refusal to remove referenced pairs and preservation of personal files through update and uninstall.
- [ ] Cancel a render. Check for private temporary files, safe cleanup after a forced exit, no transcript content in logs or diagnostic exports and unchanged retained files.

## Live integrations

- [ ] **Codex**. Review actual SessionStart and PermissionRequest commands in the assistant. Withhold approval first, then have the tester approve the intended commands. Test direct hooks and plugin separately. Start a new local chat with Settings closed. Confirm automatic startup when allowed and exactly one audible marked final reply. An unmarked reply and a voice preview must never verify delivery.
- [ ] Run two Codex chats and a child concurrently. With progress and children off, verify zero playback of progress, child replies, directed agent messages and invalid markers. Toggle each setting without restarting. Only the child's own eligible output may play when enabled. Check speaker labels on switches, a delayed completion mirror across restart, and identical valid replies in separate turns outside the repeat window. Verify questions and permissions separately.
- [ ] **Claude Code**. In a live account review the installation prompts. Verify SessionStart instructions, Stop delivery once even with the transcript watcher active, permission and question switches, subagent opt-in and disconnect. Confirm approvals remain under the user’s control.
- [ ] **Antigravity**. Only for candidates that include it on macOS or Linux. Check manual instructions, progress and final hooks. Record CLI, app and IDE coverage separately.

## Platform gates

For a Mac candidate with [isolated import](COMMANDS.md#preview-an-isolated-settings-import-on-mac), use disposable homes. Check that preview writes nothing, a changed source expires the proof and a redirect or existing destination blocks staging. Interrupt the process before publication. Verify the old version still reads the original, only the new copy has a new receipt, and the staged preferences survive save and reopen in an isolated test home. Never activate a personal configuration for this test.

| Gate | Acceptance evidence |
| --- | --- |
| Apple silicon Mac | Fresh DMG install, first launch, Dock and menu bar, keyboard and VoiceOver, real system and local-model playback, restart and app replacement. |
| Physical Windows x64 | MSI and portable ZIP separately. Verify tray, taskbar, keyboard and Narrator, system and local-model playback, audio device removal, hook rollback and both upgrade paths. Only Codex and Claude Code appear. Repeat with a clean npm install of Codex for [issue #64](https://github.com/reitenji/jarvis-line/issues/64). Record redacted `Get-Command codex -All` results, discovery, hook installation and approval, one audible marked completion and an unmarked silent reply. |
| Linux x86-64 and ARM64 | Run both native archives. Verify system speech with executable `/usr/bin/espeak-ng` or `/usr/bin/espeak`, the missing-engine error, local model and audio output, CLI lifecycle and removal. |

A package is ready for sign-off only after its required checks have evidence. Record any remaining platform or live-assistant gap alongside the affected claim.
