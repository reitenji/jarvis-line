import AppKit
import Testing
@testable import JarvisLine

@MainActor
struct SetupAssistantModelTests {
    @Test func macQuickStartIsDryUntilApplyAndDoneCannotReapply() async throws {
        let fresh = Self.englishInspection(currentTTS: "kokoro", kokoroReady: false)
        let runner = AssistantFakeRunner(inspections: [fresh, fresh], applyOutput: Self.successResult)
        let model = SetupAssistantModel(runner: runner)
        await model.load()
        #expect(model.quickSystemVoice == "system")
        model.reviewQuickStart(voice: "system")
        #expect(model.step == .review)
        #expect(await runner.calls.map(\.args) == [["setup", "inspect", "--json"]])
        #expect(!model.canCopyInstructions)
        await model.apply()
        let payload = try #require(await runner.lastApplyPayload)
        let json = try #require(JSONSerialization.jsonObject(with: payload) as? [String: Any])
        #expect(json["tts"] as? String == "system")
        #expect(json["install_kokoro"] as? Bool == false)
        #expect(json["accept_kokoro_license"] as? Bool == false)
        #expect(json["install_codex_hook"] as? Bool == false)
        #expect(json["test_voice"] as? Bool == false)
        #expect(json["start_runtime"] as? Bool == false)
        #expect(json["instruction_scope"] as? String == "project")
        #expect(json["project_path"] == nil)
        #expect(model.step == .complete)
        let board = NSPasteboard.withUniqueName()
        defer { board.releaseGlobally() }
        model.copyInstructions(to: board)
        #expect(board.string(forType: .string) == "## Jarvis Line")
        #expect(model.copiedInstructions)
        model.next()
        model.back()
        await model.apply()
        #expect(model.step == .complete)
        #expect(await runner.applyCallCount == 1)
    }

