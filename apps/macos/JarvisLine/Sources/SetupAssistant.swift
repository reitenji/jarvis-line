import AppKit
import SwiftUI

@MainActor
final class SetupAssistantModel: ObservableObject {
    enum Step: Int, CaseIterable {
        case welcome
        case language
        case voice
        case speech
        case agent
        case review
        case applying
        case complete

        var title: String {
            switch self {
            case .welcome: return "Welcome"
            case .language: return "Language"
            case .voice: return "Voice"
            case .speech: return "Speech"
            case .agent: return "Agent & Scope"
            case .review: return "Review"
            case .applying: return "Applying"
            case .complete: return "Complete"
            }
        }
    }

    @Published var step: Step = .welcome
    @Published private(set) var inspection: SetupInspection?
    @Published var plan = SetupPlanPayload.defaults
    @Published private(set) var result: SetupApplyResult?
    @Published private(set) var isBusy = false
    @Published private(set) var quickReview = false
    @Published private(set) var copiedInstructions = false
    @Published var errorMessage: String?
    @Published var languageSelection = "English"
    @Published var otherLanguage = ""
    @Published var installAccepted = false {
        didSet {
            let approved = installAccepted && selectedBackend?.selectable(language: plan.language) == true &&
                selectedBackend?.requiresInstall == true
            plan.installKokoro = approved && plan.tts == "kokoro"
            plan.acceptKokoroLicense = plan.installKokoro
            plan.installPiper = approved && plan.tts == "piper"
            plan.acceptPiperLicense = plan.installPiper
        }
    }

    private let runner: any JarvisLineCommandRunning
    let temporaryCopy: Bool
    private var initialInspection: SetupInspection?
    private let didComplete: @MainActor () async -> Void
    private var didNotifyCompletion = false

    init(
        runner: any JarvisLineCommandRunning = JarvisLineCLI(),
        temporaryCopy: Bool = SetupInstallLocation.isTemporary,
        didComplete: @escaping @MainActor () async -> Void = {}
    ) {
        self.runner = runner
        self.temporaryCopy = temporaryCopy
        self.didComplete = didComplete
    }

    var languageOptions: [String] {
        let values = inspection?.languages ?? []
        return values.isEmpty ? ["English", "Turkish"] : values
    }

    var selectedBackend: SetupBackendOption? {
        inspection?.backendOptions.first { $0.id == plan.tts }
    }

    var visibleBackendOptions: [SetupBackendOption] {
        (inspection?.backendOptions ?? []).filter { $0.id != "command" || $0.available }
    }

    var quickSystemVoice: String? {
        ["system", "macos"].first { id in
            inspection?.backendOptions.contains { $0.id == id && $0.available && $0.ready && !$0.requiresInstall } == true
        }
    }

    var offersQuickStart: Bool { inspection?.configExists == false }

    var optionalVoices: [SetupBackendOption] {
        visibleBackendOptions.filter { ["kokoro", "piper"].contains($0.id) && $0.selectable(language: plan.language) }
    }

    private var approvedVoice: Bool {
        guard let backend = selectedBackend, backend.selectable(language: plan.language) else { return false }
        return backend.requiresInstall ? (plan.installPiper && plan.acceptPiperLicense && backend.id == "piper") ||
            (plan.installKokoro && plan.acceptKokoroLicense && backend.id == "kokoro") : backend.ready
    }

    var canContinue: Bool {
        guard !isBusy else { return false }
        switch step {
        case .welcome:
            return inspection != nil && !temporaryCopy
        case .language:
            return Self.isValidFullLanguage(languageInputForValidation)
        case .voice:
            return approvedVoice
        case .agent:
            return plan.instructionScope != "project" || plan.projectPath != nil
        case .review:
            return !temporaryCopy && approvedVoice
        case .applying, .complete:
            return false
        default:
            return true
        }
    }

    var canClose: Bool {
        step != .applying
    }

    var canCopyInstructions: Bool {
        guard step == .complete, let text = result?.instruction?.text.trimmingCharacters(in: .whitespacesAndNewlines) else {
            return false
        }
        return !text.isEmpty
    }

    var isNonEnglish: Bool {
        plan.language.caseInsensitiveCompare("English") != .orderedSame
    }

    var attentionAlertsAvailable: Bool {
        plan.speakMode != "off"
    }

    var languageValidationMessage: String? {
        Self.languageValidationMessage(for: languageInputForValidation)
    }

    private var languageInputForValidation: String {
        languageSelection == "Other language..." ? otherLanguage : plan.language
    }

    var reviewActions: [String] {
        var actions = ["Write the reviewed Jarvis Line configuration", "Run a local health check"]
        if plan.installKokoro {
            actions.insert("Download and verify the Kokoro model and voice files", at: 0)
        }
        if plan.installPiper {
            actions.insert("Download and verify the English Piper model and its configuration", at: 0)
        }
        if plan.installCodexHook {
            actions.append("Install or refresh the bundled Codex hook")
        } else {
            actions.append("Leave existing agent connections unchanged")
        }
        if plan.startRuntime {
            actions.append("Start or restart Jarvis Line")
        }
        if plan.testVoice {
            actions.append("Play the approved voice test")
        }
        actions.append("Prepare instructions to copy; no agent files will be edited")
        return actions
    }

