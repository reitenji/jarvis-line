import Foundation
import Testing
@testable import JarvisLine

struct NativeSettingsIntegrationTests {
    @Test(.enabled(if: ProcessInfo.processInfo.environment["JARVIS_TEST_NATIVE_CLI"] != nil))
    func settingsPatchUsesHelperPathsAndPreservesCustomVoice() async throws {
        let home = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: home) }
        let path = home.appendingPathComponent("Library/Application Support/Jarvis Line/config.json")
        try FileManager.default.createDirectory(at: path.deletingLastPathComponent(), withIntermediateDirectories: true)
        let command = ["custom-wrapper", "{text}"]
        try JSONSerialization.data(withJSONObject: ["tts": "command", "command": command, "user_marker": "keep"])
            .write(to: path)
        let runner = IsolatedHelper(home: home, cli: try #require(ProcessInfo.processInfo.environment["JARVIS_TEST_NATIVE_CLI"]))
        let contract = try JarvisConfigContract.fromJSON(await runner.run(["config", "contract"]))
        var store = JarvisConfigStore()
        #expect(contract.configPaths == [path.path, path.path])
        store.useResolvedPaths(contract.configPaths)
        let original = try store.load(defaults: contract.defaults)
        var draft = original
        draft.volume = 0.42
        try await store.save(draft, original: original, contract: contract, using: runner)
        let saved = try #require(JSONSerialization.jsonObject(with: Data(contentsOf: path)) as? [String: Any])
        #expect(saved["volume"] as? Double == 0.42)
        #expect(saved["tts"] as? String == "command")
        #expect(saved["command"] as? [String] == command)
        #expect(saved["user_marker"] as? String == "keep")
        #expect(try FileManager.default.attributesOfItem(atPath: path.path)[.posixPermissions] as? Int == 0o600)
        let english = try await inspectSetup(language: "English", using: runner)
        #expect(english.current.tts == "command")
        #expect(english.backendOptions.contains { $0.id == "piper" && $0.requiresInstall && $0.available })
        let turkish = try await inspectSetup(language: "Turkish", using: runner)
        #expect(turkish.backendOptions.contains { $0.id == "piper" && !$0.available })
    }
}

private struct IsolatedHelper: JarvisLineCommandRunning {
    let home: URL
    let cli: String
    func run(_ args: [String], stdin: Data?) async throws -> String {
        return try await JarvisLineCLI(executable: "/usr/bin/env").run([
            "-i", "HOME=\(home.path)", "CODEX_HOME=\(home.path)/.codex", "PATH=/usr/bin:/bin", cli
        ] + args, stdin: stdin)
    }
}
