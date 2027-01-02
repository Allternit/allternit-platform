import AVFoundation
import SwiftUI
import UIKit

// The settings pages the phone list pushes, each laid out like the web panel
// in SettingsView's phone layout (allternit-ai src/views/settings/*): a
// section heading, a muted sentence, then rows or cards in a 16pt gutter.

// MARK: - Profile

/// The Settings → Profile fields on the agent-preferences row
/// (`GET/PUT /api/v1/agent-preferences`, agent-preferences-api.ts
/// `UserProfileFields`). The PUT takes a partial body, so saving the
/// profile leaves response style and instructions alone.
struct ProfileFields: Codable, Equatable, Sendable {
    var fullName: String = ""
    var preferredName: String = ""
    var occupation: String = ""
    var personalPreferences: String = ""

    enum CodingKeys: String, CodingKey {
        case fullName = "full_name"
        case preferredName = "preferred_name"
        case occupation
        case personalPreferences = "personal_preferences"
    }

    init() {}

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        fullName = (try? c.decodeIfPresent(String.self, forKey: .fullName)) ?? ""
        preferredName = (try? c.decodeIfPresent(String.self, forKey: .preferredName)) ?? ""
        occupation = (try? c.decodeIfPresent(String.self, forKey: .occupation)) ?? ""
        personalPreferences = (try? c.decodeIfPresent(String.self, forKey: .personalPreferences)) ?? ""
    }
}

/// Settings → Profile (ProfilePanel.tsx): who you are, for every agent and
/// model, then the plan card.
struct ProfileSettingsPage: View {
    @EnvironmentObject private var authManager: AuthManager
    /// Closes the whole Settings sheet (after the account is deleted).
    var onClose: () -> Void = {}
    @State private var isDeletePresented = false
    @State private var creditsRequest: CloudCreditsRequest?
    @ObservedObject private var plan = AccountPlanStore.shared
    @ObservedObject private var usageStore = UsageStore.shared

    @State private var saved = ProfileFields()
    @State private var draft = ProfileFields()
    @State private var loading = true
    @State private var saving = false
    @State private var justSaved = false
    @State private var error: String? = nil

    /// ProfilePanel.tsx OCCUPATIONS.
    private static let occupations = [
        "Founder or operator", "Software engineering", "Design", "Product management", "Research",
        "Marketing or sales", "Writing or content", "Data or analytics", "Student", "Other",
    ]

    var body: some View {
        PhoneSettingsPage(title: "Profile") {
            SettingsSectionHeading(text: "Profile")
            HStack(spacing: 16) {
                AccountAvatar(size: 56)
                VStack(alignment: .leading, spacing: 2) {
                    Text(displayName)
                        .font(.system(size: 15, weight: .semibold))
                        .foregroundColor(Color("TextPrimary"))
                        .lineLimit(1)
                    if let email = authManager.accountEmail {
                        Text(email)
                            .font(.system(size: 13))
                            .foregroundColor(Color("TextSecondary"))
                            .lineLimit(1)
                    }
                }
            }
            .padding(.bottom, 8)

            if let error { SettingsErrorBanner(message: error) }

            field("Full name") {
                TextField("", text: $draft.fullName)
                    .textContentType(.name)
                    .modifier(SettingsInputStyle())
            }
            field("What should Allternit call you?") {
                TextField(draft.fullName.split(separator: " ").first.map(String.init) ?? "", text: $draft.preferredName)
                    .textContentType(.nickname)
                    .modifier(SettingsInputStyle())
            }
            field("What best describes your work?") {
                Menu {
                    Picker("What best describes your work?", selection: $draft.occupation) {
                        Text("Choose one").tag("")
                        ForEach(Self.occupations, id: \.self) { Text($0).tag($0) }
                    }
                } label: {
                    HStack {
                        Text(draft.occupation.isEmpty ? "Choose one" : draft.occupation)
                            .foregroundColor(Color("TextPrimary"))
                        Spacer()
                        Image(systemName: "chevron.down")
                            .font(.system(size: 13))
                            .foregroundColor(Color("TextSecondary"))
                    }
                    .modifier(SettingsInputStyle())
                }
            }
            field("Personal preferences",
                  detail: "Every agent and bot reads this, on every model and subscription. How you like answers, what to check first, what never to do.") {
                ZStack(alignment: .topLeading) {
                    if draft.personalPreferences.isEmpty {
                        Text("e.g. Plain, direct answers. Ask before anything that sends money or messages a client.")
                            .font(.system(size: 16))
                            .foregroundColor(Color("TextTertiary"))
                            .padding(.horizontal, 13)
                            .padding(.vertical, 12)
                            .allowsHitTesting(false)
                    }
                    TextEditor(text: $draft.personalPreferences)
                        .font(.system(size: 16))
                        .scrollContentBackground(.hidden)
                        .padding(.horizontal, 8)
                        .padding(.vertical, 4)
                }
                .frame(minHeight: 120)
                .overlay(
                    RoundedRectangle(cornerRadius: 8, style: .continuous)
                        .stroke(Color("BorderStrong"), lineWidth: 1)
                )
            }

            HStack(spacing: 10) {
                Spacer()
                if justSaved && !dirty {
                    Label("Saved", systemImage: "checkmark")
                        .font(.system(size: 13))
                        .foregroundColor(Color("TextSecondary"))
                }
                Button(action: { Task { await save() } }) {
                    if saving {
                        ProgressView().tint(Color("OnAccent"))
                    } else {
                        Text("Save profile")
                    }
                }
                .buttonStyle(SettingsPrimaryButtonStyle())
                .disabled(loading || saving || !dirty)
            }
            .padding(.top, 4)

            SettingsSectionHeading(text: "Your plan")
                .padding(.top, 16)
            FlipPlanCardView(
                member: memberCardName,
                width: 320,
                canBuy: authManager.isSignedIn && StorefrontGate.shared.allowsPurchaseLinks
            ) { focus in
                creditsRequest = CloudCreditsRequest(reason: nil, focus: focus)
            }
            .frame(maxWidth: .infinity)
            .padding(.vertical, 6)
            SettingsCardBox {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Allternit Cloud")
                        .font(.system(size: 15, weight: .semibold))
                        .foregroundColor(Color("TextPrimary"))
                    Text(planDetail)
                        .font(.system(size: 13))
                        .foregroundColor(Color("TextSecondary"))
                }
                HStack(spacing: 8) {
                    NavigationLink("Usage", value: SettingsPageID.usage)
                        .buttonStyle(SettingsQuietButtonStyle())
                    NavigationLink("See plans", value: SettingsPageID.billing)
                        .buttonStyle(SettingsQuietButtonStyle())
                }
            }

            // App Store 5.1.1(v): two taps from the Settings root (Profile > Delete account).
            if authManager.isSignedIn {
                Button(action: { isDeletePresented = true }) {
                    Label("Delete account", systemImage: "person.crop.circle.badge.xmark")
                        .font(.system(size: 15))
                        .foregroundColor(Theme.statusError)
                }
                .padding(.top, 28)
                .accessibilityLabel("Delete account")
                .accessibilityIdentifier("delete-account-row")
            }
        }
        .navigationDestination(isPresented: $isDeletePresented) {
            DeleteAccountView(onDeleted: onClose)
        }
        .sheet(item: $creditsRequest, onDismiss: {
            UsageStore.shared.fetchUsageIfNeeded(force: true)
            AccountPlanStore.shared.load(force: true)
        }) { request in
            CloudCreditsSheet(request: request)
        }
        .task { await load() }
    }

    private var dirty: Bool { draft != saved }

    private var displayName: String {
        let name = [draft.preferredName, draft.fullName, authManager.fullName ?? ""].first { !$0.isEmpty }
        return name ?? "You"
    }

    private var memberCardName: String {
        let first = AuthManager.shared.currentSession?.user?.firstName?.trimmingCharacters(in: .whitespaces) ?? ""
        return first.isEmpty ? "Member" : first
    }

    private var planDetail: String {
        guard authManager.isSignedIn else { return "Not active on this device. Sign in to use Allternit Cloud." }
        var parts: [String] = []
        if let name = plan.planName { parts.append(name) }
        if let percent = usageStore.percentUsed {
            parts.append("\(max(0, 100 - Int(percent.rounded())))% left · \(usageStore.periodLabel.lowercased())")
        }
        return parts.isEmpty ? "Free" : parts.joined(separator: " · ")
    }

    private func field<Content: View>(_ label: String, detail: String? = nil, @ViewBuilder content: () -> Content) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(label)
                .font(.system(size: 14, weight: .medium))
                .foregroundColor(Color("TextPrimary"))
            if let detail {
                Text(detail)
                    .font(.system(size: 13))
                    .foregroundColor(Color("TextSecondary"))
                    .fixedSize(horizontal: false, vertical: true)
            }
            content()
        }
        .padding(.vertical, 8)
    }

    private func friendly(_ error: Error, _ fallback: String) -> String {
        let message = error.localizedDescription
        if message.range(of: "unauthori[sz]ed|401|authorization token", options: [.regularExpression, .caseInsensitive]) != nil {
            return "Sign in to Allternit to save your profile."
        }
        return message.isEmpty ? fallback : FriendlyErrorMessage.from(message)
    }

    @MainActor
    private func load() async {
        defer { loading = false }
        do {
            let fields: ProfileFields = try await APIClient.shared.get(path: "agent-preferences")
            saved = fields
            var initial = fields
            // First visit: start from the account's name rather than a blank field.
            if initial.fullName.isEmpty { initial.fullName = authManager.fullName ?? "" }
            draft = initial
        } catch {
            self.error = friendly(error, "Couldn’t load your profile.")
            if draft.fullName.isEmpty { draft.fullName = authManager.fullName ?? "" }
        }
    }

    @MainActor
    private func save() async {
        saving = true
        error = nil
        defer { saving = false }
        do {
            try await APIClient.shared.put(path: "agent-preferences", body: draft)
            saved = draft
            justSaved = true
        } catch {
            self.error = friendly(error, "Couldn’t save your profile.")
        }
    }
}

