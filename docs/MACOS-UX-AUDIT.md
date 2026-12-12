# Legacy macOS interface audit

This record covers the SwiftUI interface through v1.1.0. For the current application, see the [shared desktop guide](../apps/desktop/README.md).

**Verdict:** The Setup Assistant, Settings and menu panel read as a native Mac utility. The most consequential baseline defect was the approval itself: a Piper capability supplied to the existing wizard displayed Kokoro's download and license. Both entry points now review the selected voice before any installation. The Mac voice remains the first-run default.

This is a local engineering audit of the combined feature worktree, not acceptance of a signed release. Impeccable 4.3.1's context command ran from the worktree targeting SetupAssistant.swift; no PRODUCT.md, DESIGN.md or surface brief was present. The existing native views were the visual authority. The audit and native audit references, Apple-platform guidance and craft floor informed the review. No web detector, browser mockup or mobile touch-target score was used.

## Evidence

These are actual SwiftUI views rendered through AppKit NSHostingView into an unordered, invisible NSWindow. They use synthetic state, not the user's preferences, voices or sessions. The four before images are from the **dirty working baseline before UI changes**, not a screenshot of a released app. The same injected Piper capability demonstrates how the old wizard handled a newly reported backend. After fixtures are from the merged implementation. Images are lossless WebP copies of the native bitmaps.

| Surface and viewport (points) | Before | After | What to inspect |
| --- | --- | --- | --- |
| Welcome, 700 x 560 | [Before](macos-ux-audit/before-setup.webp) | [After](macos-ux-audit/after-setup.webp) | One primary Mac action; optional Piper/Kokoro reviews; no disabled Back competing with it. |
| Voice selection, 640 x 500 | [Wrong consent](macos-ux-audit/before-voice-choice.webp) | [Piper consent](macos-ux-audit/after-voice-choice.webp) | Correct source, download size, separate model/runtime terms, unchecked approval beside the selection. Lower options remain scrollable. |
| Settings > Voice, 760 x 660 | [Before](macos-ux-audit/before-settings.webp) | [After](macos-ux-audit/after-settings.webp) | A verified download has a named removal action. Before captured during refresh; after is settled. Disabled-state contrast is not a before/after comparison. |
| Stopped panel, 420 x 530 | [Before](macos-ux-audit/before-panel.webp) | [After](macos-ux-audit/after-panel.webp) | The clipped alarm headline and redundant badges are gone. Status, actual voice, speech mode and Preview are readable. |
| Additional states | | [Settings consent](macos-ux-audit/after-settings-consent.webp), [install failure / Retry](macos-ux-audit/after-retry.webp), [uninstall confirmation](macos-ux-audit/after-uninstall.webp) | No automatic download; failure stays beside Retry; the destructive sheet states what can be removed and kept. |

## Findings and fixes

| Severity | Baseline finding and impact | Resolution |
| --- | --- | --- |
| P1 | SetupAssistantView treated every installable backend as Kokoro. An approval could not accurately authorize Piper. | Both surfaces use VoiceInstallConsent. New installs require the backend-specific flags; an already-ready voice requires neither. Language, capability or selection changes invalidate stale consent. |
| P1 | Settings' generic picker could write a backend with no readiness or download review. An unavailable saved voice could also silently change on a same-language setup review. | Optional voices open a focused review using setup inspect/apply. No install before Apply. Apply/revert unrelated drafts first. An unavailable saved voice is retained until the user chooses another. Custom argv commands survive unrelated saves. |
| P2 | Apply errors appeared after a scrollable list of review actions; Retry could be visible without its reason. | Wizard failure is shown above the stable footer. Partial config writes are distinguished from pre-write failures. Settings refreshes after leaving a partially saved review. |
| P2 | The menu panel repeated state in multiple places, truncated its headline at compact width, and lacked an explicit refresh accessibility label. | One status badge, a readable Preview/version line, human-readable voice/mode, named refresh action. Setup selection exposes the selected trait and ordinary Return navigation; destructive uninstall is not the default action. |
| P2 | There was no model-specific removal control and no in-app route to remove owned support files before trashing the app. | Voice Settings lists verified installations, requires confirmation per model and displays the helper's refusal/guidance. General Settings offers one confirmed uninstall with an explicit keep/remove choice. |