    @Test func quickCodexConnectionAndAudibleTestNeedSeparateOptIns() async throws {
        let fresh = Self.englishInspection(currentTTS: "system")
        let waiting = #"""
        {"version":1,"ok":true,"steps":[{"name":"codex_hook","ok":true},{"name":"runtime","ok":true},{"name":"doctor","ok":true,"status":"waiting-for-codex-session"}],"instruction":{"target":"codex","scope":"global","filename":"AGENTS.md","destination":"~/.codex/AGENTS.md","command":"","text":"## Jarvis Line"}}
        """#
        let runner = AssistantFakeRunner(inspections: [fresh, fresh], applyOutput: waiting)
        let model = SetupAssistantModel(runner: runner)
        await model.load()
        #expect(!model.plan.startRuntime)
        model.reviewQuickStart(voice: "system")
        model.connectCodexForQuickStart(true)
        #expect(model.plan.startRuntime)
        #expect(!model.plan.testVoice)
        model.connectCodexForQuickStart(false)
        #expect(model.plan.agentTarget == "agents")
        #expect(model.plan.instructionScope == "project")
        #expect(!model.plan.installCodexHook)
        #expect(!model.plan.startRuntime)
        model.connectCodexForQuickStart(true)
        model.plan.testVoice = true
        #expect(await runner.calls.map(\.args) == [["setup", "inspect", "--json"]])
        await model.apply()
        let payload = try #require(await runner.lastApplyPayload)
        let json = try #require(JSONSerialization.jsonObject(with: payload) as? [String: Any])
        #expect(json["agent_target"] as? String == "codex")
        #expect(json["instruction_scope"] as? String == "global")
        #expect(json["install_codex_hook"] as? Bool == true)
        #expect(json["test_voice"] as? Bool == true)
        #expect(json["start_runtime"] as? Bool == true)
        #expect(json["project_path"] == nil)
        #expect(json["instruction_path"] == nil)
        #expect(model.step == .complete)
        #expect(model.result?.waitingForCodexSession == true)
    }

    @Test func kokoroRequiresFreshConsentAndIsEnglishOnly() async throws {
        let fresh = Self.englishInspection(currentTTS: "system", kokoroReady: false)
        let runner = AssistantFakeRunner(inspections: [fresh, fresh], applyOutput: Self.successResult)
        let model = SetupAssistantModel(runner: runner)
        await model.load()
        model.reviewQuickStart(voice: "kokoro")
        await model.apply()
        #expect(!model.canContinue)
        #expect(await runner.applyCallCount == 0)
        model.installAccepted = true
        model.back()
        model.reviewQuickStart(voice: "kokoro")
        #expect(!model.canContinue)
        model.installAccepted = true
        await model.apply()
        let payload = try #require(await runner.lastApplyPayload)
        let json = try #require(JSONSerialization.jsonObject(with: payload) as? [String: Any])
        #expect(json["tts"] as? String == "kokoro")
        #expect(json["install_kokoro"] as? Bool == true)
        #expect(json["accept_kokoro_license"] as? Bool == true)
        let other = SetupAssistantModel(runner: runner)
        other.preload(try SetupInspection.decode(Self.turkishInspection(currentTTS: "system")))
        other.reviewQuickStart(voice: "kokoro")
        #expect(other.step == .welcome)
    }

    @Test func quickStartDefersToConfigurationCreatedBeforeApply() async {
        let fresh = Self.englishInspection(currentTTS: "system")
        let existing = Self.englishInspection(currentTTS: "kokoro").replacingOccurrences(of: #""config_exists":false"#, with: #""config_exists":true"#)
        let runner = AssistantFakeRunner(inspections: [fresh, existing], applyOutput: Self.successResult)
        let model = SetupAssistantModel(runner: runner)
        await model.load()
        model.reviewQuickStart(voice: "system")
        await model.apply()
        #expect(model.step == .welcome)
        #expect(!model.offersQuickStart)
        #expect(model.plan.tts == "kokoro")
        model.reviewQuickStart(voice: "system")
        #expect(model.step == .welcome)
        #expect(await runner.applyCallCount == 0)
    }

    @Test func temporaryCopyCannotApplyEvenWithAReviewedVoice() async {
        let runner = AssistantFakeRunner(inspections: [Self.englishInspection(currentTTS: "system")], applyOutput: Self.successResult)
        let model = SetupAssistantModel(runner: runner, temporaryCopy: true)
        await model.load()
        model.reviewQuickStart(voice: "system")
        #expect(model.step == .welcome)
        model.step = .review
        await model.apply()
        #expect(!model.canContinue)
        #expect(await runner.applyCallCount == 0)
    }

    @Test func retryAfterPartialApplyKeepsReviewedChoicesAndCompletesOnce() async throws {
        let fresh = Self.englishInspection(currentTTS: "system")
        let failure = Self.successResult.replacingOccurrences(of: #""ok":true,"steps""#, with: #""ok":false,"error":"health check failed","steps""#)
        let runner = AssistantFakeRunner(inspections: [fresh, fresh], applyOutput: failure, retryOutput: Self.successResult)
        var completions = 0
        let model = SetupAssistantModel(runner: runner) { completions += 1 }
        await model.load()
        model.reviewQuickStart(voice: "system")
        model.plan.testVoice = true
        await model.apply()
        #expect(model.step == .review)
        #expect(model.errorMessage?.contains("settings were saved") == true)
        #expect(!model.canCopyInstructions)
        #expect(completions == 0)
        let approved = await runner.lastApplyPayload
        await model.apply()
        #expect(model.step == .complete)
        #expect(completions == 1)
        let retried = await runner.lastApplyPayload
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        let first = try decoder.decode(SetupPlanPayload.self, from: #require(approved))
        let second = try decoder.decode(SetupPlanPayload.self, from: #require(retried))
        #expect(second == first)
    }

    @Test func missingInspectorBlocksSetupUntilRetrySucceeds() async {
        let runner = AssistantFakeRunner(inspections: ["not an inspection", Self.englishInspection(currentTTS: "system")],
                                         applyOutput: Self.successResult)
        let model = SetupAssistantModel(runner: runner)
        await model.load()
        #expect(!model.canContinue)
        model.next()
        #expect(model.step == .welcome)
        #expect(model.errorMessage != nil)
        await model.load()
        #expect(model.canContinue)
        #expect(model.errorMessage == nil)
        #expect(await runner.applyCallCount == 0)
    }

    @Test func loadAndLanguageReinspectionKeepAvailableCurrentBackend() async throws {
        let runner = AssistantFakeRunner(
            inspections: [
                Self.englishInspection(currentTTS: "system"),
                Self.turkishInspection(currentTTS: "system"),
            ],
            applyOutput: Self.successResult
        )
        let model = SetupAssistantModel(runner: runner)

        await model.load()
        model.selectLanguage("Turkish")
        await model.continueFromLanguage()

        #expect(model.step == .voice)
        #expect(model.plan.language == "Turkish")
        #expect(model.plan.tts == "system")
        let calls = await runner.calls
        #expect(calls.map(\.args) == [
            ["setup", "inspect", "--json"],
            ["setup", "inspect", "--json", "--language", "Turkish"],
        ])
    }

    @Test func languageReinspectionFallsBackToRecommendedAvailableBackend() async throws {
        let runner = AssistantFakeRunner(
            inspections: [
                Self.englishInspection(currentTTS: "kokoro"),
                Self.turkishInspection(currentTTS: "kokoro"),
            ],
            applyOutput: Self.successResult
        )
        let model = SetupAssistantModel(runner: runner)

        await model.load()
        model.selectLanguage("Turkish")
        await model.continueFromLanguage()

        #expect(model.plan.tts == "system")
    }

    @Test func unavailableBackendAndUnacceptedKokoroInstallBlockContinue() async throws {
        let runner = AssistantFakeRunner(
            inspections: [Self.englishInspection(currentTTS: "system", kokoroReady: false)],
            applyOutput: Self.successResult
        )
        let model = SetupAssistantModel(runner: runner)

        await model.load()
        model.step = .voice
        model.selectBackend("missing")
        #expect(model.plan.tts == "system")

        model.selectBackend("kokoro")
        #expect(!model.canContinue)
        model.installAccepted = true
        #expect(model.canContinue)
        model.cancel()

        let applyCallCount = await runner.applyCallCount
        #expect(applyCallCount == 0)
    }

    @Test func projectScopeRequiresSelectedDirectory() async {
        let model = SetupAssistantModel(runner: AssistantFakeRunner(inspections: [], applyOutput: Self.successResult))
        model.step = .agent
        model.setInstructionScope("project")
        model.plan.projectPath = nil

        #expect(!model.canContinue)
        model.selectProjectDirectory(URL(fileURLWithPath: "/tmp/project", isDirectory: true))
        #expect(model.canContinue)
    }

    @Test func piperConsentIsScopedToVoiceAndLanguageAndNotNeededWhenReady() async throws {
        let missing = Self.englishInspection(currentTTS: "kokoro", kokoroReady: false)
            .replacingOccurrences(of: #""id":"kokoro""#, with: #""id":"piper""#)
        let ready = Self.englishInspection(currentTTS: "piper").replacingOccurrences(of: #""id":"kokoro""#, with: #""id":"piper""#)
        let runner = AssistantFakeRunner(inspections: [missing, Self.turkishInspection(currentTTS: "system"), ready], applyOutput: Self.successResult)
        let model = SetupAssistantModel(runner: runner)
        await model.load()
        #expect(model.plan.tts == "system")
        model.reviewQuickStart(voice: "piper")
        await model.apply()
        #expect(await runner.applyCallCount == 0)
        model.installAccepted = true
        #expect(model.plan.installPiper && model.plan.acceptPiperLicense)
        #expect(!model.plan.installKokoro && !model.plan.acceptKokoroLicense)
        model.back()
        #expect(!model.plan.installPiper && !model.plan.acceptPiperLicense)
        model.next()
        model.selectLanguage("Turkish")
        await model.continueFromLanguage()
        model.selectBackend("piper")
        #expect(model.plan.tts == "system")

        let settings = SetupAssistantModel(runner: runner)
        await settings.reviewSettingsVoice("piper", speechEnabled: false)
        #expect(settings.canContinue && !settings.plan.installPiper)
        await settings.apply()
        let payload = try #require(await runner.lastApplyPayload)
        let json = try #require(JSONSerialization.jsonObject(with: payload) as? [String: Any])
        #expect(json["tts"] as? String == "piper")
        #expect(json["speak_mode"] as? String == "off")
        #expect(json["install_piper"] as? Bool == false)
        #expect(json["accept_piper_license"] as? Bool == false)
    }

    @Test func settingsPiperInstallationIsExplicitAndRetryable() async throws {
        let missing = Self.englishInspection(currentTTS: "system", kokoroReady: false)
            .replacingOccurrences(of: #""id":"kokoro""#, with: #""id":"piper""#)
        let runner = AssistantFakeRunner(inspections: [missing], applyOutput: #"{"version":1,"ok":false,"error":"Piper download failed"}"#, retryOutput: Self.successResult)
        let model = SetupAssistantModel(runner: runner)
        await model.reviewSettingsVoice("piper", speechEnabled: true)
        #expect(!model.canContinue)
        model.installAccepted = true
        await model.apply()
        #expect(model.step == .review && model.errorMessage == "Piper download failed")
        await model.apply()
        #expect(model.step == .complete)
        let payload = try #require(await runner.lastApplyPayload)
        let json = try #require(JSONSerialization.jsonObject(with: payload) as? [String: Any])
        #expect(json["install_piper"] as? Bool == true && json["accept_piper_license"] as? Bool == true)
        #expect(!model.plan.installKokoro && !model.plan.startRuntime && !model.plan.installCodexHook && !model.plan.testVoice)
    }

    @Test func existingUnknownVoiceAndMissingCapabilityAreNotSilentlyReplaced() async throws {
        let existing = Self.englishInspection(currentTTS: "command")
            .replacingOccurrences(of: #""config_exists":false"#, with: #""config_exists":true"#)
        let model = SetupAssistantModel(runner: AssistantFakeRunner(inspections: [existing, existing], applyOutput: ""))
        await model.reviewSettingsVoice("piper", speechEnabled: true)
        #expect(model.step == .welcome && model.errorMessage != nil)
        #expect(model.plan.tts == "command")
        #expect(!model.plan.installPiper)
        model.next()
        await model.continueFromLanguage()
        #expect(model.step == .voice && !model.canContinue)
        #expect(model.plan.tts == "command")
        model.selectBackend("system")
        #expect(model.canContinue)
    }

    @Test func globalScopeClearsProjectPathBeforeApplying() async throws {
        let runner = AssistantFakeRunner(
            inspections: [Self.englishInspection(currentTTS: "system")],
            applyOutput: Self.successResult
        )
        let model = SetupAssistantModel(runner: runner)

        await model.load()
        model.selectProjectDirectory(URL(fileURLWithPath: "/tmp/project", isDirectory: true))
        model.setInstructionScope("global")
        model.step = .review
        await model.apply()

        let lastApplyPayload = await runner.lastApplyPayload
        let payload = try #require(lastApplyPayload)
        let json = try #require(JSONSerialization.jsonObject(with: payload) as? [String: Any])
        #expect(model.plan.projectPath == nil)
        #expect(json["instruction_scope"] as? String == "global")
        #expect(json["project_path"] == nil || json["project_path"] is NSNull)
    }

    @Test func applySubmitsReviewedSnakeCasePlanAndCompletesOnce() async throws {
        let runner = AssistantFakeRunner(
            inspections: [Self.englishInspection(currentTTS: "system")],
            applyOutput: Self.successResult
        )
        var completionCount = 0
        let model = SetupAssistantModel(runner: runner) {
            completionCount += 1
        }

        await model.load()
        model.step = .review
        model.plan.projectPath = "/tmp/project"
        await model.apply()
        await model.apply()

        let lastApplyPayload = await runner.lastApplyPayload
        let payload = try #require(lastApplyPayload)
        let json = try #require(JSONSerialization.jsonObject(with: payload) as? [String: Any])
        #expect(model.step == .complete)
        #expect(model.result?.ok == true)
        #expect(json["agent_target"] as? String == "agents")
        #expect(json["install_codex_hook"] as? Bool == false)
        #expect(json["instruction_scope"] as? String == "project")
        #expect(json["project_path"] as? String == "/tmp/project")
        let applyCallCount = await runner.applyCallCount
        #expect(applyCallCount == 1)
        #expect(completionCount == 1)
        model.back()
        #expect(model.step == .complete)
    }

    @Test func failedBareApplyReturnsToReviewWithReadableError() async {
        let runner = AssistantFakeRunner(
            inspections: [Self.englishInspection(currentTTS: "system")],
            applyOutput: #"{"version":1,"ok":false,"error":"setup plan must be valid JSON"}"#
        )
        let model = SetupAssistantModel(runner: runner)

        await model.load()
        model.step = .review
        model.plan.projectPath = "/tmp/project"
        await model.apply()

        #expect(model.step == .review)
        #expect(model.errorMessage == "setup plan must be valid JSON")
        #expect(model.result?.instruction == nil)
        #expect(!model.canCopyInstructions)
    }

    @Test func codexHookRequiresAnExplicitCodexChoiceAndSeparateApproval() async {
        let model = SetupAssistantModel(runner: AssistantFakeRunner(inspections: [], applyOutput: Self.successResult))

        #expect(model.plan.agentTarget == "agents")
        #expect(!model.plan.installCodexHook)
        model.setAgentTarget("codex")
        #expect(!model.plan.installCodexHook)
        model.plan.installCodexHook = true
        #expect(model.plan.installCodexHook)
        model.setAgentTarget("claude")
        #expect(!model.plan.installCodexHook)
    }

    @Test func speechOffDisablesAttentionControlWithoutDeletingPreference() async {
        let model = SetupAssistantModel(runner: AssistantFakeRunner(inspections: [], applyOutput: Self.successResult))
        model.plan.attentionEnabled = true

        model.plan.speakMode = "off"

        #expect(!model.attentionAlertsAvailable)
        #expect(model.plan.attentionEnabled)
    }

    @Test func firstRunOfferPolicyUsesAuthoritativeConfigAndStoredPreference() {
        #expect(SetupAssistantFirstRunController.shouldOffer(configExists: false, wasOffered: false))
        #expect(!SetupAssistantFirstRunController.shouldOffer(configExists: true, wasOffered: false))
        #expect(!SetupAssistantFirstRunController.shouldOffer(configExists: false, wasOffered: true))
    }

    @Test func firstRunInspectionRetriesUntilOneSuccessfulCheck() {
        var state = SetupFirstRunInspectionState()

        #expect(state.needsInspection)
        let firstAttempt = state.beginInspection()
        #expect(firstAttempt)
        state.recordFailedInspection()
        #expect(state.needsInspection)
        let retryAttempt = state.beginInspection()
        #expect(retryAttempt)
        state.recordSuccessfulInspection()
        #expect(!state.needsInspection)
    }

    @Test func otherLanguageValidationRejectsUnsafeInputBeforeInspect() async {
        let runner = AssistantFakeRunner(inspections: [], applyOutput: Self.successResult)
        let model = SetupAssistantModel(runner: runner)
        model.step = .language
        model.setOtherLanguage("English/Spanish")

        #expect(!model.canContinue)
        #expect(model.languageValidationMessage == "Language name contains unsupported characters.")
        await model.continueFromLanguage()
        let calls = await runner.calls
        #expect(calls.isEmpty)

        model.setOtherLanguage("K'iche'")
        #expect(model.canContinue)
        #expect(model.languageValidationMessage == nil)

        model.setOtherLanguage("English\u{200B}")
        #expect(!model.canContinue)
        #expect(model.languageValidationMessage == "Language name is invalid.")

        model.setOtherLanguage(String(repeating: "a\u{0301}", count: 41))
        #expect(!model.canContinue)
        #expect(model.languageValidationMessage == "Enter a full language name (up to 80 characters).")
    }

    @Test func inspectionErrorUsesVersionedCLIMessage() async {
        let runner = AssistantFakeRunner(
            inspections: [#"{"version":1,"ok":false,"error":"use a full language name, for example English"}"#],
            applyOutput: Self.successResult
        )
        let model = SetupAssistantModel(runner: runner)

        await model.load()

        #expect(model.errorMessage == "use a full language name, for example English")
    }

    @Test func instructionDestinationKeepsGlobalFilePathAndAppendsProjectFilenameOnce() {
        let global = SetupInstructionResult(
            target: "codex",
            scope: "global",
            filename: "AGENTS.md",
            destination: "~/.codex/AGENTS.md",
            command: "",
            text: ""
        )
        let project = SetupInstructionResult(
            target: "codex",
            scope: "project",
            filename: "AGENTS.md",
            destination: "/tmp/project",
            command: "",
            text: ""
        )

        #expect(SetupAssistantModel.instructionDestination(for: global) == "~/.codex/AGENTS.md")
        #expect(SetupAssistantModel.instructionDestination(for: project) == "/tmp/project/AGENTS.md")
    }

    @Test func successResultFixtureDecodesAsVersionedJSON() throws {
        let result = try SetupApplyResult.decode(Self.successResult)

        #expect(result.ok)
        #expect(result.instruction?.command == "jarvis-line instructions print agents --language \"English\"")
    }

    private static func englishInspection(currentTTS: String, kokoroReady: Bool = true) -> String {
        #"""
        {"version":1,"environment":{"platform":"Darwin","config_exists":false},"current":{"tts":"\#(currentTTS)","line_language":"English","speak_mode":"final_only"},"language":"English","ui_options":{"line_language":["English","Turkish"]},"backend_options":[{"id":"kokoro","label":"Kokoro local","available":true,"ready":\#(kokoroReady),"recommended":true,"requires_install":\#(!kokoroReady),"detail":"\#(kokoroReady ? "ready" : "assets missing")"},{"id":"system","label":"System voice","available":true,"ready":true,"recommended":false,"requires_install":false,"detail":"say"}]}
        """#
    }

    private static func turkishInspection(currentTTS: String) -> String {
        #"""
        {"version":1,"environment":{"platform":"Darwin","config_exists":false},"current":{"tts":"\#(currentTTS)","line_language":"Turkish","speak_mode":"final_only"},"language":"Turkish","ui_options":{"line_language":["English","Turkish"]},"backend_options":[{"id":"kokoro","label":"Kokoro local","available":false,"ready":true,"recommended":false,"requires_install":false,"detail":"Use a matching custom model for non-English speech."},{"id":"system","label":"System voice","available":true,"ready":true,"recommended":true,"requires_install":false,"detail":"say"}]}
        """#
    }

    private static let successResult = #"""
    {"version":1,"ok":true,"steps":[{"name":"config_write","ok":true}],"instruction":{"target":"agents","scope":"project","filename":"AGENTS.md","destination":"/tmp/project","command":"jarvis-line instructions print agents --language \"English\"","text":"## Jarvis Line"}}
    """#
}

private actor AssistantFakeRunner: JarvisLineCommandRunning {
    struct Call: Sendable {
        let args: [String]
        let stdin: Data?
    }

    private var inspections: [String]
    private var applyOutput: String
    private let retryOutput: String?
    private(set) var calls: [Call] = []

    init(inspections: [String], applyOutput: String, retryOutput: String? = nil) {
        self.inspections = inspections
        self.applyOutput = applyOutput
        self.retryOutput = retryOutput
    }

    var applyCallCount: Int {
        calls.filter { $0.args.contains("apply") }.count
    }

    var lastApplyPayload: Data? {
        calls.last { $0.args.contains("apply") }?.stdin
    }

    func run(_ args: [String], stdin: Data?) async throws -> String {
        calls.append(Call(args: args, stdin: stdin))
        if args.contains("inspect") {
            guard !inspections.isEmpty else {
                throw CLIError("unexpected setup inspection")
            }
            return inspections.removeFirst()
        }
        defer { if let retryOutput { applyOutput = retryOutput } }
        return applyOutput
    }
}
