import SwiftUI

/// Settings › Speech › Speech to text on TinyASR: the language row with its
/// download state, and who listens.
struct SpeechToTextChoices: View {
    @ObservedObject private var settings = SettingsStore.shared
    @ObservedObject private var packs = SpeechPacks.shared

    var body: some View {
        let language = RecognitionLanguage.current
        VStack(alignment: .leading, spacing: 0) {
            SettingsDescription(text: "Turns what you say into text on this iPhone. Works offline after one download.")
            NavigationLink {
                SpeechLanguagePage()
            } label: {
                HStack(spacing: 12) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Speech language")
                            .font(.system(size: 15, weight: .medium))
                            .foregroundColor(Color("TextPrimary"))
                        Text(speechPackLine(language, packs.state(language)))
                            .font(.system(size: 13))
                            .foregroundColor(Color("TextSecondary"))
                            .monospacedDigit()
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    Spacer(minLength: 8)
                    Text(settings.speechLanguage?.label ?? SpeechLanguage.matching(language.tag)?.label ?? language.name)
                        .font(.system(size: 15))
                        .foregroundColor(Color("TextSecondary"))
                        .multilineTextAlignment(.trailing)
                }
                .padding(14)
                .overlay(
                    RoundedRectangle(cornerRadius: 12, style: .continuous)
                        .stroke(Color("BorderSubtle"), lineWidth: 1)
                )
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .padding(.bottom, 12)

            VStack(spacing: 8) {
                SettingsRadioCard(title: "Automatic (recommended)",
                                  detail: "Allternit listens. Apple's recognizer fills in while your language downloads.",
                                  isSelected: settings.listening == .automatic,
                                  action: { settings.listening = .automatic })
                SettingsRadioCard(title: "Allternit on-device",
                                  detail: "Only ever uses Allternit's recognizer. Waits for the download.",
                                  isSelected: settings.listening == .allternit,
                                  action: { settings.listening = .allternit })
            }
        }
    }
}

/// Picking a language downloads it.
struct SpeechLanguagePage: View {
    @ObservedObject private var settings = SettingsStore.shared
    @ObservedObject private var packs = SpeechPacks.shared

    var body: some View {
        let current = settings.speechLanguage ?? SpeechLanguage.matching(RecognitionLanguage.current.tag)
        PhoneSettingsPage(title: "Speech language") {
            LazyVStack(spacing: 0) {
                ForEach(SpeechLanguage.allCases, id: \.self) { choice in
                    if choice != SpeechLanguage.allCases.first { Divider().overlay(Color("BorderSubtle")) }
                    row(choice, isCurrent: choice == current)
                }
            }
        }
    }

    private func row(_ choice: SpeechLanguage, isCurrent: Bool) -> some View {
        let language = RecognitionLanguage(choice.rawValue, picked: true)
        let state = packs.state(language)
        return HStack(spacing: 12) {
            Button {
                Haptics.light()
                packs.pick(choice)
            } label: {
                HStack(spacing: 12) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(choice.label)
                            .font(.system(size: 15))
                            .foregroundColor(Color("TextPrimary"))
                        if isCurrent || state != .ready {
                            Text(!isCurrent ? "Download when picked"
                                 : state == .missing ? "Tap to download" : speechPackLine(language, state))
                                .font(.system(size: 13))
                                .foregroundColor(Color("TextSecondary"))
                                .monospacedDigit()
                                .fixedSize(horizontal: false, vertical: true)
                        }
                    }
                    Spacer(minLength: 8)
                    if isCurrent {
                        Image(systemName: "checkmark")
                            .font(.system(size: 15, weight: .medium))
                            .foregroundColor(Color("TextPrimary"))
                            .accessibilityHidden(true)
                    }
                }
                .frame(maxWidth: .infinity, minHeight: 54, alignment: .leading)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityAddTraits(isCurrent ? .isSelected : [])
            if state == .ready, let packId = language.packId { removeButton(packId) }
        }
    }

    /// The same hold-to-confirm as the Kokoro voice. Languages that share a
    /// download go together, so each of them shows it and it names them all.
    private func removeButton(_ packId: String) -> some View {
        let size = packs.bytesFreed(packId).formatted(.byteCount(style: .file))
        let names = SpeechPacks.languageNames(packId)
        let shared = SpeechCatalog.TinyAsr.languagePack.values.filter { $0 == packId }.count > 1
        let question = shared
            ? "Remove \(names). They share one download. Frees \(size)."
            : "Remove \(names). Frees \(size)."
        return Button("Remove") {
            NativeDeleteCenter.shared.confirm(label: AnyView(Text(question).multilineTextAlignment(.center))) {
                Task { await packs.remove(packId) }
            }
        }
        .buttonStyle(SettingsQuietButtonStyle())
        .accessibilityLabel(question)
    }
}

private func speechPackLine(_ language: RecognitionLanguage, _ state: SpeechPackState) -> String {
    guard language.packId != nil else { return "Doesn't work on this iPhone yet" }
    switch state {
    case .ready: return "On this iPhone"
    case .downloading(let progress): return "Downloading \(Int(progress * 100))%"
    case .waitingForWifi: return "Waiting for Wi-Fi"
    case .missing: return "Not on this iPhone"
    case .failed: return "The download didn't finish. Tap the language to try again."
    }
}