**Impeccable native rubric, before / after (0-4):** accessibility 2/3; performance 3/3; appearance 2/3; platform conformance 3/3; adaptivity 2/3. Total **12/20 to 15/20**. These are bounded engineering judgments, not certification. Existing system buttons, picker, checkbox, scroll views and SF Symbols were retained. Custom dark surfaces and the fixed-width panel remain; performance was source-reviewed, not profiled.

## Storage and uninstall boundaries

- The installer submits a reviewed plan through the bundled helper: setup apply with stdin, JSON and managed mode. Review is separate from optional restart, voice playback and Codex connection. Model downloads belong under ~/Library/Application Support/Jarvis Line/Voices. Swift never enumerates or deletes arbitrary paths.
- Individual removal uses voice list and voice uninstall with a confirmed model ID. If that managed voice is active, switch to System and apply before removing. The helper rechecks ownership and activity; a displayed path is not deletion authority.
- Whole-app removal verifies the running bundle and on-disk signature at exactly /Applications/Jarvis Line.app or ~/Applications/Jarvis Line.app, rejects redirected/temporary locations, and checks the running code against the disk signature hash. It repeats verification after cleanup, immediately before FileManager.trashItem. The helper owns cooperative runtime retirement, exact app-hook disconnection and selective storage cleanup. Custom commands, foreign hooks and legacy/shared files are not blanket-deleted.
- Keeping downloads passes the helper's keep-voices option. Otherwise an active, owned managed voice may switch to System. Refusal or partial cleanup is reported; the app stays open if trashing fails, with Show in Finder. Quit is called only after a successful Trash operation. Moving the app in Finder alone does **not** run this cleanup.

## Verification

- **122 Swift tests / 11 suites passed** using temporary HOME, CFFIXED_USER_HOME, CODEX_HOME and a separate SwiftPM scratch path. Opt-in native renders and the real-helper test were enabled. The real Python helper inspected English/Turkish capabilities and saved a Swift Settings draft through config patch in a throwaway home; the custom argv array, selected backend, unrelated key and 0600 permissions survived.
- **72 targeted Python checks passed** across managed voices, runtime ownership, Piper, settings storage, specific Codex hook ownership tests and the Preview metadata check. Synthetic process records covered watcher retirement without revoking a foreign worker. Exact app hooks were removed while standalone/plugin hooks were preserved. Both keep/remove branches, a custom-command dependency, private config migration and fresh bundled defaults were exercised.
- [Setup tests](../apps/macos/JarvisLine/Tests/JarvisLineTests/SetupAssistantModelTests.swift), [uninstall tests](../apps/macos/JarvisLine/Tests/JarvisLineTests/VoiceMaintenanceTests.swift), [real-helper test](../apps/macos/JarvisLine/Tests/JarvisLineTests/NativeSettingsIntegrationTests.swift), [fixture renderer](../apps/macos/JarvisLine/Tests/JarvisLineTests/NativeViewFixtures.swift). For a current run, use a disposable home and scratch directory, set `JARVIS_RENDER_DIR` to an existing temporary output directory and `JARVIS_TEST_NATIVE_CLI` to the absolute path of the native executable. The counts above describe the original audit.
- **Not exercised:** a production install, network model download, audible playback, live hook removal, moving the real app to Trash, Finder permission dialogs, VoiceOver traversal, Full Keyboard Access or live focus. Presence of labels and traits was checked in source; screenshots do not prove those interactions. Signing, packaging and release approval remain separate.
