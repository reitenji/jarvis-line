import Foundation
import Testing
@testable import JarvisLine

@MainActor
struct VoiceMaintenanceTests {
    @Test func removalIsLimitedToListedRemovableManagedIDs() async {
        let runner = RemovalRunner()
        let model = VoiceMaintenance(cli: runner)
        await model.reload()
        #expect(model.voices?.map(\.id) == ["piper", "kokoro"])
        await model.removeConfirmed("custom")
        await model.removeConfirmed("kokoro")
        #expect(await runner.calls == [["voice", "list", "--json"]])
        await model.removeConfirmed("piper")
        #expect(await runner.calls == [["voice", "list", "--json"], ["voice", "uninstall", "piper", "--yes", "--json"], ["voice", "list", "--json"]])
        #expect(model.notice == "Owned files removed")
    }

    @Test func refusalPreservesReasonAndNeverTrashes() async {
        let runner = RemovalRunner(refusal: true)
        let actions = RemovalRecorder()
        let model = VoiceMaintenance(cli: runner, app: actions.actions)
        await model.uninstallConfirmed(removeVoices: true)
        #expect(actions.events == ["verify"])
        #expect(model.notice?.contains("Stop voice activity and retry") == true)
        #expect(await runner.calls == [["voice", "uninstall-app", "--yes", "--json"]])
    }

    @Test func missingOrChangedIdentityPreventsRemoval() async {
        for refusedVerification in [1, 2] {
            let runner = RemovalRunner()
            let actions = RemovalRecorder(refuseOn: refusedVerification)
            let model = VoiceMaintenance(cli: runner, app: actions.actions)
            await model.uninstallConfirmed(removeVoices: true)
            #expect(actions.events == Array(repeating: "verify", count: refusedVerification))
            #expect(await runner.calls.count == refusedVerification - 1)
            #expect(model.notice?.contains("App not moved to Trash") == true)
        }
    }

    @Test func trashFailureReportsActualCleanupAndOffersFinderWithoutQuitting() async {
        let actions = RemovalRecorder(denyTrash: true)
        let model = VoiceMaintenance(cli: RemovalRunner(), app: actions.actions)
        await model.uninstallConfirmed(removeVoices: true)
        #expect(actions.events == ["verify", "verify", "trash"])
        #expect(model.notice?.contains("Owned files removed") == true)
        #expect(model.notice?.contains("permission denied") == true)
        model.reveal()
        #expect(actions.events.last == "reveal")
    }

    @Test func successfulKeepVoicesQuitsOnlyAfterTrash() async {
        let actions = RemovalRecorder()
        let runner = RemovalRunner()
        let model = VoiceMaintenance(cli: runner, app: actions.actions)
        await model.uninstallConfirmed(removeVoices: false)
        #expect(actions.events == ["verify", "verify", "trash", "quit"])
        #expect(await runner.calls == [["voice", "uninstall-app", "--yes", "--json", "--keep-voices"]])
    }

    @Test func onlyCanonicalStandardBundleLocationIsAccepted() throws {
        let fm = FileManager.default
        let home = fm.temporaryDirectory.appendingPathComponent(UUID().uuidString).resolvingSymlinksInPath()
        let directory = home.appendingPathComponent("Applications")
        let bundle = directory.appendingPathComponent("Jarvis Line.app")
        try fm.createDirectory(at: directory, withIntermediateDirectories: true)
        defer { try? fm.removeItem(at: home) }
        #expect(AppRemovalActions.isStandardBundle(bundle, home: home))
        #expect(!AppRemovalActions.isStandardBundle(directory.appendingPathComponent("Other.app"), home: home))
        #expect(!AppRemovalActions.isStandardBundle(home.appendingPathComponent("Jarvis Line.app"), home: home))
        let target = home.appendingPathComponent("Other.app")
        try fm.createDirectory(at: target, withIntermediateDirectories: false)
        try fm.createSymbolicLink(at: bundle, withDestinationURL: target)
        #expect(!AppRemovalActions.isStandardBundle(bundle, home: home))
    }
}

private actor RemovalRunner: JarvisLineCommandRunning {
    let refusal: Bool
    private(set) var calls: [[String]] = []
    init(refusal: Bool = false) { self.refusal = refusal }
    func run(_ args: [String], stdin: Data?) async throws -> String {
        calls.append(args)
        if args.contains("list") {
            return #"""
            {"version":1,"models":[
            {"id":"piper","label":"Piper","path":"/fixture/Piper","installed":true,"removable":true,"detail":"Partial download"},
            {"id":"kokoro","label":"Kokoro","path":"/fixture/Kokoro","installed":true,"removable":false,"detail":"Switch to the Mac voice first."},
            {"id":"custom","label":"Command","path":"/fixture/custom","installed":true,"removable":true,"detail":"Never managed"}]}
            """#
        }
        if refusal { throw CLIError(stdout: #"{"version":1,"ok":false,"detail":"Stop voice activity and retry"}"#, stderr: "") }
        return #"{"version":1,"ok":true,"detail":"Owned files removed"}"#
    }
}

private final class RemovalRecorder {
    var events: [String] = []
    let refuseOn: Int?
    let denyTrash: Bool
    init(refuseOn: Int? = nil, denyTrash: Bool = false) {
        self.refuseOn = refuseOn
        self.denyTrash = denyTrash
    }
    var actions: AppRemovalActions {
        let path = URL(fileURLWithPath: "/fixture/Jarvis Line.app")
        return AppRemovalActions(bundle: path, verify: { url in
            #expect(url == path)
            self.events.append("verify")
            if self.events.count == self.refuseOn { throw CLIError("Invalid bundle identity") }
        }, trash: { url in
            #expect(url == path)
            self.events.append("trash")
            if self.denyTrash { throw CLIError("permission denied") }
        }, reveal: { url in
            #expect(url == path)
            self.events.append("reveal")
        }, quit: { self.events.append("quit") })
    }
}