/// `SETTINGS_INPUT_CLASS`: 44pt bordered field, 16pt text.
private struct SettingsInputStyle: ViewModifier {
    func body(content: Content) -> some View {
        content
            .font(.system(size: 16))
            .foregroundColor(Color("TextPrimary"))
            .padding(.horizontal, 13)
            .frame(minHeight: 44)
            .frame(maxWidth: .infinity, alignment: .leading)
            .overlay(
                RoundedRectangle(cornerRadius: 8, style: .continuous)
                    .stroke(Color("BorderStrong"), lineWidth: 1)
            )
    }
}

// MARK: - Response style

/// Settings → Response style (ResponseStylePanel.tsx): the style for every
/// agent chat and the custom instructions, saved to the account
/// (PreferencesStore → `PUT /api/v1/agent-preferences`).
struct ResponseStyleSettingsPage: View {
    @ObservedObject private var preferences = PreferencesStore.shared
    @State private var instructions = ""
    @State private var didSeed = false
    /// `ready_scan_enabled` on the computer's runtime; nil = the runtime has no such setting (row hidden).
    @State private var prepareThings: Bool?

    private static func detail(_ style: ResponseStyle) -> String {
        switch style {
        case .concise: return "The answer in one line, then up to 3 bullets."
        case .balanced: return "The answer in one line, then short sections."
        case .detailed: return "The full layout, with reasoning, examples and edge cases."
        case .custom: return "Your instructions below set the length. The layout stays the same."
        case .learning: return "Guides you with questions instead of giving the answer right away."
        }
    }

    var body: some View {
        PhoneSettingsPage(title: "Response style") {
            SettingsSectionHeading(text: "Response style")
            SettingsDescription(text: "Controls how agents respond across every chat. Saved to your account and synced into each agent's workspace automatically.")
            if let error = preferences.saveError {
                SettingsErrorBanner(message: FriendlyErrorMessage.from(error))
            }

            SettingsCardBox {
                Text("Style")
                    .font(.system(size: 15, weight: .semibold))
                    .foregroundColor(Color("TextPrimary"))
                Text("Pick how much detail agents put into their replies. Every agent lays answers out the same way: the answer first in one line, then a fixed layout for the kind of question (comparison, plan, how-to, troubleshooting, research, status), with sources as links.")
                    .font(.system(size: 13))
                    .foregroundColor(Color("TextSecondary"))
                    .fixedSize(horizontal: false, vertical: true)
                VStack(spacing: 8) {
                    ForEach(ResponseStyle.allCases, id: \.self) { style in
                        SettingsRadioCard(
                            title: style.label,
                            detail: Self.detail(style),
                            isSelected: preferences.responseStyle == style,
                            action: { preferences.save(style: style, instructions: preferences.customInstructions) }
                        )
                    }
                }
                .accessibilityElement(children: .contain)
                .accessibilityLabel("Style")
            }

            StylePreviewCard(
                style: preferences.responseStyle,
                savedStyle: preferences.responseStyle,
                instructions: instructions,
                savedInstructions: preferences.customInstructions
            )

            SettingsCardBox {
                Text("Custom instructions")
                    .font(.system(size: 15, weight: .semibold))
                    .foregroundColor(Color("TextPrimary"))
                Text("Extra guidance appended to the response style. Applied to every agent chat.")
                    .font(.system(size: 13))
                    .foregroundColor(Color("TextSecondary"))
                TextEditor(text: $instructions)
                    .font(.system(size: 16))
                    .scrollContentBackground(.hidden)
                    .padding(6)
                    .frame(minHeight: 140)
                    .overlay(
                        RoundedRectangle(cornerRadius: 8, style: .continuous)
                            .stroke(Color("BorderStrong"), lineWidth: 1)
                    )
                    .accessibilityLabel("Instructions")
                HStack {
                    Text("\(instructions.count) characters · applied to every agent chat")
                        .font(.system(size: 12))
                        .foregroundColor(Color("TextSecondary"))
                    Spacer()
                    Button("Save instructions") {
                        preferences.save(style: preferences.responseStyle,
                                         instructions: instructions.trimmingCharacters(in: .whitespacesAndNewlines))
                    }
                    .buttonStyle(SettingsPrimaryButtonStyle())
                    .disabled(preferences.isSaving || instructions == preferences.customInstructions)
                }
            }

            if let enabled = prepareThings {
                SettingsSwitchRow(
                    title: "Prepare things for me",
                    detail: "Your assistant looks ahead (read-only) and drafts replies and tasks. They show in a new chat as \"Ready for you\" and wait for your approval.",
                    isOn: Binding(get: { enabled }, set: { setPrepareThings($0) })
                )
            }
        }
        .task {
            preferences.fetchIfNeeded()
            prepareThings = (try? await InboxClient.shared.readyScanEnabled()) ?? nil
        }
        .onAppear { seed() }
        .onChange(of: preferences.isLoaded) { _, _ in seed() }
    }

    private func setPrepareThings(_ on: Bool) {
        let before = prepareThings
        prepareThings = on
        Task {
            do { try await InboxClient.shared.setReadyScanEnabled(on) } catch { prepareThings = before }
        }
    }

    private func seed() {
        guard !didSeed, preferences.isLoaded else { return }
        didSeed = true
        instructions = preferences.customInstructions
    }
}

// MARK: - General

/// Settings → General (SettingsView.tsx renderAppearancePanel, phone):
/// Appearance (Theme, Response font, Reduce motion) and Composer.
struct GeneralSettingsPage: View {
    @ObservedObject private var appearance = AppearanceStore.shared
    @ObservedObject private var settings = SettingsStore.shared
    @EnvironmentObject private var modeStore: AppModeStore
    @State private var showsCustomize = false

    var body: some View {
        PhoneSettingsPage(title: "General") {
            SettingsSectionHeading(text: "Appearance")
            SettingsLabeledRow(title: "Theme", detail: "Light, dark, or match your system") {
                ThemeSegment()
            }
            // Response font (E5): Sans or Serif, Serif by default. A saved
            // System pick shows as Sans.
            SettingsLabeledRow(title: "Response font", detail: "Font for answers in the transcript") {
                Menu {
                    Picker("Response font", selection: Binding(
                        get: { appearance.chatFont.choice },
                        set: { appearance.chatFont = $0 }
                    )) {
                        ForEach(AppearanceStore.ChatFont.choices) { Text($0.label).tag($0) }
                    }
                } label: {
                    HStack(spacing: 6) {
                        Text(appearance.chatFont.label)
                            .foregroundColor(Color("TextPrimary"))
                        Image(systemName: "chevron.down")
                            .font(.system(size: 12))
                            .foregroundColor(Color("TextSecondary"))
                    }
                    .font(.system(size: 15))
                    .padding(.horizontal, 12)
                    .padding(.vertical, 7)
                    .overlay(
                        RoundedRectangle(cornerRadius: 8, style: .continuous)
                            .stroke(Color("BorderStrong"), lineWidth: 1)
                    )
                }
                .accessibilityLabel("Response font")
            }
            SettingsSwitchRow(title: "Reduce motion",
                              detail: "Turn off animation in streaming responses and other interface elements",
                              isOn: $appearance.reduceMotion)

            // The Customize sheet: Look, Sidebar, and the page behind Settings.
            SettingsLabeledRow(title: "Customize", detail: "Wallpaper, sidebar and the open page") {
                Button("Open") { showsCustomize = true }
                    .font(.system(size: 15))
                    .foregroundColor(Color("TextPrimary"))
                    .accessibilityLabel("Open Customize")
            }

            SettingsSectionHeading(text: "Composer")
                .padding(.top, 16)
            SettingsSwitchRow(title: "Auto-save chat drafts",
                              detail: "Automatically save your work",
                              isOn: $settings.autoSave)
        }
        .sheet(isPresented: $showsCustomize) { CustomizePanel(target: .front(modeStore.shellMode)) }
    }
}

/// The web's three-icon theme switch: System · Light · Dark.
private struct ThemeSegment: View {
    @ObservedObject private var store = AppearanceStore.shared

    private let options: [(AppearanceStore.Mode, String)] = [
        (.system, "desktopcomputer"), (.light, "sun.max"), (.dark, "moon"),
    ]

    var body: some View {
        HStack(spacing: 2) {
            ForEach(options, id: \.0) { option in
                let mode = option.0
                Button(action: { store.theme = mode }) {
                    Image(systemName: option.1)
                        .font(.system(size: 14))
                        .foregroundColor(store.theme == mode ? Color("TextPrimary") : Color("TextSecondary"))
                        .frame(width: 28, height: 28)
                        .background(store.theme == mode ? Color("BgPanel") : Color.clear)
                        .clipShape(RoundedRectangle(cornerRadius: 6, style: .continuous))
                        .shadow(color: .black.opacity(store.theme == mode ? 0.08 : 0), radius: 1, y: 1)
                }
                .buttonStyle(.plain)
                .accessibilityLabel(mode.label)
                .accessibilityAddTraits(store.theme == mode ? [.isSelected, .isButton] : .isButton)
            }
        }
        .padding(3)
        .background(Color("FillNeutral"))
        .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
    }
}

// MARK: - Voice

/// Settings → Voice (the web's VoiceSettings panel): where voice runs, and
/// the user's own OpenAI / ElevenLabs keys. Allternit hosts no voice.
struct VoiceSettingsPage: View {
    @ObservedObject private var settings = SettingsStore.shared
    @ObservedObject private var keySync = VoiceKeySync.shared

    private var privacyText: String {
        let base = "Privacy: with voice on this phone, your audio is processed here and isn't sent to Allternit. With your own OpenAI, your audio and the bot's replies go from this phone to OpenAI; with your own ElevenLabs, the bot's replies go to ElevenLabs. Allternit never receives your audio or your key. Either way, what you say becomes a normal message in the thread."
        guard keySync.isEnabled else { return base }
        return base.replacingOccurrences(of: "Allternit never receives your audio or your key.", with: "Allternit never receives your audio.")
            + " Your keys are also saved, encrypted, in your Allternit account so your other devices can use them. Turn this off to delete them from your account."
    }

