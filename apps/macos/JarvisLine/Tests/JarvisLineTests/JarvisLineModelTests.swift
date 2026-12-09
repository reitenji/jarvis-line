import Foundation
import Testing
@testable import JarvisLine

@MainActor
struct JarvisLineModelTests {
    @Test func freshMacOffersSetupWithoutStatusOrAnExistingSession() async {
        let runner = ModelFakeRunner(output: #"{"version":1,"config_exists":false,"backend_options":[]}"#)
        let (store, _) = temporaryConfigStore()
        let model = JarvisLineModel(cli: runner, configStore: store)
        var offers = 0
        model.onInitialSetupInspection = { if case .success = $0 { offers += 1 } }
        await model.refreshSetupRequirementIfNeeded()
        await model.refreshSetupRequirementIfNeeded()
        #expect(model.setupRequired)
        #expect(offers == 1)
        #expect(await runner.calls == [["setup", "inspect", "--json"]])
        await model.setupCompleted()
        #expect(!model.setupRequired)
        #expect(offers == 1)
    }

    @Test func missingHelperOffersRecoveryOnceWithoutTouchingExistingConfig() async throws {
        let (store, path) = temporaryConfigStore()
        defer { try? FileManager.default.removeItem(at: path) }
        let runner = ModelFakeRunner(failureMessage: "helper missing")
        let fresh = JarvisLineModel(cli: runner, configStore: store)
        var failures = 0
        fresh.onInitialSetupInspection = { if case .failure = $0 { failures += 1 } }
        await fresh.refreshSetupRequirementIfNeeded()
        await fresh.refreshSetupRequirementIfNeeded()
        #expect(fresh.setupRequired)
        #expect(failures == 1)
        let config = Data(#"{"unrelated":"keep"}"#.utf8)
        try config.write(to: path)
        let existing = JarvisLineModel(cli: runner, configStore: store)
        existing.onInitialSetupInspection = { _ in Issue.record("Existing config must not trigger onboarding") }
        await existing.refreshSetupRequirementIfNeeded()
        #expect(!existing.setupRequired)
        #expect(try Data(contentsOf: path) == config)
    }

    @Test func doctorStatusRequiresJarvisLineHook() {
        #expect(!DoctorStatus.parse("[OK] Codex hooks.json").codexHookInstalled)
        #expect(DoctorStatus.parse("[OK] Jarvis Line Codex hook").codexHookInstalled)
    }

    @Test func draftTracksEditsAndRevertRestoresSavedConfig() {
        let model = JarvisLineModel(cli: ModelFakeRunner())

        #expect(!model.hasUnsavedChanges)
        model.config.volume = 0.6
        #expect(model.hasUnsavedChanges)
        #expect(model.pendingApplyImpact == .restartRuntime)

        model.revertConfig()

        #expect(!model.hasUnsavedChanges)
        #expect(model.config.volume == JarvisConfigDraft.defaults.volume)
    }

    @Test func updateOnlyApplySavesWithoutRestart() async {
        let runner = ModelFakeRunner(output: "[OK] Codex hooks.json")
        let (store, path) = temporaryConfigStore()
        defer { try? FileManager.default.removeItem(at: path) }
        let model = JarvisLineModel(cli: runner, configStore: store)
        model.config.updateCheckIntervalHours = 48

        let succeeded = await model.applyConfig()

        #expect(succeeded)
        #expect(!model.hasUnsavedChanges)
        #expect(model.settingsConfirmation == "Settings applied")
        let calls = await runner.calls
        #expect(calls == [["doctor"]])
    }

    @Test func runtimeApplyRestartsBeforeCheckingHealth() async {
        let runner = ModelFakeRunner(output: "[OK] Codex hooks.json")
        let (store, path) = temporaryConfigStore()
        defer { try? FileManager.default.removeItem(at: path) }
        let model = JarvisLineModel(cli: runner, configStore: store)
        model.config.volume = 0.6

        let succeeded = await model.applyConfig()

        #expect(succeeded)
        #expect(!model.hasUnsavedChanges)
        #expect(model.settingsConfirmation == "Settings applied and runtime restarted")
        let calls = await runner.calls
        #expect(calls == [["restart"], ["doctor"]])
    }

    @Test func failedApplyKeepsTheEditedDraft() async {
        let runner = ModelFakeRunner(failureMessage: "restart failed")
        let (store, path) = temporaryConfigStore()
        defer { try? FileManager.default.removeItem(at: path) }
        let model = JarvisLineModel(cli: runner, configStore: store)
        model.config.volume = 0.6

        let succeeded = await model.applyConfig()

        #expect(!succeeded)
        #expect(model.hasUnsavedChanges)
        #expect(model.config.volume == 0.6)
        #expect(model.errorMessage == "Apply Settings failed: restart failed")
    }

    @Test func requestSpeechTogglePersistsOnlyTheAttentionFlag() async {
        let runner = ModelFakeRunner(output: "Set attention_enabled = True")
        let model = JarvisLineModel(cli: runner)

        await model.setAttentionAlertsEnabled(true)

        #expect(model.config.attentionEnabled)
        #expect(!model.hasUnsavedChanges)
        #expect(model.errorMessage == nil)
        let calls = await runner.calls
        #expect(calls == [
            ["config", "set", "attention_enabled", "true"],
        ])
    }