    func load() async {
        guard !isBusy else { return }
        isBusy = true
        defer { isBusy = false }
        do {
            preload(try await inspect())
            errorMessage = nil
        } catch {
            inspection = nil
            initialInspection = nil
            errorMessage = error.localizedDescription
        }
    }

    func preload(_ inspection: SetupInspection) {
        initialInspection = inspection
        applyInspection(inspection)
    }

    func reviewSettingsVoice(_ id: String, speechEnabled: Bool) async {
        await load()
        guard let inspection else { return }
        guard let option = inspection.backendOptions.first(where: { $0.id == id }),
              option.selectable(language: plan.language) else {
            errorMessage = "\(SettingsPresentation.ttsLabel(id)) isn't available for \(plan.language) with this helper. Keep your current voice or change the spoken language first."
            return
        }
        selectBackend(id)
        if !speechEnabled { plan.speakMode = "off" }
        step = .review
    }

    func reviewQuickStart(voice: String) {
        guard step == .welcome, canContinue, offersQuickStart,
              voice == quickSystemVoice || optionalVoices.contains(where: { $0.id == voice }) else { return }
        selectBackend(voice)
        quickReview = true
        step = .review
        errorMessage = nil
    }

    func selectLanguage(_ language: String) {
        languageSelection = language
        if language == "Other language..." {
            plan.language = otherLanguage.trimmingCharacters(in: .whitespacesAndNewlines)
        } else {
            otherLanguage = ""
            plan.language = language
        }
    }