    private static func routeTitle(_ route: VoiceRoutePreference) -> String {
        switch route {
        case .automatic: return "Automatic (recommended)"
        case .device: return "This device"
        case .openaiSTT: return "OpenAI listening only"
        case .openaiEleven: return "OpenAI listening and ElevenLabs replies"
        case .openaiTTS: return "OpenAI replies only"
        case .openai: return "Your own OpenAI"
        case .elevenlabs: return "Your own ElevenLabs"
        }
    }

    private static func routeDetail(_ route: VoiceRoutePreference) -> String {
        switch route {
        case .automatic: return "Voice runs on this phone. The voice model downloads once; until it's ready, the iPhone's built-in voice is used. Free, and your audio stays on this phone."
        case .device: return "The same, chosen on purpose: your audio stays on this phone."
        case .openaiSTT: return "OpenAI bills you for transcription. This phone reads replies."
        case .openaiEleven: return "OpenAI receives audio and ElevenLabs receives reply text. Both bill you directly."
        case .openaiTTS: return "This phone listens. OpenAI receives reply text and bills you for speech."
        case .openai: return "OpenAI Realtime listens and OpenAI speech reads replies, with your API key. OpenAI bills you directly."
        case .elevenlabs: return "An ElevenLabs voice reads replies, with your API key; listening stays on this phone. ElevenLabs bills you directly."
        }
    }

    var body: some View {
        PhoneSettingsPage(title: SpeechCatalog.name) {
            SettingsSectionHeading(text: "Where voice runs")
            SettingsDescription(text: "Saving a key leaves your current choice unchanged. Select a provider to use it. Push-to-talk uses phone speech.")
            VStack(spacing: 8) {
                ForEach(VoiceRoutePreference.allCases, id: \.self) { route in
                    SettingsRadioCard(title: Self.routeTitle(route), detail: Self.routeDetail(route),
                                      isSelected: settings.voiceRoute == route,
                                      action: { settings.voiceRoute = route })
                }
            }

            SettingsSectionHeading(text: "Your own provider")
                .padding(.top, 16)
            VoiceOwnProviderSection()

            SettingsSectionHeading(text: "Speech to text")
                .padding(.top, 16)
            if LightListening.usesTinyAsr {
                SpeechToTextChoices()
            } else {
                SettingsDescription(text: "How speech becomes text when voice runs on this device. Both stay on this device.")
                VStack(spacing: 8) {
                    SettingsRadioCard(title: "Automatic (recommended)",
                                      detail: "Uses Apple's on-device speech recognition when this iPhone has it, otherwise Allternit's.",
                                      isSelected: settings.listening == .automatic,
                                      action: { settings.listening = .automatic })
                    SettingsRadioCard(title: "Allternit on-device",
                                      detail: "Always uses Allternit's own recognizer (Moonshine, English).",
                                      isSelected: settings.listening == .allternit,
                                      action: { settings.listening = .allternit })
                }
            }

            ReplyVoiceSection()
                .padding(.top, 16)

            LiveModeLookSection(inset: 0)
                .padding(.top, 16)

            Text(privacyText)
                .font(.system(size: 13))
                .foregroundColor(Color("TextSecondary"))
                .fixedSize(horizontal: false, vertical: true)
                .padding(.top, 16)
        }
        // Account sync (no-op while off): newer copy wins on open and foreground.
        .task { await keySync.sync() }
        .onReceive(NotificationCenter.default.publisher(for: UIApplication.willEnterForegroundNotification)) { _ in
            Task { await keySync.sync() }
        }
    }
}

// MARK: - Voice › Your own provider

/// One row per vendor: Connect opens the vendor's key page in a Safari
/// sheet; when it closes, a card offers Paste (no paste prompt) or typing.
/// The key is checked with the vendor, saved in the Keychain, and Where
/// voice runs stays unchanged. Plus the QR handoff from a computer, the
/// ElevenLabs voice picker, and "Save to my Allternit account".
private struct VoiceOwnProviderSection: View {
    @ObservedObject private var keySync = VoiceKeySync.shared
    @ObservedObject private var auth = AuthManager.shared
    @State private var isScanning = false

    var body: some View {
        let _ = keySync.revision
        VStack(alignment: .leading, spacing: 12) {
            SettingsDescription(text: keySync.isEnabled
                ? "Optional. For a different voice, connect your own account. Your key is kept on this phone, in the Keychain, and in your Allternit account, encrypted. Voice calls go straight to that company. You pay them directly."
                : "Optional. For a different voice, connect your own account. Your key is kept only on this phone, in the Keychain, and goes straight to that company, never to Allternit. You pay them directly.")
            ForEach(VoiceVendor.allCases) { vendor in
                VoiceVendorRow(vendor: vendor)
            }
            if VoiceProviderKeys.value(.elevenlabs) != nil {
                ElevenLabsVoicePicker()
            }

            VStack(alignment: .leading, spacing: 6) {
                Button {
                    isScanning = true
                } label: {
                    Label("Scan from my computer", systemImage: "qrcode.viewfinder")
                }
                .buttonStyle(SettingsQuietButtonStyle())
                Text("Already set up on ai.allternit.com or Allternit Desktop? Show the QR code there and scan it. The key is sent end-to-end encrypted. Allternit can't read it.")
                    .font(.system(size: 13))
                    .foregroundColor(Color("TextSecondary"))
                    .fixedSize(horizontal: false, vertical: true)
            }

            SettingsSwitchRow(
                title: "Save to my Allternit account",
                detail: auth.isSignedIn
                    ? "Off by default. Your other signed-in devices get your keys."
                    : "Sign in to Allternit to save keys to your account.",
                isOn: Binding(get: { keySync.isEnabled },
                              set: { on in Task { await keySync.setEnabled(on) } }))
                .disabled(!auth.isSignedIn || keySync.isBusy)
            if let error = keySync.lastError {
                SettingsErrorBanner(message: error)
            }
            Text("Disconnect removes a key from this phone only. To cut a key off everywhere, revoke it in your OpenAI or ElevenLabs account.")
                .font(.system(size: 13))
                .foregroundColor(Color("TextSecondary"))
                .fixedSize(horizontal: false, vertical: true)
        }
        .sheet(isPresented: $isScanning) { VoiceKeyHandoffSheet() }
    }
}

/// OpenAI or ElevenLabs: Connect → vendor page → Paste → checked → Connected.
private struct VoiceVendorRow: View {
    let vendor: VoiceVendor
    @ObservedObject private var keySync = VoiceKeySync.shared
    @State private var safariURL: IdentifiableURL? = nil
    @State private var isAddingKey = false
    @State private var isTyping = false
    @State private var draft = ""
    @State private var isChecking = false
    @State private var error: String? = nil

    var body: some View {
        let _ = keySync.revision
        let key = VoiceProviderKeys.value(vendor.keyField)
        VStack(alignment: .leading, spacing: 12) {
            HStack(alignment: .center, spacing: 12) {
                VStack(alignment: .leading, spacing: 3) {
                    Text(vendor.name)
                        .font(.system(size: 15, weight: .medium))
                        .foregroundColor(Color("TextPrimary"))
                    if key != nil {
                        (Text("● ").foregroundColor(Theme.statusSuccess)
                         + Text("Connected · \(VoiceProviderKeys.label(vendor) ?? "Saved")").foregroundColor(Color("TextSecondary")))
                            .font(.system(size: 13))
                            .lineLimit(2)
                    } else {
                        Text("Not connected")
                            .font(.system(size: 13))
                            .foregroundColor(Color("TextSecondary"))
                    }
                }
                Spacer(minLength: 8)
                if key != nil {
                    Button(holdTitle: "Disconnect key", irreversible: true) {
                        keySync.disconnect(vendor)
                        error = nil
                    }
                    .buttonStyle(SettingsQuietButtonStyle())
                    .accessibilityLabel("Disconnect \(vendor.name)")
                } else if !isAddingKey {
                    Button("Connect") {
                        error = nil
                        safariURL = IdentifiableURL(url: vendor.keyPageURL)
                    }
                    .buttonStyle(SettingsPrimaryButtonStyle())
                    .accessibilityLabel("Connect \(vendor.name)")
                }
            }
            if key == nil && isAddingKey {
                addKeyCard
            }
            if let error {
                SettingsErrorBanner(message: error)
            }
        }
        .padding(14)
        .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 1))
        .sheet(item: $safariURL, onDismiss: { isAddingKey = true }) { item in
            SafariView(url: item.url).ignoresSafeArea()
        }
    }

    private var addKeyCard: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("Add your \(vendor.name) key")
                .font(.system(size: 15, weight: .medium))
                .foregroundColor(Color("TextPrimary"))
            Text("Copy the key on \(vendor.name)'s page, then paste it here.")
                .font(.system(size: 13))
                .foregroundColor(Color("TextSecondary"))
                .fixedSize(horizontal: false, vertical: true)
            if isChecking {
                HStack(spacing: 8) {
                    ProgressView()
                    Text("Checking your key with \(vendor.name)…")
                        .font(.system(size: 14))
                        .foregroundColor(Color("TextSecondary"))
                }
            } else {
                HStack(spacing: 8) {
                    // System paste button: no "Allow Paste" prompt.
                    PasteButton(payloadType: String.self) { strings in
                        let pasted = strings.first ?? ""
                        Task { @MainActor in await connect(pasted) }
                    }
                    .buttonBorderShape(.roundedRectangle(radius: 8))
                    .labelStyle(.titleAndIcon)
                    .tint(Color("AccentPrimary"))
                    if !isTyping {
                        Button("Type it instead") { isTyping = true }
                            .buttonStyle(SettingsQuietButtonStyle())
                    }
                    Spacer(minLength: 0)
                }
                if isTyping {
                    HStack(spacing: 8) {
                        SecureField("Your \(vendor.name) key", text: $draft)
                            .font(.system(size: 14))
                            .autocorrectionDisabled()
                            .textInputAutocapitalization(.never)
                            .padding(.horizontal, 12)
                            .frame(minHeight: 36)
                            .background(Color("BgPrimary"))
                            .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 1))
                            .accessibilityLabel("\(vendor.name) API key")
                            .onSubmit { Task { await connect(draft) } }
                        Button("Save") { Task { await connect(draft) } }
                            .buttonStyle(SettingsPrimaryButtonStyle())
                            .disabled(draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                    }
                }
                Button("Cancel") {
                    isAddingKey = false
                    isTyping = false
                    draft = ""
                    error = nil
                }
                .font(.system(size: 13))
                .foregroundColor(Color("TextSecondary"))
            }
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color("FillNeutral"))
        .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
    }

    private func connect(_ raw: String) async {
        let key = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !key.isEmpty else {
            error = "The clipboard has no text. Copy your \(vendor.name) key and try again."
            return
        }
        error = nil
        isChecking = true
        let result = await VoiceVendorClient().checkKey(vendor, key: key)
        isChecking = false
        if case .rejected(let message) = result {
            error = message
            return
        }
        // Offline: keep the key; voice reports a bad key when it's used.
        VoiceProviderKeys.store(vendor, apiKey: key, label: result.savedLabel ?? "Saved, not checked")
        // A Connect on this phone picks that vendor (an account pull never does).
        // Saving a key does not authorize changing the speech route.
        isAddingKey = false
        isTyping = false
        draft = ""
        keySync.localChanged(vendor)
    }
}

