import AppKit
import Security

struct ManagedVoice: Decodable, Identifiable {
    let id, label, path, detail: String
    let installed, removable: Bool
}

private struct VoiceInventory: Decodable {
    let version: Int
    let models: [ManagedVoice]
}

private struct MaintenanceReceipt: Decodable {
    let version: Int
    let ok: Bool
    let detail: String
}

// Only the running, signed bundle is a Trash target. Neither JSON nor the user supplies a path.
struct AppRemovalActions {
    let bundle: URL
    let verify: (URL) async throws -> Void
    let trash: (URL) throws -> Void
    let reveal: (URL) -> Void
    let quit: () -> Void

    static var installed: Self {
        Self(bundle: Bundle.main.bundleURL, verify: { url in
            try await Task.detached { try verifyRunningBundle(url) }.value
        }, trash: {
            try FileManager.default.trashItem(at: $0, resultingItemURL: nil)
        }, reveal: { NSWorkspace.shared.activateFileViewerSelecting([$0]) },
             quit: { NSApp.terminate(nil) })
    }

    static func isStandardBundle(_ url: URL, home: URL) -> Bool {
        let paths = [URL(fileURLWithPath: "/Applications"), home.appendingPathComponent("Applications")]
        return url.isFileURL && url.path == url.resolvingSymlinksInPath().standardizedFileURL.path &&
            paths.contains { $0.appendingPathComponent("Jarvis Line.app").path == url.path }
    }

    private static func verifyRunningBundle(_ url: URL) throws {
        let denied = CLIError("Uninstall is available only from the signed Jarvis Line.app running in Applications or ~/Applications.")
        let flags = SecCSFlags(rawValue: 0)
        var disk: SecStaticCode?
        var running: SecCode?
        var requirement: SecRequirement?
        var diskInfo: CFDictionary?
        let infoFlags = SecCSFlags(rawValue: kSecCSSigningInformation)
        guard !SetupInstallLocation.isTemporary,
              isStandardBundle(url, home: FileManager.default.homeDirectoryForCurrentUser),
              Bundle.main.bundleIdentifier == "dev.jarvisline.manager",
              Bundle.main.executableURL?.path == url.appendingPathComponent("Contents/MacOS/JarvisLine").path,
              SecRequirementCreateWithString("identifier \"dev.jarvisline.manager\"" as CFString, flags, &requirement) == errSecSuccess,
              SecStaticCodeCreateWithPath(url as CFURL, flags, &disk) == errSecSuccess, let disk,
              SecCodeCopySelf(flags, &running) == errSecSuccess, let running,
              SecStaticCodeCheckValidity(disk, SecCSFlags(rawValue: kSecCSCheckNestedCode), requirement) == errSecSuccess,
              SecCodeCopySigningInformation(disk, infoFlags, &diskInfo) == errSecSuccess,
              let hash = (diskInfo as NSDictionary?)?[kSecCodeInfoUnique] as? Data, !hash.isEmpty else { throw denied }
        let cdhash = hash.map { String(format: "%02x", $0) }.joined()
        var sameBuild: SecRequirement?
        guard SecRequirementCreateWithString("cdhash H\"\(cdhash)\"" as CFString, flags, &sameBuild) == errSecSuccess,
              SecCodeCheckValidity(running, flags, sameBuild) == errSecSuccess else { throw denied }
    }
}

@MainActor
final class VoiceMaintenance: ObservableObject {
    @Published private(set) var voices: [ManagedVoice]?
    @Published private(set) var inventoryError: String?
    @Published private(set) var busy = false
    @Published private(set) var notice: String?
    @Published private(set) var canReveal = false
    private let cli: any JarvisLineCommandRunning
    private let app: AppRemovalActions

    init(cli: any JarvisLineCommandRunning, app: AppRemovalActions = .installed) {
        self.cli = cli
        self.app = app
    }

    func reload() async {
        do {
            let output = try await cli.run(["voice", "list", "--json"])
            let inventory = try JSONDecoder().decode(VoiceInventory.self, from: Data(output.utf8))
            guard inventory.version == 1 else { throw SetupContractError.unsupportedVersion(inventory.version) }
            voices = inventory.models.filter { ["piper", "kokoro"].contains($0.id) && $0.installed }
            inventoryError = nil
        } catch {
            voices = nil
            inventoryError = "Couldn't check downloaded voices. \(error.localizedDescription)"
        }
    }

    func removeConfirmed(_ id: String) async {
        guard !busy, voices?.contains(where: { $0.id == id && $0.removable }) == true else { return }
        busy = true
        defer { busy = false }
        do { notice = try await receipt(["voice", "uninstall", id, "--yes", "--json"]) }
        catch { notice = error.localizedDescription }
        await reload()
    }

    func uninstallConfirmed(removeVoices: Bool) async {
        guard !busy else { return }
        busy = true
        defer { busy = false }
        canReveal = false
        var prepared: String?
        do {
            try await app.verify(app.bundle)
            prepared = try await receipt(["voice", "uninstall-app", "--yes", "--json"] + (removeVoices ? [] : ["--keep-voices"]))
            try await app.verify(app.bundle)
            try app.trash(app.bundle)
            notice = "Jarvis Line moved to Trash."
            app.quit()
        } catch {
            notice = [prepared, "App not moved to Trash: \(error.localizedDescription)"].compactMap { $0 }.joined(separator: "\n")
            canReveal = true
        }
    }

    func reveal() { if canReveal { app.reveal(app.bundle) } }

    private func receipt(_ args: [String]) async throws -> String {
        let output: String
        do { output = try await cli.run(args) }
        catch let error as CLIError {
            guard let refusal = try? JSONDecoder().decode(MaintenanceReceipt.self, from: Data(error.stdout.utf8)),
                  refusal.version == 1, !refusal.ok else { throw error }
            throw CLIError(refusal.detail)
        }
        let result = try JSONDecoder().decode(MaintenanceReceipt.self, from: Data(output.utf8))
        guard result.version == 1 else { throw SetupContractError.unsupportedVersion(result.version) }
        guard result.ok else { throw CLIError(result.detail) }
        return result.detail
    }
}
