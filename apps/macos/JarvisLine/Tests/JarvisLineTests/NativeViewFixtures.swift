import AppKit
import SwiftUI
import Testing
@testable import JarvisLine

@MainActor
struct NativeViewFixtures {
    @Test(.enabled(if: ProcessInfo.processInfo.environment["JARVIS_RENDER_DIR"] != nil))
    func renderNativeViews() async throws {
        let output = URL(fileURLWithPath: try #require(ProcessInfo.processInfo.environment["JARVIS_RENDER_DIR"]))
        _ = NSApplication.shared
        let runner = FixtureRunner()
        let assistant = SetupAssistantModel(runner: runner, temporaryCopy: false)
        assistant.preload(try SetupInspection.decode(FixtureRunner.inspection))
        let model = JarvisLineModel(cli: FixtureRunner(existingConfig: true), configStore: JarvisConfigStore(path: output.appendingPathComponent("missing.json")))
        model.config.tts = "system"
        model.status = .parse("watcher: stopped\naudio_worker: stopped\ntts: system\nspeak_mode: final_only")
        model.cliVersion = "jarvis-line dev"

        func capture(_ name: String, _ view: some View, _ width: CGFloat, _ height: CGFloat) async throws {
            let rect = CGRect(x: 0, y: 0, width: width, height: height)
            let host = NSHostingView(rootView: view.frame(width: width, height: height)
                .background(Color(nsColor: .windowBackgroundColor))
                .environment(\.controlActiveState, .active).environment(\.colorScheme, .dark))
            let window = NSWindow(contentRect: rect, styleMask: [.borderless], backing: .buffered, defer: false)
            window.appearance = NSAppearance(named: .darkAqua)
            window.contentView = host
            host.frame = rect
            host.layoutSubtreeIfNeeded()
            try await Task.sleep(for: .milliseconds(100))
            host.layoutSubtreeIfNeeded()
            window.displayIfNeeded()
            let bitmap = try #require(host.bitmapImageRepForCachingDisplay(in: rect))
            host.cacheDisplay(in: rect, to: bitmap)
            #expect(!window.isVisible)
            try #require(bitmap.representation(using: .png, properties: [:])).write(to: output.appendingPathComponent(name + ".png"))
        }

        try await capture("setup", SetupAssistantView(model: assistant) {}, 700, 560)
        assistant.step = .voice
        assistant.selectBackend("piper")
        try await capture("voice-choice", SetupAssistantView(model: assistant) {}, 640, 500)
        try await capture("settings", SettingsWindowView(model: model, destination: .voice), 760, 660)
        try await capture("panel", JarvisLinePanel(model: model), 420, 530)
        try await capture("settings-consent", SettingsVoiceReview(voice: "piper", main: model) {}, 450, 350)
        try await capture("uninstall", AppRemovalConfirmation(maintenance: VoiceMaintenance(cli: runner)) {}, 450, 300)
        assistant.step = .welcome
        assistant.reviewQuickStart(voice: "piper")
        assistant.installAccepted = true
        await assistant.apply()
        #expect(assistant.step == .review && assistant.errorMessage != nil)
        try await capture("retry", SetupAssistantView(model: assistant) {}, 640, 500)
    }
}

private struct FixtureRunner: JarvisLineCommandRunning {
    var existingConfig = false
    static let inspection = #"""
    {"version":1,"config_exists":false,"languages":["English","Turkish"],"current":{"tts":"system","language":"English"},"backend_options":[
    {"id":"system","label":"Mac voice","available":true,"ready":true,"recommended":true,"requires_install":false,"detail":"Uses a voice already on this Mac."},
    {"id":"piper","label":"Piper","available":true,"ready":false,"recommended":false,"requires_install":true,"detail":"English voice download available."},
    {"id":"kokoro","label":"Kokoro","available":true,"ready":false,"recommended":false,"requires_install":true,"detail":"Optional English voice."}]}
    """#
    func run(_ args: [String], stdin: Data?) async throws -> String {
        if args.contains("inspect") {
            return existingConfig ? Self.inspection.replacingOccurrences(of: #""config_exists":false"#, with: #""config_exists":true"#) : Self.inspection
        }
        if args.contains("apply") { return #"{"version":1,"ok":false,"error":"Piper installation failed"}"# }
        if args == ["voice", "list", "--json"] {
            return #"{"version":1,"models":[{"id":"kokoro","label":"Kokoro","path":"~/Library/Application Support/Jarvis Line/Voices/Kokoro","detail":"App-managed voice files.","installed":true,"removable":true}]}"#
        }
        if args == ["--version"] { return "jarvis-line dev" }
        if args == ["status"] { return "watcher: stopped\naudio_worker: stopped\ntts: system\nspeak_mode: final_only" }
        if args == ["doctor"] { return "" }
        throw CLIError("No live commands in native fixtures")
    }
}