/// Plays ElevenLabs `preview_url` clips.
@MainActor
private final class VoicePreviewPlayer: ObservableObject {
    @Published private(set) var playingId: String?
    private var player: AVPlayer?

    func toggle(_ voice: ElevenLabsVoice) {
        if playingId == voice.id {
            stop()
            return
        }
        guard let url = voice.previewURL else { return }
        try? AVAudioSession.sharedInstance().setCategory(.playback, mode: .default)
        let player = AVPlayer(url: url)
        self.player = player
        playingId = voice.id
        player.play()
    }

    func stop() {
        player?.pause()
        player = nil
        playingId = nil
    }
}

/// Your ElevenLabs voice: the account's voices (tap to choose, ▶ to hear),
/// with "Enter voice ID" kept for voices the list can't show.
private struct ElevenLabsVoicePicker: View {
    @ObservedObject private var keySync = VoiceKeySync.shared
    @StateObject private var player = VoicePreviewPlayer()
    @State private var voices: [ElevenLabsVoice] = []
    @State private var isLoading = false
    @State private var loadError: String? = nil
    @State private var isEnteringId = false
    @State private var idDraft = ""

    private var selectedId: String {
        VoiceProviderKeys.value(.elevenlabsVoiceId) ?? VoiceProviderKeys.defaultElevenLabsVoice
    }

