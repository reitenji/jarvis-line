import SwiftUI

struct SettingsVoiceReview: View {
    let voice: String
    @ObservedObject var main: JarvisLineModel
    @StateObject private var model: SetupAssistantModel
    let dismiss: () -> Void

    init(voice: String, main: JarvisLineModel, dismiss: @escaping () -> Void) {
        self.voice = voice
        self.main = main
        self.dismiss = dismiss
        _model = StateObject(wrappedValue: SetupAssistantModel(runner: main.cli))
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("Use \(SettingsPresentation.ttsLabel(voice))").font(.title2.bold())
            if model.temporaryCopy {
                Text(SetupInstallLocation.moveMessage)
            } else if model.step == .applying {
                ProgressView("Applying voice settings…")
            } else if model.isBusy {
                ProgressView("Checking voice availability…")
            } else if model.step == .review {
                if model.selectedBackend?.requiresInstall == true {
                    VoiceInstallConsent(model: model)
                } else {
                    Label("Ready on this Mac. No download needed.", systemImage: "checkmark.circle")
                }
                Text("Spoken language: \(model.plan.language)").font(.callout)
                Toggle("Start or restart the voice service", isOn: $model.plan.startRuntime)
            }
            if let error = model.errorMessage {
                Label(error, systemImage: "exclamationmark.triangle").foregroundStyle(JarvisTheme.error)
                    .textSelection(.enabled)
            }
            if main.hasUnsavedChanges {
                Text("Apply or revert your Settings edits first.").font(.callout)
            }
            Divider()
            HStack {
                Spacer()
                Button("Cancel", role: .cancel, action: dismiss).keyboardShortcut(.cancelAction)
                    .disabled(model.step == .applying)
                if model.step != .review && model.errorMessage != nil && !model.temporaryCopy {
                    Button("Retry Check") { Task { await inspect() } }.disabled(model.isBusy)
                } else {
                    Button(model.errorMessage == nil ? "Apply Voice" : "Retry Voice Setup") {
                        Task {
                            await model.apply()
                            if model.step == .complete {
                                await main.setupCompleted()
                                dismiss()
                            }
                        }
                    }
                    .buttonStyle(.borderedProminent)
                    .tint(JarvisTheme.cyanDeep)
                    .disabled(model.step != .review || !model.canContinue || main.hasUnsavedChanges || main.isWorking)
                }
            }
        }
        .padding(24).frame(width: 450)
        .interactiveDismissDisabled(model.step == .applying)
        .task { await inspect() }
        .onDisappear {
            if model.result?.ok == false, model.result?.steps.contains(where: { $0.id == "config_write" && $0.ok }) == true {
                Task { await main.refresh() }
            }
        }
    }

    private func inspect() async {
        await model.reviewSettingsVoice(voice, speechEnabled: main.config.speechEnabled)
    }
}