    @Test func requestSpeechToggleRollsBackWhenPersistenceFails() async {
        let runner = ModelFakeRunner(failureMessage: "config write failed")
        let model = JarvisLineModel(cli: runner)
        model.config.attentionEnabled = true

        await model.setAttentionAlertsEnabled(false)

        #expect(model.config.attentionEnabled)
        #expect(model.errorMessage == "Disable Request Speech failed: config write failed")
    }

    @Test func invalidDraftCannotBeAppliedFromTheClosePrompt() async {
        let runner = ModelFakeRunner()
        let model = JarvisLineModel(cli: runner)
        model.config.tts = "command"
        model.config.command = ""

        let succeeded = await model.applyConfig()

        #expect(!succeeded)
        #expect(model.hasUnsavedChanges)
        #expect(model.errorMessage?.contains("Command backend requires a command") == true)
        #expect(await runner.calls.isEmpty)
    }

    @Test func updateCheckTreatsTheAvailableExitCodeAsAResult() async {
        let runner = UpdateAvailableRunner()
        let model = JarvisLineModel(cli: runner)

        await model.checkForUpdates()

        #expect(model.errorMessage == nil)
        #expect(model.updateStatusText == "Latest 0.6.0")
        #expect(await runner.calls == [["update", "check"]])
    }

    @Test func reliabilityRefreshUsesVersionedSnapshotCommand() async {
        let runner = ReliabilityModelRunner()
        let model = JarvisLineModel(cli: runner)

        await model.refreshReliability()

        #expect(await runner.calls == [["diagnostics", "snapshot", "--json"]])
        #expect(model.reliabilitySnapshot.version == 1)
        #expect(model.reliabilitySnapshot.health == .degraded)
        #expect(model.errorMessage == nil)
    }