    var body: some View {
        let _ = keySync.revision
        VStack(alignment: .leading, spacing: 8) {
            Text("ElevenLabs voice")
                .font(.system(size: 14, weight: .medium))
                .foregroundColor(Color("TextPrimary"))
            if isLoading && voices.isEmpty {
                HStack(spacing: 8) {
                    ProgressView()
                    Text("Loading your voices…").font(.system(size: 13)).foregroundColor(Color("TextSecondary"))
                }
            } else if !voices.isEmpty {
                VStack(spacing: 0) {
                    ForEach(Array(voices.enumerated()), id: \.element.id) { index, voice in
                        if index > 0 { PhoneCardDivider() }
                        voiceRow(voice)
                    }
                }
                .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 1))
            }
            if let loadError {
                Text(loadError)
                    .font(.system(size: 13))
                    .foregroundColor(Color("TextSecondary"))
                    .fixedSize(horizontal: false, vertical: true)
            }
            Button(isEnteringId ? "Hide voice ID" : "Enter voice ID") { isEnteringId.toggle() }
                .font(.system(size: 13))
                .foregroundColor(Color("TextSecondary"))
            if isEnteringId {
                HStack(spacing: 8) {
                    TextField("\(selectedId)", text: $idDraft)
                        .font(.system(size: 14))
                        .autocorrectionDisabled()
                        .textInputAutocapitalization(.never)
                        .padding(.horizontal, 12)
                        .frame(minHeight: 36)
                        .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 1))
                        .accessibilityLabel("ElevenLabs voice ID")
                    Button("Save") {
                        choose(idDraft)
                        idDraft = ""
                    }
                    .buttonStyle(SettingsQuietButtonStyle())
                    .disabled(idDraft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }
            }
        }
        .task(id: VoiceProviderKeys.value(.elevenlabs)) { await load() }
        .onReceive(NotificationCenter.default.publisher(for: .AVPlayerItemDidPlayToEndTime)) { _ in player.stop() }
        .onDisappear { player.stop() }
    }

    private func voiceRow(_ voice: ElevenLabsVoice) -> some View {
        let isSelected = voice.id == selectedId
        return HStack(spacing: 4) {
            Button { choose(voice.id) } label: {
                HStack(spacing: 10) {
                    Image(systemName: "checkmark")
                        .font(.system(size: 13, weight: .semibold))
                        .foregroundColor(Color("TextPrimary"))
                        .opacity(isSelected ? 1 : 0)
                        .frame(width: 16)
                    VStack(alignment: .leading, spacing: 1) {
                        Text(voice.name)
                            .font(.system(size: 14))
                            .foregroundColor(Color("TextPrimary"))
                        if let category = voice.category, !category.isEmpty {
                            Text(category.capitalized)
                                .font(.system(size: 12))
                                .foregroundColor(Color("TextSecondary"))
                        }
                    }
                    Spacer(minLength: 0)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityAddTraits(isSelected ? [.isSelected, .isButton] : .isButton)
            if voice.previewURL != nil {
                Button { player.toggle(voice) } label: {
                    Image(systemName: player.playingId == voice.id ? "stop.fill" : "play.fill")
                        .font(.system(size: 13))
                        .foregroundColor(Color("TextPrimary"))
                        .frame(width: 36, height: 36)
                }
                .buttonStyle(.plain)
                .accessibilityLabel(player.playingId == voice.id ? "Stop \(voice.name)" : "Play \(voice.name)")
            }
        }
        .padding(.leading, 12)
        .padding(.trailing, 4)
        .frame(minHeight: 44)
    }

    private func choose(_ id: String) {
        let id = id.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !id.isEmpty else { return }
        VoiceProviderKeys.setVoice(id)
        keySync.localChanged(.elevenlabs)
    }

    private func load() async {
        guard let key = VoiceProviderKeys.value(.elevenlabs) else { return }
        isLoading = true
        defer { isLoading = false }
        do {
            voices = try await VoiceVendorClient().listVoices(key: key)
            loadError = voices.isEmpty ? "No voices on this ElevenLabs account yet. Enter a voice ID instead." : nil
        } catch {
            voices = []
            loadError = error.localizedDescription
            isEnteringId = true
        }
    }
}

// MARK: - Developer

/// Settings → Developer (the web's diagnostics panel): telemetry and system.
/// Local engines and Factory services run on Desktop.
struct DeveloperSettingsPage: View {
    @ObservedObject private var seenNotes = SeenFeedbackNotes.shared

    var body: some View {
        PhoneSettingsPage(title: "Developer") {
            SettingsSectionHeading(text: "Local engines")
            SettingsDescription(text: "Engine status is only available in Allternit Desktop.")
            SettingsSectionHeading(text: "Feedback notes")
            SettingsDescription(text: "Notes are saved on the computer that runs your chats. This phone can't read that list, so only notes shown in a chat this session appear here.")
            ForEach(seenNotes.notes.indices, id: \.self) { index in
                FeedbackNoteCard(gap: seenNotes.notes[index])
            }
            SettingsSectionHeading(text: "Telemetry & system")
            VStack(spacing: 0) {
                row("App Version", AboutSettingsPage.versionString)
                PhoneCardDivider()
                row("Platform", "iOS \(UIDevice.current.systemVersion)")
                PhoneCardDivider()
                row("Backend Mode", AppConfig.apiBaseURL.host ?? AppConfig.apiBaseURL.absoluteString)
            }
            .overlay(
                RoundedRectangle(cornerRadius: 12, style: .continuous)
                    .stroke(Color("BorderSubtle"), lineWidth: 1)
            )
        }
    }

    private func row(_ label: String, _ value: String) -> some View {
        HStack {
            Text(label).font(.system(size: 14)).foregroundColor(Color("TextPrimary"))
            Spacer()
            Text(value)
                .font(.system(size: 13, design: .monospaced))
                .foregroundColor(Color("TextSecondary"))
                .lineLimit(1)
                .truncationMode(.middle)
        }
        .padding(.horizontal, 14)
        .frame(minHeight: 44)
    }
}

// MARK: - Allternit Mobile (mesh)

/// Computers → Allternit Mobile: this phone's node on the Allternit mesh.
/// Start enrolls via the platform (`POST /api/v1/mesh/enroll`) and joins the
/// tailnet; failures show in the Status row.
struct AllternitMobileSettingsPage: View {
    @ObservedObject private var mesh = MeshClient.shared
    #if DEBUG
    /// Pre-auth key entry (DEBUG only) — overrides platform enrollment.
    @AppStorage("mesh-auth-key") private var meshAuthKey = ""
    #endif

    var body: some View {
        PhoneSettingsPage(title: "Allternit Mobile") {
            SettingsSectionHeading(text: "Allternit Mobile")
            SettingsDescription(text: "This phone joins the Allternit fabric as a node so it can reach your own computers directly over the Allternit mesh.")
            #if DEBUG
            SecureField("Pre-auth key (debug)", text: $meshAuthKey)
                .font(.system(.subheadline, design: .monospaced))
                .autocorrectionDisabled()
                .textInputAutocapitalization(.never)
                .padding(.bottom, 8)
            #endif
            SettingsLabeledRow(title: "This node") {
                switch mesh.state {
                case .idle:
                    Text("Off").font(.system(size: 14)).foregroundColor(Color("TextSecondary"))
                case .starting:
                    HStack(spacing: 8) {
                        ProgressView()
                        Text("Joining…").font(.system(size: 14)).foregroundColor(Color("TextSecondary"))
                    }
                case .up(let meshIP):
                    Text(meshIP)
                        .font(.system(size: 14, design: .monospaced))
                        .foregroundColor(Color("TextPrimary"))
                case .failed:
                    Text("Couldn't connect").font(.system(size: 14)).foregroundColor(Theme.statusError)
                }
            }
            if case .failed(let message) = mesh.state {
                SettingsErrorBanner(message: FriendlyErrorMessage.from(message))
            }
            SettingsSwitchRow(
                title: "Use your private network for live screens",
                detail: mesh.disconnected
                    ? "This phone is disconnected. Connect it to use this."
                    : "Opening a live screen connects this phone, so the picture can come straight from your Mac instead of through Allternit.",
                isOn: $mesh.usedForScreens
            )
            if case .up = mesh.state {
                Button("Disconnect this phone") { mesh.disconnect() }
                    .buttonStyle(SettingsQuietButtonStyle())
            } else {
                Button("Connect this phone") { Task { await mesh.connect() } }
                    .buttonStyle(SettingsPrimaryButtonStyle())
                    .disabled(mesh.state == .starting)
            }
        }
    }
}

// MARK: - About

/// Settings → About (SettingsView.tsx renderAboutPanel): the tile mark,
/// "Allternit & Coffee", the build, and Terms · Privacy · GitHub.
struct AboutSettingsPage: View {
    /// Links follow Settings → App → Open links in (the root handler).
    @Environment(\.openURL) private var openURL

    static var versionString: String {
        let version = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "—"
        let build = Bundle.main.object(forInfoDictionaryKey: "CFBundleVersion") as? String ?? "—"
        return "\(version) (\(build))"
    }

    private static var buildLine: String {
        let version = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "—"
        let build = Bundle.main.object(forInfoDictionaryKey: "CFBundleVersion") as? String ?? "—"
        return "Allternit for iPhone \(version) · build \(build)"
    }

    var body: some View {
        PhoneSettingsPage(title: "About") {
            VStack(spacing: 0) {
                LazyVGrid(columns: Array(repeating: GridItem(.fixed(34), spacing: 8), count: 4), spacing: 8) {
                    ForEach(0..<16, id: \.self) { i in
                        RoundedRectangle(cornerRadius: 6, style: .continuous)
                            .fill(Color("BrandAccent"))
                            .opacity(i % 3 == 0 ? 0.3 : i % 2 == 0 ? 0.6 : 1)
                            .frame(width: 34, height: 34)
                    }
                }
                .frame(width: 160)
                .padding(.bottom, 40)
                .accessibilityHidden(true)

                (Text("Allternit & ").foregroundColor(Color("TextPrimary"))
                    + Text("Coffee").foregroundColor(Color("BrandAccent")))
                    .font(.system(size: 30, weight: .semibold))
                    .tracking(-0.5)
                    .padding(.bottom, 8)
                Text(Self.buildLine)
                    .font(.system(size: 13, design: .monospaced))
                    .foregroundColor(Color("TextSecondary"))

                HStack(spacing: 24) {
                    link("Terms", "https://allternit.com/terms")
                    link("Privacy", "https://allternit.com/privacy")
                    link("GitHub", "https://github.com/allternit")
                    Button("Rate Allternit") {
                        if let url = URL(string: "https://apps.apple.com/app/id6828841999?action=write-review") { openURL(url) }
                    }
                    .font(.system(size: 13, weight: .medium))
                    .foregroundColor(Color("TextSecondary"))
                    .buttonStyle(.plain)
                }
                .padding(.top, 40)
            }
            .frame(maxWidth: .infinity)
            .padding(.vertical, 40)
            #if DEBUG
            Text(AppConfig.apiBaseURL.absoluteString)
                .font(.system(size: 12, design: .monospaced))
                .foregroundColor(Color("TextTertiary"))
                .frame(maxWidth: .infinity)
            #endif
        }
    }

    private func link(_ title: String, _ raw: String) -> some View {
        Button(title) { if let url = URL(string: raw) { openURL(url) } }
            .font(.system(size: 13, weight: .medium))
            .foregroundColor(Color("TextSecondary"))
            .buttonStyle(.plain)
    }
}

// MARK: - Open links in

/// Settings → App → Open links in: In app or Safari
/// (`SettingsStore.openLinksIn`, applied by `View.openLinksHandler()`).
struct OpenLinksSettingsPage: View {
    @ObservedObject private var settings = SettingsStore.shared

    var body: some View {
        PhoneSettingsPage(title: "Open links in") {
            SettingsDescription(text: "Where web pages open when you tap a link. App Store pages and buying on the web always open outside the app.")
            VStack(spacing: 8) {
                ForEach(OpenLinksPreference.allCases, id: \.self) { option in
                    SettingsRadioCard(title: option.label, detail: option.detail,
                                      isSelected: settings.openLinksIn == option) {
                        Haptics.selection()
                        settings.openLinksIn = option
                    }
                }
            }
        }
    }
}

// MARK: - Vault

// The logins, keys and app access bots on the selected computer can use, with a
// rule per bot (web VaultView.tsx, Android VaultPage.kt). The bot's "Can use"
// page (BotSettingsViews.swift) reads the same list.
//   GET   /api/v1/vault/items                         no answer carries a value
//   PUT   /api/v1/vault/items/:kind/:id/rules/:botId  {rule}
//   PATCH /api/v1/vault/items/:kind/:id               {username?, hint?, site?}
//   POST|PUT|DELETE /api/aci/credentials[/:name]      a login's value (write only)
//   PUT|DELETE /api/v1/agents/:id/secrets/:key        a bot key's value (write only)

enum VaultPolicy {
    /// Whether a key (not a login) may be set looser than Ask. The person
    /// confirms `keyWarning` first.
    static let keysMayLoosen = true
    static let loginWarning = "Text the bot reads, like a web page or an email, could trick it into misusing this login. If it can run commands on its computer, it could also read the password."
    static let keyWarning = "Text the bot reads, like a web page or an email, could trick it into giving this key away. A key it already has can't be taken back in that session."
    /// What a rule covers, on every Vault screen.
    static let ruleScope = "A rule covers only using the login or key. Sending a text, call, email or post always asks you, whatever the rule."
    static let keyInSession = "Once a bot has been given a key, it can't be taken back until that session ends."
}

enum VaultRule: String, CaseIterable, Decodable, Sendable {
    case ask, day, always

    var label: String {
        switch self {
        case .ask: return "Ask"
        case .day: return "Allow for a day"
        case .always: return "Always"
        }
    }
}

struct VaultBot: Decodable, Identifiable, Equatable, Sendable {
    let botId: String
    let name: String
    var rule: String?
    var ruleSource: String?
    var until: String?
    var enforced: Bool?

    enum CodingKeys: String, CodingKey {
        case botId = "bot_id", name, rule, ruleSource = "rule_source", until, enforced
    }

    var id: String { botId }
    /// A key nobody chose a rule for: the bot doesn't get it until someone does.
    var isBeforeRules: Bool { ruleSource == "before_rules" }
    /// A save whose outcome couldn't be read back (`VaultItem.withUnknownRule`).
    var isUnknown: Bool { ruleSource == "unknown" }
    /// nil while the bot has no rule of its own to show as picked.
    var current: VaultRule? { isBeforeRules || isUnknown ? nil : (rule.flatMap(VaultRule.init(rawValue:)) ?? .ask) }
    /// A looser rule the computer can't apply yet: every use still asks.
    var isStillAsking: Bool { current != nil && current != .ask && enforced == false }
    var label: String { isUnknown ? "Unknown" : isStillAsking ? "Still asks" : current?.label ?? "No rule yet" }

    /// The second line under the bot's name.
    var note: String? {
        if isUnknown { return "Couldn't check this rule. Pick one to set it." }
        if isBeforeRules { return "No rule yet. The bot doesn't get this key until you choose." }
        if isStillAsking { return "Still asks each time. This computer can't confirm the page yet." }
        if current == .day, let end = VaultItem.date(until) {
            return "Until \(end.formatted(date: .abbreviated, time: .shortened))"
        }
        return nil
    }
}

struct VaultItem: Decodable, Identifiable, Equatable, Sendable {
    let id: String
    let kind: String
    let name: String
    var username: String? = nil
    var site: String? = nil
    var hint: String? = nil
    var lastUsedAt: String? = nil
    var canLoosen: Bool? = nil
    var bots: [VaultBot]? = nil

    enum CodingKeys: String, CodingKey {
        case id, kind, name, username, site, hint, lastUsedAt = "last_used_at", canLoosen = "can_loosen", bots
    }

    var isKey: Bool { kind == "key" }
    var isApp: Bool { kind == "app" }
    var title: String { kind == "login" ? (site ?? name) : name }
    /// The name in the credential store, for an item saved there (`saved:<name>`).
    var savedName: String? { id.hasPrefix("saved:") ? String(id.dropFirst("saved:".count)) : nil }
    var botList: [VaultBot] { bots ?? [] }

    var usedLine: String {
        guard let used = Self.date(lastUsedAt) else { return "not used yet" }
        return "used \(used.formatted(.relative(presentation: .named)))"
    }
    var detailLine: String {
        if isApp { return botList.isEmpty ? "No bot uses it yet" : botList.map(\.name).joined(separator: ", ") }
        return [isKey ? hint : username, usedLine].compactMap { $0 }.filter { !$0.isEmpty }.joined(separator: " · ")
    }
    /// One rule when every bot has the same one, else "By bot".
    var ruleLine: String? {
        let labels = Set(botList.map(\.label))
        return labels.count > 1 ? "By bot" : labels.first
    }

    /// This item with one bot's rule marked unknown: it may or may not have changed.
    func withUnknownRule(for botId: String) -> VaultItem {
        var copy = self
        copy.bots = botList.map { bot in
            guard bot.botId == botId else { return bot }
            var bot = bot
            (bot.rule, bot.ruleSource, bot.until, bot.enforced) = (nil, "unknown", nil, nil)
            return bot
        }
        return copy
    }

    /// The rules this bot can move to. Tightening is always there; loosening
    /// only when the item allows it.
    func choices(for bot: VaultBot) -> [VaultRule] {
        if isApp { return [] }
        if isKey && !VaultPolicy.keysMayLoosen { return [.ask] }
        if canLoosen == true { return VaultRule.allCases }
        let now = VaultRule.allCases.firstIndex(of: bot.current ?? .ask) ?? 0
        return Array(VaultRule.allCases.prefix(now + 1))
    }

    static func date(_ raw: String?) -> Date? {
        guard let raw, !raw.isEmpty else { return nil }
        let iso = ISO8601DateFormatter()
        if let date = iso.date(from: raw) { return date }
        iso.formatOptions.insert(.withFractionalSeconds)
        if let date = iso.date(from: raw) { return date }
        // SQLite CURRENT_TIMESTAMP, in UTC.
        let plain = DateFormatter()
        plain.locale = Locale(identifier: "en_US_POSIX")
        plain.timeZone = TimeZone(identifier: "UTC")
        plain.dateFormat = "yyyy-MM-dd HH:mm:ss"
        return plain.date(from: raw)
    }

    /// "https://www.Figma.com/login" → "www.figma.com"; nil when it isn't a website.
    static func cleanSite(_ typed: String) -> String? {
        var host = typed.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if let scheme = host.range(of: "://") { host = String(host[scheme.upperBound...]) }
        host = String(host.prefix { !"/?#".contains($0) })
        let pattern = #"^[a-z0-9]([a-z0-9-]*[a-z0-9])?(\.[a-z0-9]([a-z0-9-]*[a-z0-9])?)+$"#
        return host.count <= 60 && host.range(of: pattern, options: .regularExpression) != nil ? host : nil
    }
}

enum VaultLoad {
    case loading, ready([VaultItem]), signedOut, noComputer
    /// 404: the selected computer's Allternit has no Vault yet.
    case oldComputer
    case failed(String)
}

/// A line the Vault screens can show as it is.
struct VaultError: LocalizedError {
    let message: String
    var errorDescription: String? { message }
}

/// The Vault calls, all through the selected computer. Values go up and never
/// come back; nothing here logs or stores one.
enum VaultClient {
    static func load() async -> VaultLoad {
        struct Lossy: Decodable {
            let item: VaultItem?
            init(from decoder: Decoder) throws { item = try? VaultItem(from: decoder) }
        }
        struct Body: Decodable { let items: [Lossy] }
        do {
            let (status, data) = try await call("GET", v1("vault/items"))
            switch status {
            case 200...299:
                guard let body = try? JSONDecoder().decode(Body.self, from: data) else {
                    return .failed("Your computer's answer couldn't be read. Update Allternit on it, then try again.")
                }
                return .ready(body.items.compactMap(\.item))
            case 401: return .signedOut
            case 404: return .oldComputer
            case 428: return .noComputer
            default:
                if APIErrorBody.parse(data).isComputeGateCode { return .noComputer }
                return .failed("Your computer couldn't list what is saved. Try again.")
            }
        } catch RuntimeRelayError.noComputer {
            return .noComputer
        } catch {
            return .failed(FriendlyErrorMessage.from(error))
        }
    }

    /// The tap that calls this is the person's own act, so it carries their proof.
    static func setRule(_ item: VaultItem, botId: String, rule: VaultRule) async throws {
        try await write("PUT", v1("vault/items/\(item.kind)/\(item.id)/rules/\(botId)"), ["rule": rule.rawValue], doing: "change the rule", proof: true)
    }

    static func setDetails(_ item: VaultItem, username: String?, hint: String?, site: String?) async throws {
        var body: [String: String] = [:]
        body["username"] = username
        body["hint"] = hint
        body["site"] = site
        try await write("PATCH", v1("vault/items/\(item.kind)/\(item.id)"), body, doing: "save the details", proof: true)
    }

    static func addLogin(name: String, site: String, password: String) async throws {
        try await write("POST", credentials(), ["name": name, "type": "env", "value": password, "bind": site], doing: "save the login")
    }

    static func setBotKey(botId: String, key: String, value: String, hint: String?) async throws {
        var body = ["value": value]
        body["description"] = hint
        try await write("PUT", v1("agents/\(botId)/secrets/\(key)"), body, doing: "save the key")
    }

    /// A new value for a saved item. The store wants its type back, so it is
    /// read first; that read carries no value.
    static func replace(_ item: VaultItem, value: String) async throws {
        guard let saved = item.savedName else {
            guard let bot = item.botList.first else {
                throw VaultError(message: "Couldn't find the bot this key belongs to. Go back and try again.")
            }
            return try await setBotKey(botId: bot.botId, key: item.name, value: value, hint: nil)
        }
        struct Saved: Decodable {
            struct Meta: Decodable { let credential_type: String }
            let credential: Meta
        }
        let (status, data) = try await reach("GET", credentials(saved), doing: "replace it")
        guard (200...299).contains(status) else { throw refusal(status, data, doing: "replace it") }
        guard let type = try? JSONDecoder().decode(Saved.self, from: data).credential.credential_type else {
            throw VaultError(message: "Couldn't replace it. Try again.")
        }
        try await write("PUT", credentials(saved), ["type": type, "value": value], doing: "replace it")
    }

    static func remove(_ item: VaultItem) async throws {
        let url: URL
        if let saved = item.savedName {
            url = credentials(saved)
        } else if let bot = item.botList.first {
            url = v1("agents/\(bot.botId)/secrets/\(item.name)")
        } else {
            throw VaultError(message: "Couldn't find the bot this key belongs to. Go back and try again.")
        }
        do {
            _ = try await reach("DELETE", url, doing: "remove it")
        } catch APIError.httpError(404, _) {
            // Already removed, here or on another device.
        } catch APIError.httpError(let status, _) {
            throw refusal(status, Data(), doing: "remove it")
        }
    }

    // MARK: Transport

    private static func v1(_ path: String) -> URL { AppConfig.apiBaseURL.appendingPathComponent(path) }

    private static func credentials(_ name: String? = nil) -> URL {
        let base = AppConfig.aciBaseURL.appendingPathComponent("credentials")
        return name.map { base.appendingPathComponent($0) } ?? base
    }

    private static func call(_ method: String, _ url: URL, body: [String: String]? = nil, proof: Bool = false) async throws -> (Int, Data) {
        var request = try await APIClient.shared.authorizedRequest(url: url, method: method)
        if let body { request.httpBody = try JSONEncoder().encode(body) }
        if proof, let token = try await AuthManager.shared.getToken(), !token.isEmpty {
            request.setValue(token, forHTTPHeaderField: "X-Allternit-Human-Proof")
        }
        let (data, response) = try await APIClient.shared.send(request)
        guard let http = response as? HTTPURLResponse else { throw APIError.invalidResponse }
        return (http.statusCode, data)
    }

    private static func reach(_ method: String, _ url: URL, body: [String: String]? = nil, doing: String, proof: Bool = false) async throws -> (Int, Data) {
        do {
            return try await call(method, url, body: body, proof: proof)
        } catch RuntimeRelayError.noComputer {
            throw VaultError(message: "Connect a computer to \(doing).")
        }
    }

    private static func write(_ method: String, _ url: URL, _ body: [String: String], doing: String, proof: Bool = false) async throws {
        let (status, data) = try await reach(method, url, body: body, doing: doing, proof: proof)
        guard (200...299).contains(status) else { throw refusal(status, data, doing: doing) }
    }

    private static func refusal(_ status: Int, _ data: Data, doing: String) -> VaultError {
        let body = APIErrorBody.parse(data)
        if status == 428 || body.isComputeGateCode { return VaultError(message: "Connect a computer to \(doing).") }
        switch (status, body.code) {
        case (403, "person_required"): return VaultError(message: "Only you can change this. Sign out, sign in again, then retry.")
        case (409, "site_required"): return VaultError(message: "Add its website first. A looser rule only works on that site.")
        case (409, "duplicate_name"): return VaultError(message: "That name is already saved. Open it to replace the password.")
        case (401, _): return VaultError(message: "Sign in to \(doing).")
        case (404, "not_found"): return VaultError(message: "It is no longer saved on this computer.")
        case (400, "invalid_rule"): return VaultError(message: "This computer doesn't know that rule. Update Allternit on it, then try again.")
        case (400, "invalid_value"): return VaultError(message: "That can't be saved. Check for extra lines, odd characters or very long text, then try again.")
        case (400, "read_only"): return VaultError(message: "Apps are managed in Connections.")
        case (404, _), (405, _): return VaultError(message: "Update Allternit on this computer to \(doing).")
        case (503, "encryption_unavailable"):
            return VaultError(message: "This computer can't encrypt it, so nothing was saved. Update Allternit on it, then try again.")
        default: return VaultError(message: "Couldn't \(doing). Try again.")
        }
    }
}

/// The bot's rule: a button that opens the choices, or plain text when there
/// is nothing to change.
struct VaultRuleMenu: View {
    let item: VaultItem
    let bot: VaultBot
    let onError: (String?) -> Void
    /// Reads the list again after a save, also a failed one: the computer may
    /// have saved the rule before its answer was lost. A page that can't read
    /// it back shows this bot's rule as unknown.
    let onSaved: () async -> Void
    @State private var busy = false
    /// A looser rule, waiting for the person to read the warning.
    @State private var asking: VaultRule? = nil

    var body: some View {
        let choices = item.choices(for: bot)
        if choices.allSatisfy({ $0 == bot.current }) {
            Text(bot.label).font(.system(size: 14)).foregroundColor(Color("TextSecondary"))
        } else {
            Menu {
                ForEach(choices, id: \.self) { rule in
                    Button { pick(rule) } label: {
                        if rule == bot.current { Label(rule.label, systemImage: "checkmark") } else { Text(rule.label) }
                    }
                }
            } label: {
                HStack(spacing: 6) {
                    Text(busy ? "Saving…" : bot.isBeforeRules || bot.isUnknown ? "Choose" : bot.label).font(.system(size: 14)).lineLimit(1)
                    Image(systemName: "chevron.down").font(.system(size: 11)).foregroundColor(Color("TextSecondary"))
                }
                .foregroundColor(Color("TextPrimary"))
                .padding(.horizontal, 12)
                .frame(minHeight: 44)
                .background(Color("FillNeutral"), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).stroke(Color("BorderSubtle")))
            }
            .disabled(busy)
            .accessibilityLabel("Rule for \(bot.name)")
            .accessibilityValue(bot.label)
            .alert("Give \(bot.name) this \(item.isKey ? "key" : "login") without asking?", isPresented: Binding(get: { asking != nil }, set: { if !$0 { asking = nil } }), presenting: asking) { rule in
                Button(rule == .day ? "Allow for a day" : "Always allow") { set(rule) }
                Button("Cancel", role: .cancel) {}
            } message: { _ in
                Text(item.isKey ? VaultPolicy.keyWarning : VaultPolicy.loginWarning)
            }
        }
    }

    private func pick(_ rule: VaultRule) {
        guard rule != bot.current else { return }
        // Always to a day is tighter, so only a looser rule warns.
        if rule != .ask, bot.current != .always { asking = rule } else { set(rule) }
    }

    private func set(_ rule: VaultRule) {
        busy = true
        Task {
            do {
                try await VaultClient.setRule(item, botId: bot.botId, rule: rule)
                onError(nil)
                await onSaved()
            } catch {
                await onSaved()
                onError(FriendlyErrorMessage.from(error))
            }
            busy = false
        }
    }
}