    func setOtherLanguage(_ language: String) {
        otherLanguage = language
        languageSelection = "Other language..."
        plan.language = language.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    func continueFromLanguage() async {
        guard canContinue else { return }
        isBusy = true
        defer { isBusy = false }
        do {
            let language = plan.language
            let priorBackendID = plan.tts
            let updatedInspection = try await inspect(language: language)
            inspection = updatedInspection
            let available = updatedInspection.backendOptions.filter { $0.selectable(language: language) }
            let reviewingSavedVoice = initialInspection?.configExists == true && initialInspection?.current.tts == priorBackendID &&
                initialInspection?.current.language.caseInsensitiveCompare(language) == .orderedSame
            let selected = available.first(where: { $0.id == priorBackendID })
                ?? available.first(where: { $0.id == quickSystemVoice })
                ?? available.first(where: \.recommended)
                ?? available.first
            plan.language = language
            plan.tts = reviewingSavedVoice ? priorBackendID : selected?.id ?? "system"
            installAccepted = false
            step = .voice
            errorMessage = nil
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    func selectBackend(_ id: String) {
        guard let backend = visibleBackendOptions.first(where: { $0.id == id && $0.selectable(language: plan.language) }) else {
            return
        }
        plan.tts = backend.id
        installAccepted = false
    }

    func setAgentTarget(_ target: String) {
        guard ["codex", "claude", "gemini", "agents"].contains(target) else { return }
        plan.agentTarget = target
        if target != "codex" {
            plan.installCodexHook = false
        }
    }

    func connectCodexForQuickStart(_ connect: Bool) {
        guard quickReview, step == .review, !isBusy else { return }
        setAgentTarget(connect ? "codex" : "agents")
        setInstructionScope(connect ? "global" : "project")
        plan.installCodexHook = connect
        plan.startRuntime = connect
    }

    func setInstructionScope(_ scope: String) {
        guard ["project", "global"].contains(scope) else { return }
        plan.instructionScope = scope
        if scope == "global" {
            plan.projectPath = nil
        }
    }

    func selectProjectDirectory(_ url: URL) {
        guard url.isFileURL else { return }
        plan.projectPath = url.path
    }

    func next() {
        guard canContinue, step != .review, step != .language,
              let index = Step.allCases.firstIndex(of: step),
              index + 1 < Step.allCases.count else {
            return
        }
        step = Step.allCases[index + 1]
        errorMessage = nil
    }

    func back() {
        guard !isBusy,
              canClose, step != .complete,
              let index = Step.allCases.firstIndex(of: step),
              index > 0 else {
            return
        }
        step = quickReview ? .welcome : Step.allCases[index - 1]
        if step == .welcome, let initialInspection {
            quickReview = false
            result = nil
            applyInspection(initialInspection)
        }
        errorMessage = nil
    }

    func cancel() {
        guard canClose else { return }
        errorMessage = nil
    }

    func apply() async {
        guard step == .review, canContinue else { return }
        isBusy = true
        step = .applying
        errorMessage = nil
        defer { isBusy = false }

        do {
            // A quick start must not replace a configuration created while the welcome window was open.
            if quickReview, result?.steps.contains(where: { $0.id == "config_write" && $0.ok }) != true {
                let latest = try await inspect()
                if latest.configExists {
                    preload(latest)
                    step = .welcome
                    quickReview = false
                    errorMessage = "A configuration was found. Your settings haven't been changed. Review them before applying setup."
                    return
                }
            }
            let decoded = try await applySetup(plan, using: runner)
            result = decoded
            if decoded.ok {
                step = .complete
                if !didNotifyCompletion {
                    didNotifyCompletion = true
                    await didComplete()
                }
            } else {
                step = .review
                errorMessage = readableError(for: decoded)
            }
        } catch {
            step = .review
            errorMessage = error.localizedDescription
        }
    }

    func copyInstructions(to pasteboard: NSPasteboard = .general) {
        guard canCopyInstructions, let text = result?.instruction?.text else { return }
        pasteboard.clearContents()
        copiedInstructions = pasteboard.setString(text, forType: .string)
    }

    func testVoice() async {
        guard step == .complete, !isBusy else { return }
        isBusy = true
        defer { isBusy = false }
        do {
            _ = try await runner.run(["tts", "test", "--text", "Jarvis line setup is ready."])
            errorMessage = nil
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    static func instructionDestination(for instruction: SetupInstructionResult) -> String {
        guard instruction.scope == "project" else { return instruction.destination }
        if instruction.destination == "the current project" { return "\(instruction.filename) in your project folder" }
        return URL(fileURLWithPath: instruction.destination)
            .appendingPathComponent(instruction.filename)
            .path
    }

    private func applyInspection(_ inspection: SetupInspection) {
        self.inspection = inspection
        plan = SetupPlanPayload(inspection: inspection)
        languageSelection = languageOptions.contains(plan.language) ? plan.language : "Other language..."
        otherLanguage = languageSelection == "Other language..." ? plan.language : ""
        installAccepted = false
    }

    private func readableError(for result: SetupApplyResult) -> String {
        let reason = result.error
            ?? result.steps.first(where: { !$0.ok })?.detail
            ?? "Setup could not be completed. Review the choices and try again."
        let saved = result.steps.contains { $0.id == "config_write" && $0.ok }
        if result.steps.contains(where: { $0.id == "codex_hook" && !$0.ok }) {
            return "Codex could not be connected. Check that Codex is installed and available, then retry or turn off the Codex connection." + (saved ? " Your voice settings were saved." : "")
        }
        return saved ? "Your voice settings were saved, but setup didn't finish: \(reason). Review your choices and retry." : reason
    }

    private func inspect(language: String? = nil) async throws -> SetupInspection {
        var args = ["setup", "inspect", "--json"]
        if let language {
            args += ["--language", language]
        }

        do {
            let output = try await runner.run(args)
            if let message = Self.cliErrorMessage(in: output) {
                throw SetupAssistantUserError(message: message)
            }
            return try SetupInspection.decode(output)
        } catch let error as CLIError {
            if let message = Self.cliErrorMessage(in: error.stdout) {
                throw SetupAssistantUserError(message: message)
            }
            throw error
        }
    }

    private static func isValidFullLanguage(_ value: String) -> Bool {
        languageValidationMessage(for: value) == nil
    }

    private static func languageValidationMessage(for value: String) -> String? {
        let text = value.trimmingCharacters(in: CharacterSet(charactersIn: " \t\r\n"))
        guard !text.isEmpty, text.unicodeScalars.count <= 80 else { return "Enter a full language name (up to 80 characters)." }
        if text.unicodeScalars.allSatisfy({ $0.isASCII && CharacterSet.letters.contains($0) }) && text.count <= 3 {
            return "Use a full language name, for example English or Turkish."
        }
        let allowedPunctuation = CharacterSet(charactersIn: " -'’()")
        for scalar in text.unicodeScalars {
            if Self.isControlCategory(scalar) {
                return "Language name is invalid."
            }
            if CharacterSet.letters.contains(scalar) || Self.isCombiningMark(scalar) || allowedPunctuation.contains(scalar) {
                continue
            }
            return "Language name contains unsupported characters."
        }
        return nil
    }

    private static func isCombiningMark(_ scalar: Unicode.Scalar) -> Bool {
        switch scalar.properties.generalCategory {
        case .nonspacingMark, .spacingMark, .enclosingMark:
            return true
        default:
            return false
        }
    }

    private static func isControlCategory(_ scalar: Unicode.Scalar) -> Bool {
        switch scalar.properties.generalCategory {
        case .control, .format, .privateUse, .surrogate, .unassigned:
            return true
        default:
            return false
        }
    }

    private static func cliErrorMessage(in output: String) -> String? {
        guard let payload = try? JSONDecoder().decode(SetupAssistantCLIErrorPayload.self, from: Data(output.utf8)),
              payload.version == 1,
              payload.ok == false,
              let error = payload.error?.trimmingCharacters(in: .whitespacesAndNewlines),
              !error.isEmpty else {
            return nil
        }
        return error
    }
}

private struct SetupAssistantCLIErrorPayload: Decodable {
    let version: Int
    let ok: Bool?
    let error: String?
}

private struct SetupAssistantUserError: LocalizedError {
    let message: String

    var errorDescription: String? { message }
}

enum SetupAssistantFirstRunController {
    private static let offeredKey = "setupAssistantWasOffered"

    static func shouldOffer(configExists: Bool, wasOffered: Bool) -> Bool {
        SetupFirstRunPolicy.shouldOffer(configExists: configExists, wasOffered: wasOffered)
    }

    static func wasOffered(defaults: UserDefaults = .standard) -> Bool {
        defaults.bool(forKey: offeredKey)
    }

    static func markOffered(defaults: UserDefaults = .standard) {
        defaults.set(true, forKey: offeredKey)
    }
}

struct SetupFirstRunInspectionState {
    private enum Status {
        case pending
        case inspecting
        case complete
    }

    private var status: Status = .pending

    var needsInspection: Bool {
        status == .pending
    }

    var isInspecting: Bool { status == .inspecting }

    mutating func beginInspection() -> Bool {
        guard status == .pending else { return false }
        status = .inspecting
        return true
    }

    mutating func recordFailedInspection() {
        guard status == .inspecting else { return }
        status = .pending
    }

    mutating func recordSuccessfulInspection() {
        status = .complete
    }
}

@MainActor
final class SetupAssistantWindowController: NSObject, NSWindowDelegate {
    static let shared = SetupAssistantWindowController()

    private var window: NSWindow?
    private var assistantModel: SetupAssistantModel?

    func show(mainModel: JarvisLineModel, initialCheck: Result<SetupInspection, Error>? = nil) {
        if let window {
            window.makeKeyAndOrderFront(nil)
            NSApp.activate(ignoringOtherApps: true)
            return
        }

        let assistantModel = SetupAssistantModel { [weak mainModel] in
            await mainModel?.setupCompleted()
        }
        if let initialCheck {
            switch initialCheck {
            case .success(let inspection): assistantModel.preload(inspection)
            case .failure(let error): assistantModel.errorMessage = error.localizedDescription
            }
        }
        let rootView = SetupAssistantView(model: assistantModel) { [weak self] in
            self?.window?.performClose(nil)
        }
        .frame(minWidth: 640, minHeight: 500)
        .task {
            if initialCheck == nil {
                await assistantModel.load()
            }
        }
        let window = NSWindow(contentViewController: NSHostingController(rootView: rootView))
        window.title = "Jarvis Line Setup Assistant"
        window.styleMask = [.titled, .closable, .miniaturizable, .resizable]
        window.setContentSize(NSSize(width: 700, height: 560))
        window.minSize = NSSize(width: 640, height: 500)
        window.appearance = NSAppearance(named: .darkAqua)
        window.backgroundColor = NSColor(red: 0.05, green: 0.06, blue: 0.08, alpha: 1)
        window.isReleasedWhenClosed = false
        window.delegate = self
        window.center()
        self.window = window
        self.assistantModel = assistantModel
        window.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
    }

    func windowShouldClose(_ sender: NSWindow) -> Bool {
        assistantModel?.canClose ?? true
    }

    func windowWillClose(_ notification: Notification) {
        window = nil
        assistantModel = nil
    }
}

struct SetupAssistantView: View {
    @ObservedObject var model: SetupAssistantModel
    let dismiss: () -> Void

    var body: some View {
        VStack(spacing: 0) {
            header
            Divider()
            HStack(spacing: 0) {
                progressRail
                Divider()
                ScrollView {
                    VStack(alignment: .leading, spacing: 18) {
                        stepContent
                            .disabled(model.isBusy)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(24)
                }
            }
            Divider()
            if let errorMessage = model.errorMessage {
                Label(errorMessage, systemImage: "exclamationmark.triangle.fill")
                    .font(.callout)
                    .foregroundStyle(JarvisTheme.error)
                    .textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 22).padding(.vertical, 8)
            }
            footer
        }
        .preferredColorScheme(.dark)
        .tint(JarvisTheme.cyan)
        .background(JarvisTheme.panelBase)
    }

    private var header: some View {
        HStack(spacing: 12) {
            brandMark
            VStack(alignment: .leading, spacing: 3) {
                Text("Jarvis Line")
                    .font(.system(size: 18, weight: .semibold))
                    .foregroundStyle(JarvisTheme.primaryText)
                Text("Setup Assistant")
                    .font(.system(size: 12, weight: .medium))
                    .foregroundStyle(JarvisTheme.mutedText)
            }
            Spacer()
            VStack(alignment: .trailing, spacing: 3) {
                Text(model.step.title)
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundStyle(JarvisTheme.primaryText)
                Text(model.quickReview ? "Quick setup" : "Step \(min(model.step.rawValue + 1, 6)) of 6")
                    .font(.system(size: 11, weight: .medium, design: .monospaced))
                    .foregroundStyle(JarvisTheme.goldSoft)
            }
        }
        .padding(.horizontal, 22)
        .padding(.vertical, 13)
        .background(JarvisTheme.panelTop)
        .overlay(alignment: .bottom) {
            Rectangle()
                .fill(JarvisTheme.cyan.opacity(0.24))
                .frame(height: 1)
        }
    }

    private var brandMark: some View {
        Group {
            if let image = NSImage(named: "BrandMark") ?? NSImage(named: "AppIcon") {
                Image(nsImage: image)
                    .resizable()
                    .scaledToFit()
                    .padding(3)
            } else {
                Image(systemName: "waveform.circle.fill")
                    .font(.system(size: 26, weight: .semibold))
                    .foregroundStyle(JarvisTheme.cyan)
            }
        }
        .frame(width: 42, height: 42)
        .accessibilityHidden(true)
    }

    private var progressRail: some View {
        VStack(alignment: .leading, spacing: 0) {
            ForEach(Array(setupSteps.enumerated()), id: \.offset) { index, step in
                HStack(spacing: 9) {
                    Image(systemName: progressIcon(for: index))
                        .font(.system(size: 13, weight: .semibold))
                        .foregroundStyle(progressColor(for: index))
                        .frame(width: 18, height: 18)
                    Text(step.title)
                        .font(.system(size: 12, weight: index == currentSetupIndex ? .semibold : .medium))
                        .foregroundStyle(index <= currentSetupIndex ? JarvisTheme.primaryText : JarvisTheme.mutedText)
                        .lineLimit(2)
                }
                .frame(maxWidth: .infinity, alignment: .leading)

                if index < setupSteps.count - 1 {
                    Rectangle()
                        .fill(index < currentSetupIndex ? JarvisTheme.cyan.opacity(0.45) : JarvisTheme.surfaceRaised)
                        .frame(width: 1, height: 20)
                        .padding(.leading, 8)
                }
            }
            Spacer(minLength: 16)
            Label("Local setup", systemImage: "lock.shield")
                .font(.system(size: 11, weight: .medium))
                .foregroundStyle(JarvisTheme.goldSoft)
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 22)
        .frame(width: 160, alignment: .topLeading)
        .frame(maxHeight: .infinity, alignment: .topLeading)
        .background(JarvisTheme.panelTop.opacity(0.58))
    }

    private var setupSteps: [SetupAssistantModel.Step] {
        model.quickReview ? [.welcome, .review] : [.welcome, .language, .voice, .speech, .agent, .review]
    }

    private var currentSetupIndex: Int {
        min(model.step.rawValue, setupSteps.count - 1)
    }

    private func progressIcon(for index: Int) -> String {
        if model.step == .complete || model.step == .applying || index < currentSetupIndex {
            return "checkmark.circle.fill"
        }
        return index == currentSetupIndex ? "circle.inset.filled" : "circle"
    }

    private func progressColor(for index: Int) -> Color {
        if model.step == .complete || index <= currentSetupIndex {
            return JarvisTheme.cyan
        }
        return JarvisTheme.mutedText.opacity(0.72)
    }

    @ViewBuilder
    private var stepContent: some View {
        switch model.step {
        case .welcome:
            welcome
        case .language:
            language
        case .voice:
            voice
        case .speech:
            speech
        case .agent:
            agentAndScope
        case .review:
            review
        case .applying:
            applying
        case .complete:
            complete
        }
    }

    private var welcome: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text(model.inspection?.configExists == true ? "Review your setup" : "Set up your voice")
                .font(.system(size: 24, weight: .semibold))
                .foregroundStyle(JarvisTheme.primaryText)
            if model.temporaryCopy {
                Label(SetupInstallLocation.moveMessage, systemImage: "externaldrive")
            } else if model.inspection == nil {
                if model.isBusy || model.errorMessage == nil {
                    ProgressView("Checking available voices…")
                } else {
                    Text("Setup couldn't check this Mac. Retry the check. If it still fails, reopen a fresh copy of Jarvis Line from Applications.")
                }
            } else if model.offersQuickStart {
                if model.quickSystemVoice != nil {
                    Text("Use the voice already on this Mac. No download is needed, and nothing changes until you apply.")
                        .foregroundStyle(JarvisTheme.mutedText)
                }
                if !model.optionalVoices.isEmpty {
                    Divider()
                    Text("Optional English voices").font(.headline)
                    ForEach(model.optionalVoices) { voice in
                        Button("Review \(SettingsPresentation.ttsLabel(voice.id))…") {
                            model.reviewQuickStart(voice: voice.id)
                        }
                    }
                }
                if model.quickSystemVoice != nil {
                    Button("Customize language, speech, or agent…") { model.next() }
                        .buttonStyle(.link)
                }
            } else {
                Text("We found an existing configuration. Close this window to keep it as it is, or review your settings. Nothing changes until you choose Apply.")
            }
        }
    }

    private var language: some View {
        VStack(alignment: .leading, spacing: 14) {
            sectionTitle("Choose spoken language", detail: "Use a full language name so Jarvis Line can request compatible backend choices.")
            Picker("Language", selection: Binding(
                get: { model.languageSelection },
                set: { model.selectLanguage($0) }
            )) {
                ForEach(model.languageOptions, id: \.self) { language in
                    Text(language).tag(language)
                }
                Text("Other language...").tag("Other language...")
            }
            .pickerStyle(.menu)
            if model.languageSelection == "Other language..." {
                TextField("Full language name", text: Binding(
                    get: { model.otherLanguage },
                    set: { model.setOtherLanguage($0) }
                ))
                .textFieldStyle(.roundedBorder)
                if let message = model.languageValidationMessage {
                    Label(message, systemImage: "exclamationmark.triangle.fill")
                        .font(.system(size: 12))
                        .foregroundStyle(JarvisTheme.error)
                }
            }
        }
    }

    private var voice: some View {
        VStack(alignment: .leading, spacing: 14) {
            sectionTitle("Choose a voice", detail: "Available voices for \(model.plan.language). Downloads require your approval.")
            if model.selectedBackend?.selectable(language: model.plan.language) != true {
                Label("Your saved voice is unavailable. Choose another to continue, or close setup to leave it unchanged.", systemImage: "info.circle")
                    .font(.callout)
            }
            ForEach(model.visibleBackendOptions) { backend in
                Button {
                    model.selectBackend(backend.id)
                } label: {
                    HStack(alignment: .top, spacing: 10) {
                        Image(systemName: model.plan.tts == backend.id ? "largecircle.fill.circle" : "circle")
                            .accessibilityHidden(true)
                            .foregroundStyle(model.plan.tts == backend.id ? JarvisTheme.cyan : JarvisTheme.mutedText)
                        VStack(alignment: .leading, spacing: 4) {
                            HStack {
                                Text(backend.label)
                                    .font(.system(size: 14, weight: .semibold))
                                if backend.id == model.quickSystemVoice {
                                    Text("Recommended")
                                        .font(.system(size: 11, weight: .medium))
                                        .foregroundStyle(JarvisTheme.goldSoft)
                                }
                            }
                            Text(backend.detail)
                                .font(.system(size: 12))
                                .foregroundStyle(JarvisTheme.mutedText)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        Spacer()
                        if !backend.selectable(language: model.plan.language) {
                            Text("Unavailable")
                                .font(.system(size: 11, weight: .medium))
                                .foregroundStyle(JarvisTheme.error)
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.vertical, 6)
                }
                .buttonStyle(.plain)
                .accessibilityAddTraits(model.plan.tts == backend.id ? .isSelected : [])
                .disabled(!backend.selectable(language: model.plan.language))
                if model.plan.tts == backend.id, backend.requiresInstall, backend.selectable(language: model.plan.language) {
                    VoiceInstallConsent(model: model)
                }
                Divider()
            }
            if model.isNonEnglish {
                Label("For a matching system voice, open macOS System Settings > Accessibility > Read & Speak and select a matching system language and voice.", systemImage: "speaker.wave.2")
                    .font(.system(size: 12))
                    .foregroundStyle(JarvisTheme.goldSoft)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    private var speech: some View {
        VStack(alignment: .leading, spacing: 16) {
            sectionTitle("Choose speech behavior", detail: "Speech can stay off, speak final responses, or include meaningful commentary.")
            Toggle("Enable speech", isOn: Binding(
                get: { model.plan.speakMode != "off" },
                set: { model.plan.speakMode = $0 ? "final_only" : "off" }
            ))
            Picker("Speech mode", selection: $model.plan.speakMode) {
                Text("Final responses").tag("final_only")
                Text("Commentary + final").tag("commentary_and_final")
            }
            .pickerStyle(.segmented)
            .disabled(model.plan.speakMode == "off")
            if model.plan.speakMode == "off" {
                Text("Responses won't be spoken.")
                    .font(.system(size: 12))
                    .foregroundStyle(JarvisTheme.mutedText)
            }
            Toggle("Attention alerts", isOn: $model.plan.attentionEnabled)
                .disabled(!model.attentionAlertsAvailable)
            Text("Hear when Codex needs your input. Connect Codex to enable alerts for permission prompts and eligible Plan-mode questions.")
                .font(.system(size: 12))
                .foregroundStyle(JarvisTheme.mutedText)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    private var agentAndScope: some View {
        VStack(alignment: .leading, spacing: 16) {
            sectionTitle("Choose an instruction template and scope", detail: "Choose Codex for the built-in integration, then copy the instructions into AGENTS.md. The other templates are available for manual export.")
            Picker("Instruction template", selection: Binding(
                get: { model.plan.agentTarget },
                set: { model.setAgentTarget($0) }
            )) {
                Text("Generic AGENTS.md").tag("agents")
                Text("Codex").tag("codex")
                Text("CLAUDE.md").tag("claude")
                Text("GEMINI.md").tag("gemini")
            }
            .pickerStyle(.segmented)
            Picker("Scope", selection: Binding(
                get: { model.plan.instructionScope },
                set: { model.setInstructionScope($0) }
            )) {
                Text("Project").tag("project")
                Text("Global").tag("global")
            }
            .pickerStyle(.segmented)
            if model.plan.instructionScope == "project" {
                HStack {
                    Button {
                        chooseProjectDirectory()
                    } label: {
                        Label("Choose Project Folder", systemImage: "folder")
                    }
                    Text(model.plan.projectPath ?? "No project folder selected")
                        .font(.system(size: 12, design: .monospaced))
                        .foregroundStyle(model.plan.projectPath == nil ? JarvisTheme.mutedText : JarvisTheme.primaryText)
                        .lineLimit(1)
                        .truncationMode(.middle)
                }
            }
            if model.plan.agentTarget == "codex" {
                Toggle("Install or refresh the bundled Codex hook", isOn: $model.plan.installCodexHook)
            }
            Toggle("Start or restart Jarvis Line after Apply", isOn: $model.plan.startRuntime)
            Toggle("Run a voice test during Apply", isOn: $model.plan.testVoice)
        }
    }

    private var review: some View {
        VStack(alignment: .leading, spacing: 14) {
            sectionTitle("Review approved actions", detail: "Apply is the only action that changes Jarvis Line configuration or starts runtime work.")
            reviewValue("Language", model.plan.language)
            reviewValue("Voice", model.selectedBackend?.label ?? model.plan.tts)
            reviewValue("Speech", speechLabel(model.plan.speakMode))
            reviewValue("Attention alerts", model.plan.attentionEnabled ? "Enabled" : "Disabled")
            if !model.quickReview {
                reviewValue("Instruction template", instructionTemplateLabel(model.plan.agentTarget))
                reviewValue("Instructions", model.plan.instructionScope == "project" ? "Project folder, manual paste" : "Global instructions, manual paste")
            }
            if model.quickReview && model.selectedBackend?.requiresInstall == true { VoiceInstallConsent(model: model) }
            if model.quickReview {
                Toggle("Connect Codex", isOn: Binding(
                    get: { model.plan.installCodexHook },
                    set: { model.connectCodexForQuickStart($0) }
                ))
                Text(model.plan.installCodexHook
                     ? "Install the Codex connection and enable speech for new sessions. After setup, review and paste the spoken-line instructions into ~/.codex/AGENTS.md yourself."
                     : "Save the voice without starting the listener or installing a Codex connection. You can copy instructions for AGENTS.md in a project folder.")
                    .font(.callout).foregroundStyle(JarvisTheme.mutedText)
                Toggle("Play a voice test", isOn: $model.plan.testVoice)
            }
            Divider()
            ForEach(Array(model.reviewActions.enumerated()), id: \.offset) { _, action in
                Label(action, systemImage: action.contains("Download") ? "arrow.down.circle" : "checkmark.circle")
                    .font(.system(size: 13))
                    .foregroundStyle(action.contains("Download") ? JarvisTheme.goldSoft : JarvisTheme.mutedText)
            }
        }
    }

    private var applying: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("Applying approved setup")
                .font(.system(size: 22, weight: .semibold))
                .foregroundStyle(JarvisTheme.primaryText)
            ProgressView()
                .controlSize(.regular)
            Text("Jarvis Line is validating the reviewed plan and performing only the actions you approved. This can take a moment.")
                .font(.system(size: 13))
                .foregroundStyle(JarvisTheme.mutedText)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    private var complete: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text(model.result?.waitingForCodexSession == true ? "Ready for your next Codex chat" :
                    model.plan.installCodexHook ? "Voice set up for Codex" : "Voice set up")
                .font(.system(size: 22, weight: .semibold))
                .foregroundStyle(JarvisTheme.primaryText)
            Text(model.plan.startRuntime
                 ? "Use the waveform in your menu bar to stop speech or change settings."
                 : "Setup didn't start the voice service. You can start it from the waveform in your menu bar.")
                .font(.callout)
            ForEach(model.result?.steps ?? [], id: \.id) { step in
                Label(completionLabel(for: step), systemImage: step.ok ? "checkmark.circle.fill" : "exclamationmark.triangle.fill")
                    .font(.system(size: 13))
                    .foregroundStyle(step.ok ? JarvisTheme.cyan : JarvisTheme.error)
            }
            if !model.plan.installCodexHook {
                Label("No new Codex connection was installed. Existing connections were left unchanged.", systemImage: "checkmark.circle")
                    .font(.callout)
            }
            if model.canCopyInstructions, let instruction = model.result?.instruction {
                Text(model.plan.installCodexHook ? "Finish in Codex" : "Agent instructions")
                    .font(.headline)
                Text("Copy the instructions and add them to \(SetupAssistantModel.instructionDestination(for: instruction)). Keep any instructions already there. No agent instruction file was changed.")
                    .font(.system(size: 13))
                    .foregroundStyle(JarvisTheme.mutedText)
                    .fixedSize(horizontal: false, vertical: true)
                if model.plan.installCodexHook {
                    Text("Review and trust the hooks in Codex, then open a new chat to use the instructions.")
                        .font(.callout)
                }
                DisclosureGroup("Preview instructions") {
                    Text(instruction.text).textSelection(.enabled).font(.callout)
                }
            }
        }
    }

    private var footer: some View {
        HStack {
            if model.step == .applying {
                ProgressView()
                    .controlSize(.small)
                Text("Applying")
                    .font(.system(size: 12, weight: .medium))
                    .foregroundStyle(JarvisTheme.mutedText)
                Spacer()
            } else if model.step == .complete {
                Spacer()
                if model.canCopyInstructions {
                    Button {
                        model.copyInstructions()
                    } label: {
                        Label(model.copiedInstructions ? "Copied" : "Copy Instructions", systemImage: model.copiedInstructions ? "checkmark" : "doc.on.doc")
                    }
                }
                Button {
                    Task { await model.testVoice() }
                } label: {
                    Label("Test Voice", systemImage: "speaker.wave.2")
                }
                .disabled(model.isBusy)
                Button {
                    dismiss()
                } label: {
                    Label("Done", systemImage: "checkmark")
                }
                .buttonStyle(.borderedProminent)
                .tint(JarvisTheme.cyanDeep)
                .keyboardShortcut(.defaultAction)
            } else {
                Button {
                    model.back()
                } label: {
                    Label("Back", systemImage: "chevron.left")
                }
                .disabled(model.step == .welcome || !model.canClose || model.isBusy)
                .opacity(model.step == .welcome ? 0 : 1)
                .accessibilityHidden(model.step == .welcome)
                Spacer()
                Button {
                    if retryInspection {
                        Task { await model.load() }
                    } else if model.step == .welcome, model.offersQuickStart, let voice = model.quickSystemVoice {
                        model.reviewQuickStart(voice: voice)
                    } else if model.step == .language {
                        Task { await model.continueFromLanguage() }
                    } else if model.step == .review {
                        Task { await model.apply() }
                    } else {
                        model.next()
                    }
                } label: {
                    Label(primaryActionTitle, systemImage: primaryActionIcon)
                }
                .buttonStyle(.borderedProminent)
                .tint(JarvisTheme.cyanDeep)
                .disabled(!model.canContinue && !retryInspection)
                .keyboardShortcut(.defaultAction)
            }
        }
        .padding(.horizontal, 22)
        .padding(.vertical, 14)
        .background(JarvisTheme.panelTop)
    }

    private var primaryActionTitle: String {
        if retryInspection { return "Retry Check" }
        if model.step == .review { return model.errorMessage == nil ? "Apply Setup" : "Retry Setup" }
        if model.step == .welcome {
            return model.offersQuickStart && model.quickSystemVoice != nil ? "Review Mac Voice Setup" : "Review Settings"
        }
        return "Continue"
    }

    private var retryInspection: Bool {
        model.step == .welcome && model.inspection == nil && model.errorMessage != nil && !model.isBusy && !model.temporaryCopy
    }

    private var primaryActionIcon: String {
        model.step == .review ? "checkmark.circle.fill" : "arrow.right"
    }

    private func sectionTitle(_ title: String, detail: String) -> some View {
        VStack(alignment: .leading, spacing: 5) {
            Text(title)
                .font(.system(size: 20, weight: .semibold))
                .foregroundStyle(JarvisTheme.primaryText)
            Text(detail)
                .font(.system(size: 13))
                .foregroundStyle(JarvisTheme.mutedText)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    private func reviewValue(_ title: String, _ value: String) -> some View {
        HStack(alignment: .firstTextBaseline) {
            Text(title)
                .font(.system(size: 13, weight: .medium))
                .foregroundStyle(JarvisTheme.mutedText)
                .frame(width: 88, alignment: .leading)
            Text(value)
                .font(.system(size: 13, weight: .semibold))
                .foregroundStyle(JarvisTheme.primaryText)
        }
    }

    private func chooseProjectDirectory() {
        let panel = NSOpenPanel()
        panel.canChooseFiles = false
        panel.canChooseDirectories = true
        panel.allowsMultipleSelection = false
        panel.prompt = "Choose Folder"
        if panel.runModal() == .OK, let url = panel.url {
            model.selectProjectDirectory(url)
        }
    }

    private func speechLabel(_ mode: String) -> String {
        switch mode {
        case "commentary_and_final": return "Commentary and final responses"
        case "off": return "Off"
        default: return "Final responses"
        }
    }

    private func instructionTemplateLabel(_ target: String) -> String {
        switch target {
        case "agents": return "Generic AGENTS.md"
        case "claude": return "CLAUDE.md"
        case "gemini": return "GEMINI.md"
        default: return target.capitalized
        }
    }

    private func completionLabel(for step: SetupResultStep) -> String {
        if !step.ok, !step.detail.isEmpty {
            return step.detail
        }
        switch step.id {
        case "kokoro_preflight": return "Kokoro voice is ready"
        case "piper_preflight": return "Piper voice is ready"
        case "piper_install": return "Piper download installed"
        case "config_backup": return "Previous configuration backed up"
        case "config_write": return "Configuration saved"
        case "codex_hook": return "Codex hook installed"
        case "runtime": return model.result?.waitingForCodexSession == true ? "Listener will start with a new Codex session" : "Jarvis Line started"
        case "doctor": return model.result?.waitingForCodexSession == true ? "Voice ready; waiting for a Codex session" : "Health check passed"
        case "voice_test": return "Voice test completed"
        default:
            return step.id.replacingOccurrences(of: "_", with: " ").capitalized
        }
    }
}

struct VoiceInstallConsent: View {
    @ObservedObject var model: SetupAssistantModel

    var body: some View {
        VStack(alignment: .leading, spacing: 7) {
            if model.plan.tts == "piper" {
                Text("Install the English Piper voice").font(.headline)
                Text("Download about 64 MB from Hugging Face for the English Piper model and its configuration. The voice is an independent fan project.")
                Link("Voice model and terms (MIT)", destination: URL(string: "https://huggingface.co/vishalrao8/piper-jarvis-high")!)
            } else {
                Text("Install the English Kokoro voice").font(.headline)
                Text("Download about 354 MB of model and voice files from the kokoro-onnx release on GitHub.")
                Link("Voice model release", destination: URL(string: "https://github.com/thewh1teagle/kokoro-onnx/releases/tag/model-files-v1.0")!)
                Link("Model license (Apache 2.0)", destination: URL(string: "https://www.apache.org/licenses/LICENSE-2.0")!)
            }
            Text("The app verifies both files and speaks locally using its bundled runtime.")
            Toggle("I accept the model license and approve this download", isOn: $model.installAccepted)
                .toggleStyle(.checkbox)
        }
        .font(.callout)
        .fixedSize(horizontal: false, vertical: true)
    }
}