    @Test func reliabilityActionPublishesReturnedSnapshotAndSummary() async {
        let runner = ReliabilityModelRunner()
        let model = JarvisLineModel(cli: runner)

        await model.runReliabilityAction(.pruneExpired)

        #expect(await runner.calls == [
            ["diagnostics", "recover", "prune-expired", "--json"],
        ])
        #expect(model.reliabilityResultText == "Removed 1 expired or stale queue entry.")
        #expect(model.reliabilitySnapshot.queue.active == 1)
        #expect(model.errorMessage == nil)
    }

    @Test func recoveryWithoutFreshSnapshotPreservesPriorReliabilityState() async {
        let runner = ReliabilityModelRunner(recoveryUsesUnavailableSnapshot: true)
        let model = JarvisLineModel(cli: runner)
        await model.refreshReliability()
        let previous = model.reliabilitySnapshot

        await model.runReliabilityAction(.pruneExpired)

        #expect(model.reliabilitySnapshot == previous)
        #expect(model.reliabilityResultText.contains("refresh is unavailable"))
        #expect(model.errorMessage == nil)
    }

    @Test func malformedReliabilityResponseLeavesPriorStateAndShowsError() async {
        let runner = ReliabilityModelRunner(snapshotOutput: #"{"version":1}"#)
        let model = JarvisLineModel(cli: runner)

        await model.refreshReliability()

        #expect(model.reliabilitySnapshot == .empty)
        #expect(model.errorMessage?.contains("Refresh Reliability failed") == true)
    }

    @Test func cleanupStatusAndRunUseDedicatedJSONCommands() async {
        let runner = CleanupModelRunner(
            statusOutput: cleanupJSON(),
            runResponse: .output(cleanupJSON(
                mode: "run",
                eligibleFiles: 12,
                eligibleBytes: 50_331_648,
                removedFiles: 12,
                removedBytes: 50_331_648
            ))
        )
        let model = JarvisLineModel(cli: runner)

        await model.refreshCleanupStatus()
        await model.cleanStorage()

        #expect(await runner.calls == [
            ["cleanup", "status", "--json"],
            ["cleanup", "run", "--json"],
            ["cleanup", "status", "--json"],
        ])
        #expect(model.cleanupStatus.eligibleFiles == 0)
        #expect(
            model.cleanupResultText
                == "12 files removed, \(ByteCountFormatter.string(fromByteCount: 50_331_648, countStyle: .file)) recovered"
        )
    }

    @Test func cleanupUsesDecodableStdoutFromPartialFailure() async {
        let runner = CleanupModelRunner(
            statusOutput: cleanupJSON(),
            runResponse: .failure(
                stdout: cleanupJSON(
                    mode: "run",
                    eligibleFiles: 5,
                    eligibleBytes: 20_000,
                    removedFiles: 3,
                    removedBytes: 12_000,
                    errorCount: 2
                ),
                stderr: "/Users/private/generated.wav"
            )
        )
        let model = JarvisLineModel(cli: runner)

        await model.cleanStorage()

        #expect(model.cleanupResultText.contains("3 files removed"))
        #expect(model.cleanupResultText.contains("2 errors"))
        #expect(model.errorMessage == nil)
        #expect(!model.cleanupResultText.contains("/Users/"))
    }

    @Test func cleanupSuccessSurvivesFailedStatusRefreshWithoutLeakingDetails() async {
        let priorStatus = cleanupJSON(eligibleFiles: 8, eligibleBytes: 32_000)
        let runner = CleanupModelRunner(
            statusResponses: [
                .output(priorStatus),
                .failure(stdout: "", stderr: "/Users/private/generated.wav: denied"),
            ],
            runResponse: .output(cleanupJSON(
                mode: "run",
                eligibleFiles: 8,
                eligibleBytes: 32_000,
                removedFiles: 8,
                removedBytes: 32_000
            ))
        )
        let model = JarvisLineModel(cli: runner)

        await model.refreshCleanupStatus()
        await model.cleanStorage()

        #expect(model.cleanupStatus.eligibleFiles == 8)
        #expect(model.cleanupResultText.contains("8 files removed"))
        #expect(model.cleanupResultText.hasSuffix(". Status refresh unavailable"))
        #expect(model.errorMessage == nil)
        #expect(!model.cleanupResultText.contains("/Users/"))
        #expect(await runner.calls == [
            ["cleanup", "status", "--json"],
            ["cleanup", "run", "--json"],
            ["cleanup", "status", "--json"],
        ])
    }

    @Test func cleanupPartialResultSurvivesFailedStatusRefreshWithoutLeakingDetails() async {
        let runner = CleanupModelRunner(
            statusResponses: [
                .failure(stdout: "private status output", stderr: "/Users/private/status.json"),
            ],
            runResponse: .failure(
                stdout: cleanupJSON(
                    mode: "run",
                    eligibleFiles: 5,
                    eligibleBytes: 20_000,
                    removedFiles: 3,
                    removedBytes: 12_000,
                    errorCount: 2
                ),
                stderr: "/Users/private/generated.wav"
            )
        )
        let model = JarvisLineModel(cli: runner)

        await model.cleanStorage()

        #expect(model.cleanupStatus == .empty)
        #expect(model.cleanupResultText.contains("3 files removed"))
        #expect(model.cleanupResultText.contains("2 errors"))
        #expect(model.cleanupResultText.hasSuffix(". Status refresh unavailable"))
        #expect(model.errorMessage == nil)
        #expect(!model.cleanupResultText.contains("/Users/"))
        #expect(await runner.calls == [
            ["cleanup", "run", "--json"],
            ["cleanup", "status", "--json"],
        ])
    }

    @Test func cleanupDistinguishesAlreadyRunningResult() async {
        let runner = CleanupModelRunner(
            statusOutput: cleanupJSON(),
            runResponse: .output(cleanupJSON(mode: "run", alreadyRunning: true))
        )
        let model = JarvisLineModel(cli: runner)

        await model.cleanStorage()

        #expect(model.cleanupResultText == "Cleanup already running")
    }

    @Test func cleanupParseFailurePreservesOrdinaryRuntimeStatusAndPrivacy() async {
        let runner = CleanupModelRunner(
            statusOutput: "not-json /Users/private/audio.wav",
            runResponse: .failure(stdout: "", stderr: "/Users/private/audio.wav")
        )
        let model = JarvisLineModel(cli: runner)
        model.status = RuntimeStatus.parse("watcher: running (pid 42)")
        let originalWatcher = model.status.watcher
        let originalState = model.status.watcherState

        await model.refreshCleanupStatus()

        #expect(model.status.watcher == originalWatcher)
        #expect(model.status.watcherState == originalState)
        #expect(model.cleanupStatus == .empty)
        #expect(model.errorMessage == "Refresh Storage failed: Invalid cleanup response")
        #expect(model.errorMessage?.contains("/Users/") == false)

        await model.cleanStorage()

        #expect(model.status.watcher == originalWatcher)
        #expect(model.status.watcherState == originalState)
        #expect(model.cleanupResultText == "Cleanup failed")
        #expect(model.errorMessage == "Clean Storage failed: Cleanup command failed")
        #expect(model.errorMessage?.contains("/Users/") == false)
    }

    @Test func cleanupCommandsDoNotStartWhileAnotherOperationIsBusy() async {
        let runner = CleanupModelRunner(
            statusOutput: cleanupJSON(),
            runResponse: .output(cleanupJSON(mode: "run"))
        )
        let model = JarvisLineModel(cli: runner)
        model.isBusy = true

        await model.refreshCleanupStatus()
        await model.cleanStorage()

        #expect(await runner.calls.isEmpty)
    }

    @Test func cleanupStatusRequestsWhileBusyCoalesceAndRunAfterOperationCompletes() async {
        let runner = ControllableCleanupRefreshRunner(statusOutput: cleanupJSON(eligibleFiles: 4))
        let model = JarvisLineModel(cli: runner)
        let operation = Task { await model.checkForUpdates() }
        await runner.waitUntilOperationIsBlocked()

        #expect(model.isBusy)
        model.requestCleanupStatusRefresh()
        model.requestCleanupStatusRefresh()
        model.requestCleanupStatusRefresh()
        #expect(await runner.calls == [["update", "check"]])

        await runner.finishOperation()
        await operation.value
        await runner.waitUntilCleanupStatusIsBlocked()
        #expect(await runner.calls == [
            ["update", "check"],
            ["cleanup", "status", "--json"],
        ])

        let refreshTask = model.cleanupStatusRefreshTask
        await runner.finishCleanupStatus()
        await refreshTask?.value

        #expect(model.cleanupStatus.eligibleFiles == 4)
        #expect(!model.isBusy)
        #expect(await runner.calls.filter { $0 == ["cleanup", "status", "--json"] }.count == 1)
    }

    @Test func voiceOptionsPreserveAConfiguredVoiceWithoutDuplicates() {
        #expect(
            JarvisLineCLI.voiceOptions(
                ["", "Samantha"],
                preserving: "Siri Voice 2"
            ) == ["", "Samantha", "Siri Voice 2"]
        )
        #expect(
            JarvisLineCLI.voiceOptions(
                ["", "Samantha"],
                preserving: "Samantha"
            ) == ["", "Samantha"]
        )
    }

    @Test func systemVoiceLookupFallsBackWhenListingTimesOut() async {
        let clock = ContinuousClock()
        let started = clock.now

        let voices = await JarvisLineCLI.systemVoices(preserving: "Samantha") {
            try await JarvisLineCLI(
                executable: "/bin/sh",
                timeoutSeconds: 0.05
            ).run(["-c", "sleep 5"])
        }

        #expect(voices == ["", "Samantha"])
        #expect(started.duration(to: clock.now) < .seconds(2))
    }

    @Test func statusRefreshDoesNotLockRuntimeControls() async {
        let runner = BlockingRefreshRunner()
        let (store, path) = temporaryConfigStore()
        defer { try? FileManager.default.removeItem(at: path) }
        let model = JarvisLineModel(cli: runner, configStore: store)

        let refresh = Task { await model.refresh() }
        await runner.waitUntilBlocked()

        #expect(!model.isBusy)

        await runner.finishRefresh()
        await refresh.value
    }

    @Test func statusRefreshPreservesEditsMadeWhileTheReadIsInFlight() async {
        let runner = BlockingRefreshRunner()
        let (store, path) = temporaryConfigStore()
        defer { try? FileManager.default.removeItem(at: path) }
        let model = JarvisLineModel(cli: runner, configStore: store)

        let refresh = Task { await model.refresh() }
        await runner.waitUntilBlocked()
        model.config.volume = 0.6

        await runner.finishRefresh()
        await refresh.value

        #expect(model.config.volume == 0.6)
        #expect(model.hasUnsavedChanges)
    }

    @Test func stopIsSentEvenWhenAnotherOperationOwnsTheBusyState() async {
        let runner = ModelFakeRunner(output: "[OK] Jarvis Line Codex hook")
        let (store, path) = temporaryConfigStore()
        defer { try? FileManager.default.removeItem(at: path) }
        let model = JarvisLineModel(cli: runner, configStore: store)
        model.isBusy = true

        await model.stop()

        #expect(await runner.calls.contains(["stop"]))
    }

    @Test func stopOwnsAnExclusiveRuntimeCommandLane() async {
        let runner = BlockingStopRunner()
        let (store, path) = temporaryConfigStore()
        defer { try? FileManager.default.removeItem(at: path) }
        let model = JarvisLineModel(cli: runner, configStore: store)

        let firstStop = Task { await model.stop() }
        await runner.waitUntilStopIsBlocked()
        let duplicateStop = Task { await model.stop() }
        await model.start()
        try? await Task.sleep(for: .milliseconds(50))

        let callsWhileStopped = await runner.calls
        #expect(callsWhileStopped.filter { $0 == ["stop"] }.count == 1)
        #expect(!callsWhileStopped.contains(["start"]))

        await runner.finishStop()
        await firstStop.value
        await duplicateStop.value
    }

    @Test func cleanupRefreshRequestedDuringStopRunsAfterStopCompletes() async {
        let runner = BlockingStopRunner()
        let (store, path) = temporaryConfigStore()
        defer { try? FileManager.default.removeItem(at: path) }
        let model = JarvisLineModel(cli: runner, configStore: store)

        let stop = Task { await model.stop() }
        await runner.waitUntilStopIsBlocked()
        model.requestCleanupStatusRefresh()

        await runner.finishStop()
        await stop.value
        try? await Task.sleep(for: .milliseconds(50))

        #expect(await runner.calls.contains(["cleanup", "status", "--json"]))
        await model.cleanupStatusRefreshTask?.value
    }
}