struct VaultSettingsPage: View {
    /// Pushes another Settings page. nil outside Settings (the bot's "Open Vault").
    var openPage: ((SettingsPageID) -> Void)? = nil

    private enum Tab: String, CaseIterable, Identifiable {
        case login, key, app
        var id: String { rawValue }
        var label: String {
            switch self {
            case .login: return "Logins"
            case .key: return "Keys"
            case .app: return "App access"
            }
        }
    }

    private struct Opened: Identifiable { let id: String }

    @State private var tab: Tab = .login
    @State private var load: VaultLoad = .loading
    @State private var stale: String? = nil
    @State private var opened: Opened? = nil
    @State private var isAddingLogin = false
    @State private var isAddingKey = false
    @State private var isConnectionsPresented = false

    private var items: [VaultItem]? {
        if case .ready(let items) = load { return items }
        return nil
    }

    var body: some View {
        PhoneSettingsPage(title: "Vault") {
            // The scroll view already insets by 14: 16 from the screen edge, like Devices.
            VStack(alignment: .leading, spacing: 0) {
                SettingsDescription(text: "Logins and keys your bots can use. A saved password or key is never shown again. This list belongs to the computer you have selected.")
                switch load {
                case .loading:
                    ProgressView().frame(maxWidth: .infinity).padding(.vertical, 32).accessibilityLabel("Loading your vault")
                case .signedOut:
                    state("Sign in to see your vault", "Logins and keys are saved to your account on your computer.")
                case .noComputer:
                    state("No computer connected", "Logins and keys are saved on a computer. Connect one to add them.",
                          action: openPage.map { open in ("Open Computers", { open(.computers) }) })
                case .oldComputer:
                    state("Update this computer", "The selected computer's Allternit doesn't have Vault yet. Update it, then try again.",
                          action: ("Try again", { retry() }))
                case .failed(let message):
                    state("Couldn't load your vault", message, action: ("Try again", { retry() }))
                case .ready(let items):
                    list(items)
                }
            }
            .padding(.horizontal, -14)
        }
        .task { await reload() }
        .sheet(item: $opened) { target in
            if let item = items?.first(where: { $0.id == target.id }) {
                VaultItemSheet(item: item, onRule: { await reload(after: (item.id, $0)) }) { Task { await reload() } }
            }
        }
        .sheet(isPresented: $isAddingLogin) {
            VaultAddLoginSheet(taken: Set((items ?? []).compactMap(\.savedName))) { Task { await reload() } }
        }
        .sheet(isPresented: $isAddingKey) { VaultAddKeySheet(items: items ?? []) { Task { await reload() } } }
        .sheet(isPresented: $isConnectionsPresented, onDismiss: { Task { await reload() } }) { ConnectorsListView() }
    }