private func cleanupJSON(
    mode: String = "status",
    eligibleFiles: Int = 0,
    eligibleBytes: Int = 0,
    removedFiles: Int = 0,
    removedBytes: Int = 0,
    errorCount: Int = 0,
    alreadyRunning: Bool = false
) -> String {
    #"""
    {
      "mode":"\#(mode)",
      "eligible_files":\#(eligibleFiles),
      "eligible_bytes":\#(eligibleBytes),
      "removed_files":\#(removedFiles),
      "removed_bytes":\#(removedBytes),
      "skipped_files":0,
      "error_count":\#(errorCount),
      "errors":[],
      "already_running":\#(alreadyRunning),
      "last_success_at":null,
      "categories":{}
    }
    """#
}

private func temporaryConfigStore() -> (JarvisConfigStore, URL) {
    let path = FileManager.default.temporaryDirectory
        .appendingPathComponent("jarvis-line-model-\(UUID().uuidString).json")
    return (JarvisConfigStore(path: path), path)
}

private actor ModelFakeRunner: JarvisLineCommandRunning {
    private let output: String
    private let failureMessage: String?
    private(set) var calls: [[String]] = []

    init(output: String = "", failureMessage: String? = nil) {
        self.output = output
        self.failureMessage = failureMessage
    }

    func run(_ args: [String], stdin: Data?) async throws -> String {
        calls.append(args)
        if let failureMessage {
            throw CLIError(failureMessage)
        }
        return output
    }
}

private actor UpdateAvailableRunner: JarvisLineCommandRunning {
    private(set) var calls: [[String]] = []

    func run(_ args: [String], stdin: Data?) async throws -> String {
        calls.append(args)
        throw CLIError(
            stdout: "Current version: 0.5.0\nLatest version: 0.6.0\nUpdate available.",
            stderr: ""
        )
    }
}

private actor ReliabilityModelRunner: JarvisLineCommandRunning {
    private let snapshotOutput: String
    private let recoveryUsesUnavailableSnapshot: Bool
    private(set) var calls: [[String]] = []

    init(
        snapshotOutput: String = reliabilityModelSnapshotJSON(),
        recoveryUsesUnavailableSnapshot: Bool = false
    ) {
        self.snapshotOutput = snapshotOutput
        self.recoveryUsesUnavailableSnapshot = recoveryUsesUnavailableSnapshot
    }

    func run(_ args: [String], stdin: Data?) async throws -> String {
        calls.append(args)
        if args == ["diagnostics", "snapshot", "--json"] {
            return snapshotOutput
        }
        if args == ["diagnostics", "recover", "prune-expired", "--json"] {
            let recoverySnapshot = recoveryUsesUnavailableSnapshot
                ? reliabilityUnavailableSnapshotJSON()
                : snapshotOutput
            let summary = recoveryUsesUnavailableSnapshot
                ? "Removed 1 expired or stale queue entry. Runtime status refresh is unavailable."
                : "Removed 1 expired or stale queue entry."
            return """
            {
              "version": 1,
              "ok": true,
              "action": "prune-expired",
              "changed": true,
              "summary": "\(summary)",
              "snapshot": \(recoverySnapshot)
            }
            """
        }
        return snapshotOutput
    }
}

private func reliabilityUnavailableSnapshotJSON() -> String {
    """
    {
      "version": 1,
      "generated_at_ms": 0,
      "health": "degraded",
      "runtime": {
        "speech_enabled": false,
        "watcher": {"state": "unknown", "pid": null},
        "worker": {"state": "unknown", "pid": null, "rss_mb": null}
      },
      "queue": {
        "total": 0,
        "active": 0,
        "expired": 0,
        "stale": 0,
        "oldest_age_ms": 0,
        "phase_counts": {},
        "max_size": 0
      },
      "tts": {"backend": "unknown", "ready": false, "reason": "snapshot_failed"},
      "deliveries": [],
      "recommendations": []
    }
    """
}

private func reliabilityModelSnapshotJSON() -> String {
    """
    {
      "version": 1,
      "generated_at_ms": 200000,
      "health": "degraded",
      "runtime": {
        "speech_enabled": true,
        "watcher": {"state": "running", "pid": 11},
        "worker": {"state": "idle", "pid": null, "rss_mb": null}
      },
      "queue": {
        "total": 1,
        "active": 1,
        "expired": 0,
        "stale": 0,
        "oldest_age_ms": 100,
        "phase_counts": {"final": 1},
        "max_size": 8
      },
      "tts": {"backend": "system", "ready": true, "reason": "ready"},
      "deliveries": [],
      "recommendations": []
    }
    """
}

private actor CleanupModelRunner: JarvisLineCommandRunning {
    enum Response: Sendable {
        case output(String)
        case failure(stdout: String, stderr: String)
    }

    private var statusResponses: [Response]
    private let runResponse: Response
    private(set) var calls: [[String]] = []

    init(statusOutput: String, runResponse: Response) {
        self.statusResponses = [.output(statusOutput)]
        self.runResponse = runResponse
    }

    init(statusResponses: [Response], runResponse: Response) {
        self.statusResponses = statusResponses
        self.runResponse = runResponse
    }

    func run(_ args: [String], stdin: Data?) async throws -> String {
        calls.append(args)
        if args == ["cleanup", "status", "--json"] {
            let response = statusResponses.count == 1
                ? statusResponses[0]
                : statusResponses.removeFirst()
            return try Self.resolve(response)
        }
        return try Self.resolve(runResponse)
    }

    private static func resolve(_ response: Response) throws -> String {
        switch response {
        case let .output(output):
            return output
        case let .failure(stdout, stderr):
            throw CLIError(stdout: stdout, stderr: stderr)
        }
    }
}

private actor ControllableCleanupRefreshRunner: JarvisLineCommandRunning {
    private let statusOutput: String
    private var operationContinuation: CheckedContinuation<Void, Never>?
    private var cleanupStatusContinuation: CheckedContinuation<Void, Never>?
    private var operationWaiters: [CheckedContinuation<Void, Never>] = []
    private var cleanupStatusWaiters: [CheckedContinuation<Void, Never>] = []
    private var operationIsBlocked = false
    private var cleanupStatusIsBlocked = false
    private(set) var calls: [[String]] = []

    init(statusOutput: String) {
        self.statusOutput = statusOutput
    }

    func run(_ args: [String], stdin: Data?) async throws -> String {
        calls.append(args)
        if args == ["update", "check"] {
            operationIsBlocked = true
            operationWaiters.forEach { $0.resume() }
            operationWaiters.removeAll()
            await withCheckedContinuation { operationContinuation = $0 }
            return "Up to date"
        }
        if args == ["cleanup", "status", "--json"] {
            cleanupStatusIsBlocked = true
            cleanupStatusWaiters.forEach { $0.resume() }
            cleanupStatusWaiters.removeAll()
            await withCheckedContinuation { cleanupStatusContinuation = $0 }
            return statusOutput
        }
        return ""
    }

    func waitUntilOperationIsBlocked() async {
        guard !operationIsBlocked else { return }
        await withCheckedContinuation { operationWaiters.append($0) }
    }

    func waitUntilCleanupStatusIsBlocked() async {
        guard !cleanupStatusIsBlocked else { return }
        await withCheckedContinuation { cleanupStatusWaiters.append($0) }
    }

    func finishOperation() {
        operationContinuation?.resume()
        operationContinuation = nil
    }

    func finishCleanupStatus() {
        cleanupStatusContinuation?.resume()
        cleanupStatusContinuation = nil
    }
}

private actor BlockingRefreshRunner: JarvisLineCommandRunning {
    private var continuation: CheckedContinuation<Void, Never>?
    private var waiters: [CheckedContinuation<Void, Never>] = []
    private var isBlocked = false

    func run(_ args: [String], stdin: Data?) async throws -> String {
        if args == ["--version"] {
            isBlocked = true
            waiters.forEach { $0.resume() }
            waiters.removeAll()
            await withCheckedContinuation { continuation = $0 }
            return "jarvis-line test"
        }
        if args == ["status"] {
            return "Watcher: stopped"
        }
        if args == ["doctor"] {
            return "[OK] Jarvis Line Codex hook"
        }
        return "{}"
    }

    func waitUntilBlocked() async {
        guard !isBlocked else { return }
        await withCheckedContinuation { waiters.append($0) }
    }

    func finishRefresh() {
        continuation?.resume()
        continuation = nil
    }
}

private actor BlockingStopRunner: JarvisLineCommandRunning {
    private var continuation: CheckedContinuation<Void, Never>?
    private var waiters: [CheckedContinuation<Void, Never>] = []
    private var stopIsBlocked = false
    private(set) var calls: [[String]] = []

    func run(_ args: [String], stdin: Data?) async throws -> String {
        calls.append(args)
        if args == ["stop"] {
            if !stopIsBlocked {
                stopIsBlocked = true
                waiters.forEach { $0.resume() }
                waiters.removeAll()
                await withCheckedContinuation { continuation = $0 }
            }
            return "Stopped"
        }
        if args == ["status"] {
            return "Watcher: stopped"
        }
        if args == ["doctor"] {
            return "[OK] Jarvis Line Codex hook"
        }
        if args == ["cleanup", "status", "--json"] {
            return cleanupJSON()
        }
        return "{}"
    }

    func waitUntilStopIsBlocked() async {
        guard !stopIsBlocked else { return }
        await withCheckedContinuation { waiters.append($0) }
    }

    func finishStop() {
        continuation?.resume()
        continuation = nil
    }
}