    @ViewBuilder
    private func list(_ items: [VaultItem]) -> some View {
        Picker("Show", selection: $tab) {
            ForEach(Tab.allCases) { Text($0.label).tag($0) }
        }
        .pickerStyle(.segmented)
        .padding(.bottom, 12)
        if let stale { SettingsErrorBanner(message: stale) }
        let shown = items.filter { $0.kind == tab.rawValue }
        if shown.isEmpty {
            switch tab {
            case .login:
                state("No logins yet", "Add one and your bots can sign in to that site for you, when you allow it.", action: ("Add a login", { isAddingLogin = true }))
            case .key:
                state("No keys yet", "Add an API key for a bot to use in its work.", action: ("Add a key", { isAddingKey = true }))
            case .app:
                state("No apps connected", "Apps you connect show up here with the bots that can use them.", art: .apps, action: ("Open Connections", { openConnections() }))
            }
        } else {
            if tab != .app {
                Button { if tab == .key { isAddingKey = true } else { isAddingLogin = true } } label: {
                    Label("Add", systemImage: "plus").frame(minHeight: 44)
                }
                .buttonStyle(SettingsQuietButtonStyle())
                .accessibilityLabel(tab == .key ? "Add a key" : "Add a login")
                .padding(.bottom, 12)
            }
            ForEach(Array(shown.enumerated()), id: \.element.id) { index, item in
                if index > 0 { PhoneCardDivider() }
                row(item)
            }
        }
        Text(tab == .app ? "What a bot may do in an app is set in Connections." : VaultPolicy.ruleScope)
            .font(.footnote)
            .foregroundColor(Color("TextSecondary"))
            .fixedSize(horizontal: false, vertical: true)
            .padding(.top, 14)
    }

    private func row(_ item: VaultItem) -> some View {
        Button { if item.isApp { openConnections() } else { opened = Opened(id: item.id) } } label: {
            HStack(spacing: 12) {
                if item.isKey {
                    Image(systemName: "key").font(.system(size: 18)).foregroundColor(Color("TextPrimary")).frame(width: 32, height: 32)
                } else {
                    AppLogoView(name: item.title, url: item.site.map { "https://\($0)" }, size: 32)
                }
                VStack(alignment: .leading, spacing: 2) {
                    Text(item.title)
                        .font(item.isKey ? .system(size: 15, design: .monospaced) : .system(size: 16))
                        .foregroundColor(Color("TextPrimary"))
                        .lineLimit(1)
                    Text(item.detailLine).font(.system(size: 13)).foregroundColor(Color("TextSecondary")).lineLimit(2)
                }
                Spacer(minLength: 8)
                if !item.isApp, let rule = item.ruleLine {
                    Text(rule).font(.system(size: 14)).foregroundColor(Color("TextSecondary")).lineLimit(1)
                }
                PhoneRowChevron()
            }
            .padding(.vertical, 8)
            .frame(minHeight: 56)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityElement(children: .combine)
        .accessibilityHint(item.isApp ? "Opens Connections" : "")
    }

    private func state(_ title: String, _ message: String, art: EmptyArtKind = .key, action: (String, () -> Void)? = nil) -> some View {
        VStack(spacing: 10) {
            EmptyArt(kind: art, size: 72)
            Text(title).font(.body.weight(.semibold)).foregroundColor(Color("TextPrimary"))
            Text(message)
                .font(.footnote)
                .foregroundColor(Color("TextSecondary"))
                .multilineTextAlignment(.center)
                .fixedSize(horizontal: false, vertical: true)
            if let action {
                Button(action: action.1) { Text(action.0).frame(minHeight: 44) }.buttonStyle(SettingsQuietButtonStyle())
            }
        }
        .frame(maxWidth: .infinity)
        .padding(.vertical, 24)
    }

    private func openConnections() {
        if let openPage { openPage(.subscriptions) } else { isConnectionsPresented = true }
    }

    private func retry() {
        load = .loading
        Task { await reload() }
    }

    /// `rule` is the item and bot whose rule was just sent.
    private func reload(after rule: (item: String, bot: String)? = nil) async {
        let next = await VaultClient.load()
        // A failed refresh keeps the list on screen and says so.
        if case .failed(let message) = next, let items {
            stale = message
            if let rule { load = .ready(items.map { $0.id == rule.item ? $0.withUnknownRule(for: rule.bot) : $0 }) }
        } else {
            load = next
            stale = nil
            if items == nil { opened = nil }
        }
    }
}

/// A value being typed: dots only, held in memory until it is sent.
private struct VaultSecretField: View {
    let title: String
    @Binding var text: String

    var body: some View {
        SecureField(title, text: $text)
            .textInputAutocapitalization(.never)
            .autocorrectionDisabled()
            .privacySensitive()
    }
}

private struct VaultNote: View {
    let text: String
    var body: some View { Text(text).font(.footnote).foregroundColor(Color("TextSecondary")) }
}

private struct VaultItemSheet: View {
    let item: VaultItem
    let onRule: (String) async -> Void
    let onChanged: () -> Void
    @Environment(\.dismiss) private var dismiss
    @State private var site: String
    @State private var username: String
    @State private var hint: String
    @State private var value = ""
    @State private var busy = false
    @State private var error: String? = nil
    @State private var done: String? = nil
    @State private var isRemoveAsked = false

    init(item: VaultItem, onRule: @escaping (String) async -> Void, onChanged: @escaping () -> Void) {
        self.item = item
        self.onRule = onRule
        self.onChanged = onChanged
        _site = State(initialValue: item.site ?? "")
        _username = State(initialValue: item.username ?? "")
        _hint = State(initialValue: item.hint ?? "")
    }

    private var word: String { item.isKey ? "key" : "password" }
    private var siteChanged: Bool { !item.isKey && trimmed(site) != (item.site ?? "") }
    private var changed: Bool { siteChanged || trimmed(username) != (item.username ?? "") || trimmed(hint) != (item.hint ?? "") }

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    if item.botList.isEmpty { VaultNote(text: "No bot can use this yet.") }
                    ForEach(item.botList) { bot in
                        HStack(spacing: 12) {
                            VStack(alignment: .leading, spacing: 2) {
                                BotNameText(bot.name, size: 16)
                                if let note = bot.note { VaultNote(text: note) }
                            }
                            Spacer(minLength: 8)
                            VaultRuleMenu(item: item, bot: bot, onError: { error = $0; done = nil }, onSaved: { await onRule(bot.botId) })
                        }
                    }
                    if let error { Text(error).font(.footnote).foregroundColor(Theme.statusError) }
                    if let done { VaultNote(text: done) }
                } header: {
                    Text("Bots")
                } footer: {
                    Text([VaultPolicy.ruleScope,
                          item.isKey ? VaultPolicy.keyInSession : item.site == nil ? "Add its website to allow more than Ask." : nil]
                        .compactMap { $0 }.joined(separator: " "))
                }
                Section {
                    if !item.isKey {
                        TextField("Website", text: $site)
                            .keyboardType(.URL).textInputAutocapitalization(.never).autocorrectionDisabled()
                        TextField("Email or username", text: $username)
                            .textInputAutocapitalization(.never).autocorrectionDisabled()
                    }
                    TextField("When should bots use it?", text: $hint)
                    Button("Save details") {
                        run("Saved.") {
                            try await VaultClient.setDetails(
                                item,
                                username: trimmed(username) == (item.username ?? "") ? nil : trimmed(username),
                                hint: trimmed(hint) == (item.hint ?? "") ? nil : trimmed(hint),
                                site: siteChanged ? VaultItem.cleanSite(site) : nil)
                        }
                    }
                    .frame(minHeight: 44)
                    .disabled(busy || !changed || (siteChanged && VaultItem.cleanSite(site) == nil))
                } header: {
                    Text("Details")
                } footer: {
                    if siteChanged && VaultItem.cleanSite(site) == nil {
                        Text("Enter a website like example.com.")
                    } else if !item.isKey {
                        Text("Changing the website sets every bot back to Ask.")
                    }
                }
                Section {
                    VaultSecretField(title: "New \(word)", text: $value)
                    Button("Replace") {
                        run("Replaced.", after: { value = "" }) { try await VaultClient.replace(item, value: value) }
                    }
                    .frame(minHeight: 44)
                    .disabled(busy || value.isEmpty)
                } header: {
                    Text("Replace the \(word)")
                } footer: {
                    Text("You can replace it, but not view it.")
                }
                if item.savedName != nil {
                    Section("Remove") {
                        ACIHoldButton(title: "Hold to remove", danger: true, disabled: busy) {
                            run("Removed.", after: { dismiss() }) { try await VaultClient.remove(item) }
                        }
                    }
                } else if item.isKey {
                    Section("Remove") {
                        Button("Remove key") { isRemoveAsked = true }
                            .foregroundColor(Theme.statusError)
                            .frame(minHeight: 44)
                            .disabled(busy)
                    }
                }
            }
            .alert("Remove \(item.name)?", isPresented: $isRemoveAsked) {
                Button("Remove key", role: .destructive) {
                    run("Removed.", after: { dismiss() }) { try await VaultClient.remove(item) }
                }
                Button("Cancel", role: .cancel) {}
            } message: {
                Text("The bot won't get it again, and this can't be undone. A bot that already has it keeps it until its session ends. To be safe, also make a new key at the service that issued it.")
            }
            .scrollContentBackground(.hidden)
            .background(Color("BgPrimary").ignoresSafeArea())
            .navigationTitle(item.title)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .topBarTrailing) { Button("Done") { dismiss() } } }
        }
    }

    private func trimmed(_ text: String) -> String { text.trimmingCharacters(in: .whitespacesAndNewlines) }

    private func run(_ said: String, after: @escaping () -> Void = {}, _ work: @escaping () async throws -> Void) {
        busy = true
        error = nil
        done = nil
        Task {
            do {
                try await work()
                done = said
                after()
                onChanged()
            } catch {
                self.error = FriendlyErrorMessage.from(error)
            }
            busy = false
        }
    }
}

private struct VaultAddLoginSheet: View {
    let taken: Set<String>
    let onSaved: () -> Void
    @Environment(\.dismiss) private var dismiss
    @State private var site = ""
    @State private var username = ""
    @State private var password = ""
    @State private var hint = ""
    @State private var busy = false
    @State private var error: String? = nil
    /// The login saved but its details didn't: only the details are left to send.
    @State private var savedItem: VaultItem? = nil

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    TextField("Website, like example.com", text: $site)
                        .keyboardType(.URL).textInputAutocapitalization(.never).autocorrectionDisabled()
                        .disabled(savedItem != nil)
                    TextField("Email or username", text: $username)
                        .textInputAutocapitalization(.never).autocorrectionDisabled()
                    if savedItem == nil { VaultSecretField(title: "Password", text: $password) }
                } footer: {
                    Text("You can replace the password later, but not view it.")
                }
                Section {
                    TextField("When should bots use it? (optional)", text: $hint)
                } footer: {
                    Text("Bots ask you before using it. You can change that after it is saved.")
                }
                if let error { Text(error).font(.footnote).foregroundColor(Theme.statusError) }
            }
            .disabled(busy)
            .scrollContentBackground(.hidden)
            .background(Color("BgPrimary").ignoresSafeArea())
            .navigationTitle("New login")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .topBarLeading) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .topBarTrailing) {
                    Button(busy ? "Saving…" : "Save") { save() }
                        .disabled(busy || VaultItem.cleanSite(site) == nil || (password.isEmpty && savedItem == nil))
                }
            }
        }
    }

    private func save() {
        guard let at = VaultItem.cleanSite(site) else { return }
        busy = true
        error = nil
        Task {
            defer { busy = false }
            do {
                let item: VaultItem
                if let savedItem {
                    item = savedItem
                } else {
                    var name = at
                    var number = 2
                    while taken.contains(name) { name = "\(at)-\(number)"; number += 1 }
                    try await VaultClient.addLogin(name: name, site: at, password: password)
                    password = ""
                    item = VaultItem(id: "saved:\(name)", kind: "login", name: name, site: at)
                    savedItem = item
                    onSaved()
                }
                let user = username.trimmingCharacters(in: .whitespacesAndNewlines)
                let when = hint.trimmingCharacters(in: .whitespacesAndNewlines)
                if !user.isEmpty || !when.isEmpty {
                    try await VaultClient.setDetails(item, username: user.isEmpty ? nil : user, hint: when.isEmpty ? nil : when, site: nil)
                    onSaved()
                }
                dismiss()
            } catch {
                let line = FriendlyErrorMessage.from(error)
                self.error = savedItem == nil ? line : "The password is saved, but the other details aren't. \(line)"
            }
        }
    }
}

private struct VaultAddKeySheet: View {
    let items: [VaultItem]
    let onSaved: () -> Void
    @Environment(\.dismiss) private var dismiss
    @State private var bots: [AgentRecord]? = nil
    @State private var botsFailed = false
    @State private var botId = ""
    @State private var key = ""
    @State private var value = ""
    @State private var hint = ""
    @State private var busy = false
    @State private var isKeySaved = false
    @State private var error: String? = nil

    /// Saving under a name the bot already has would replace that key's value.
    private var isDuplicate: Bool {
        !isKeySaved && !busy && items.contains { item in
            item.isKey && item.savedName == nil && item.name == key && item.botList.contains { $0.botId == botId }
        }
    }

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    TextField("OPENAI_API_KEY", text: $key)
                        .font(.system(size: 15, design: .monospaced))
                        .textInputAutocapitalization(.characters).autocorrectionDisabled()
                        .accessibilityLabel("Name")
                        .disabled(isKeySaved)
                        .onChange(of: key) { _, typed in
                            let clean = String(typed.uppercased().map { $0.isASCII && ($0.isLetter || $0.isNumber) ? $0 : "_" }.prefix(64))
                            if clean != typed { key = clean }
                        }
                    if !isKeySaved { VaultSecretField(title: "Value", text: $value) }
                } footer: {
                    Text("You can replace it later, but not view it.")
                }
                Section {
                    TextField("When should bots use it? (optional)", text: $hint).disabled(isKeySaved)
                }
                Section {
                    if botsFailed {
                        VaultNote(text: "Couldn't load your bots.")
                        Button("Try again") { Task { await loadBots() } }.frame(minHeight: 44)
                    } else if let bots {
                        if bots.isEmpty {
                            VaultNote(text: "A key belongs to one bot. Make a bot first, then add the key.")
                        } else {
                            Picker("Bot", selection: $botId) {
                                Text("Pick a bot").tag("")
                                ForEach(bots) { Text($0.botDisplayName).tag($0.id) }
                            }
                            .disabled(isKeySaved)
                        }
                    } else {
                        VaultNote(text: "Loading your bots…")
                    }
                } footer: {
                    Text("The bot asks you before it is given the key.")
                }
                if isDuplicate {
                    Text("This bot already has a key with that name. Open it in the list to replace it.").font(.footnote).foregroundColor(Theme.statusError)
                }
                if let error { Text(error).font(.footnote).foregroundColor(Theme.statusError) }
            }
            .disabled(busy)
            .scrollContentBackground(.hidden)
            .background(Color("BgPrimary").ignoresSafeArea())
            .navigationTitle("New key")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .topBarLeading) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .topBarTrailing) {
                    Button(busy ? "Saving…" : isKeySaved ? "Set to Ask" : "Save") { save() }
                        .disabled(busy || isDuplicate || botId.isEmpty || key.isEmpty || (value.isEmpty && !isKeySaved))
                }
            }
            .task { await loadBots() }
        }
    }

    private func loadBots() async {
        botsFailed = false
        do {
            let all = try await AgentClient().listAgents().filter { $0.isBot }
            bots = all
            if all.count == 1 { botId = all[0].id }
        } catch {
            botsFailed = true
        }
    }

    private func save() {
        busy = true
        error = nil
        Task {
            defer { busy = false }
            do {
                if !isKeySaved {
                    let when = hint.trimmingCharacters(in: .whitespacesAndNewlines)
                    try await VaultClient.setBotKey(botId: botId, key: key, value: value, hint: when.isEmpty ? nil : when)
                    value = ""
                    isKeySaved = true
                    onSaved()
                }
                // A new key starts at Ask on the computer. A name that was
                // already there keeps its old rule, so set Ask here too.
                guard case .ready(let items) = await VaultClient.load(),
                      let item = items.first(where: { item in
                          item.isKey && item.savedName == nil && item.name == key && item.botList.contains { $0.botId == botId }
                      }) else { throw VaultError(message: "Try again.") }
                try await VaultClient.setRule(item, botId: botId, rule: .ask)
                onSaved()
                dismiss()
            } catch {
                let line = FriendlyErrorMessage.from(error)
                self.error = isKeySaved ? "The key is saved, but it isn't set to Ask yet. \(line)" : line
            }
        }
    }
}
