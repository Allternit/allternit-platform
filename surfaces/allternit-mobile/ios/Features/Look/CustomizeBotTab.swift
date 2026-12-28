import SwiftUI

extension AgentRecord {
    /// The bot page's own colour (`botProfile.bannerColor`), when it has one.
    var botBannerColor: String? {
        config?["botProfile"]?.jObject?["bannerColor"]?.jString.flatMap(BotAccentPalette.normalize)
    }
}

/// Shows a change of the bot's name or colours at once and saves it when it rests. One that does
/// not reach the account is taken back, and says so.
@MainActor
final class BotIdentitySaver: ObservableObject {
    enum Field: String { case displayName, accentColor, bannerColor }

    /// Not on the account yet; shown over the saved bot. nil inside: back to the default.
    @Published private(set) var edits: [Field: String?] = [:]
    @Published private(set) var error: String?

    private let botId: String
    private var timer: Task<Void, Never>?

    init(botId: String) { self.botId = botId }

    func change(_ field: Field, to value: String?, saver: LookBotSaver) {
        edits.updateValue(value, forKey: field)
        error = nil
        timer?.cancel()
        timer = Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(600))
            guard !Task.isCancelled else { return }
            self?.flush(saver)
        }
    }

    func flush(_ saver: LookBotSaver) {
        timer?.cancel()
        timer = nil
        guard !edits.isEmpty else { return }
        saver.saveProfile { await self.send() }
    }

    private func send() async {
        let batch = edits
        guard !batch.isEmpty else { return }
        var failed = false
        do {
            let row = try await BotRow.read(botId)
            var profile = row.profile
            for (field, value) in batch { profile[field.rawValue] = value.map(JSONValue.string) }
            if profile[Field.displayName.rawValue] == nil {
                profile[Field.displayName.rawValue] = .string(AgentHubStore.shared.agent(withId: botId)?.botDisplayName ?? row.name)
            }
            var config = row.config
            config["botProfile"] = .object(profile)
            try await MeetAgentsAPI.update(id: botId, body: ["bot_profile": .object(profile), "config": .object(config)])
            _ = try? await AgentHubStore.shared.refreshAgent(id: botId)
        } catch {
            failed = true
        }
        // A newer choice made meanwhile stays, and is saved by its own timer.
        for (field, value) in batch where edits[field] == .some(value) { edits.removeValue(forKey: field) }
        if failed {
            let parts = [(Field.displayName, "name"), (Field.accentColor, "accent colour"), (Field.bannerColor, "banner colour")]
                .filter { batch.keys.contains($0.0) }.map { $0.1 }.joined(separator: " and ")
            let name = AgentHubStore.shared.agent(withId: botId)?.botDisplayName ?? "The bot"
            error = "\(name)’s \(parts) did not save to your account. What was there before is back. Try again."
            Haptics.error()
        }
    }
}

/// The bot as the account has it, with every field this app does not know.
private struct BotRow {
    let name: String
    let config: [String: JSONValue]
    let profile: [String: JSONValue]
    let avatar: [String: JSONValue]?

    @MainActor
    static func read(_ botId: String) async throws -> BotRow {
        let path = "agents/\(botId.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed) ?? botId)"
        let response = try await ConnectHTTP.call("GET", path)
        guard let row = response.at("agent") ?? (response.at("id") != nil ? response : nil) else { throw APIError.invalidResponse }
        let config = MeetAgentsAPI.object(row.at("config")) ?? [:]
        return BotRow(name: row.at("name")?.jString ?? "Bot", config: config,
                      profile: MeetAgentsAPI.object(row.at("bot_profile")) ?? MeetAgentsAPI.object(config["botProfile"]) ?? [:],
                      avatar: MeetAgentsAPI.object(config["avatar"]) ?? MeetAgentsAPI.object(row.at("avatar")))
    }
}

/// One bot (web BotTab.tsx): name, picture and colours save as they change; its wallpaper; the rest
/// is in the Edit bot form.
struct CustomizeBotTab: View {
    let botId: String
    let screen: LookScreen
    @ObservedObject var session: CustomizeSession

    @StateObject private var identity: BotIdentitySaver
    @ObservedObject private var hub = AgentHubStore.shared
    @ObservedObject private var auth = AuthManager.shared
    @State private var name: String?
    @State private var pictureOpen = false
    @State private var editOpen = false
    @FocusState private var typing: Bool

    init(botId: String, screen: LookScreen, session: CustomizeSession) {
        self.botId = botId
        self.screen = screen
        _session = ObservedObject(wrappedValue: session)
        _identity = StateObject(wrappedValue: BotIdentitySaver(botId: botId))
    }

    /// web `BANNER_SWATCHES` (lib/appearance/banner-colors.ts); projects offer the same ones.
    static let bannerColours: [(hex: String?, name: String)] = [
        ("#0EA5E9", "Sky"), ("#6366F1", "Indigo"), ("#A855F7", "Purple"), ("#D946EF", "Fuchsia"), ("#EC4899", "Pink"),
        ("#EF4444", "Red"), ("#F97316", "Orange"), ("#EAB308", "Gold"), ("#84CC16", "Lime"), ("#10B981", "Emerald"),
        ("#06B6D4", "Cyan"), ("#78716C", "Stone"), ("#64748B", "Slate"), ("#3B82F6", "Blue"), ("#14B8A6", "Teal"),
        ("#22A06B", "Green"), ("#D97706", "Amber"), ("#D97757", "Coral"), ("#E11D48", "Rose"), ("#7C3AED", "Violet"),
    ]

    private static let bannerOptions: [(hex: String?, name: String)] = {
        var all = bannerColours
        all.insert((hex: nil, name: "Default"), at: 0)
        return all
    }()

    var body: some View {
        List {
            Group {
                if let bot = hub.agent(withId: botId) {
                    if !auth.isSignedIn && !auth.isSkippingAuth {
                        Section { Text("Sign in to change this bot.").foregroundColor(Color("TextSecondary")) }
                    }
                    controls(bot).disabled(!auth.isSignedIn && !auth.isSkippingAuth)
                } else {
                    Section {
                        Text(hub.agents.isEmpty ? "Your bots are still loading." : "This bot is no longer in your list.")
                            .foregroundColor(Color("TextSecondary"))
                    }
                }
            }
            .customizeRows()
        }
        .customizeList()
        .scrollDismissesKeyboard(.interactively)
        .onAppear { session.reset = { reset() } }
        .onDisappear {
            applyName()
            identity.flush(session.saver)
        }
        .sheet(isPresented: $pictureOpen) { BotPictureSheet(botId: botId) }
        .sheet(isPresented: $editOpen) { EditBotSheet(botId: botId) }
    }

    @ViewBuilder
    private func controls(_ bot: AgentRecord) -> some View {
        let shownName = shown(.displayName, bot.botDisplayName) ?? bot.botDisplayName
        Section {
            HStack(spacing: 14) {
                BotAvatarView(bot: bot, size: 56)
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 0) {
                    TextField("Name your bot", text: Binding(get: { name ?? shownName }, set: { next in
                        guard next != (name ?? shownName) else { return }
                        name = next
                        let clean = next.trimmingCharacters(in: .whitespacesAndNewlines)
                        if clean.count >= 2 { identity.change(.displayName, to: clean, saver: session.saver) }
                    }))
                    .font(.body.weight(.semibold))
                    .textInputAutocapitalization(.words)
                    .autocorrectionDisabled()
                    .focused($typing)
                    .submitLabel(.done)
                    .onSubmit { applyName() }
                    .onChange(of: typing) { _, now in if !now { applyName() } }
                    .frame(minHeight: 44)
                    .accessibilityLabel("Bot name")
                    Button("Change picture") { pictureOpen = true }
                        .font(.subheadline)
                        .underline()
                        .foregroundColor(Color("TextSecondary"))
                        .buttonStyle(.borderless)
                        .frame(minHeight: 44)
                }
            }
        } footer: {
            VStack(alignment: .leading, spacing: 4) {
                if let name, name.trimmingCharacters(in: .whitespacesAndNewlines).count < 2 { Text("Use at least 2 characters.") }
                if let error = identity.error { Text(error).foregroundColor(Theme.statusError) }
            }
        }
        Section {
            BotAccentPicker(accent: shown(.accentColor, bot.botAccentColor) ?? BotAccentPalette.graphite) {
                identity.change(.accentColor, to: $0, saver: session.saver)
            }
        } header: {
            CustomizeHeader("Accent colour")
        }
        Section {
            LookSwatches(label: "Banner colour", value: shown(.bannerColor, bot.botBannerColor),
                         options: Self.bannerOptions) {
                identity.change(.bannerColor, to: $0, saver: session.saver)
            }
        } header: {
            CustomizeHeader("Banner colour")
        } footer: {
            Text("The colour of the bot’s own page. Default follows the accent colour.")
        }
        CustomizeScreenLook(screen: screen, session: session)
        Section {
            Button { editOpen = true } label: {
                HStack(spacing: 12) {
                    Image(systemName: "pencil").frame(width: 24)
                    Text("Handle, tagline, job and tools")
                    Spacer(minLength: 0)
                    Image(systemName: "chevron.right").font(.system(size: 12, weight: .semibold)).foregroundColor(Color("TextSecondary"))
                }
                .foregroundColor(Color("TextPrimary"))
                .frame(minHeight: 44)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
        }
    }

    /// A change on its way, else what the account has.
    private func shown(_ field: BotIdentitySaver.Field, _ saved: String?) -> String? {
        if let edit = identity.edits[field] { return edit }
        return saved
    }

    /// Typing is over: a name that is too short goes back to the saved one.
    private func applyName() {
        name = nil
    }

    /// The bot keeps its name and picture.
    private func reset() {
        guard auth.isSignedIn || auth.isSkippingAuth, hub.agent(withId: botId) != nil else { return }
        identity.change(.accentColor, to: BotAccentPalette.graphite, saver: session.saver)
        identity.change(.bannerColor, to: nil, saver: session.saver)
        CustomizeScreenLook.reset(screen, session)
    }
}

/// The look editor Create bot and Edit bot use, on its own. A bot keeps its picture until Done.
private struct BotPictureSheet: View {
    let botId: String

    @Environment(\.dismiss) private var dismiss
    @StateObject private var look = BotLookModel()
    @State private var loaded = false
    @State private var saving = false
    @State private var error: String?

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(spacing: 12) {
                    if let error = error ?? look.error {
                        Text(error).font(.footnote).foregroundColor(Theme.statusError)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                    if loaded {
                        BotLookEditor(model: look)
                    } else if error != nil {
                        Button("Try again") { Task { await load() } }.frame(minHeight: 44)
                    } else {
                        ProgressView().frame(maxWidth: .infinity, minHeight: 200)
                    }
                }
                .padding(16)
            }
            .background(Color("BgPrimary").ignoresSafeArea())
            .navigationTitle("Picture")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() }.disabled(saving) }
                ToolbarItem(placement: .confirmationAction) {
                    Button(saving ? "Saving…" : "Done") { save() }
                        .disabled(saving || look.busy || look.blocked || !loaded)
                }
            }
        }
        .lookSolid()
        .interactiveDismissDisabled(saving || look.busy)
        .task { await load() }
    }

    private func load() async {
        error = nil
        do {
            let row = try await BotRow.read(botId)
            look.configure(avatar: row.avatar.map(JSONValue.object),
                           accent: row.profile["accentColor"]?.jString ?? BotAccentPalette.graphite,
                           displayName: row.profile["displayName"]?.jString ?? row.name,
                           vendorId: row.profile["vendorPackId"]?.jString)
            loaded = true
        } catch {
            self.error = FriendlyErrorMessage.from(error)
        }
    }

    private func save() {
        guard look.dirty, let avatar = look.avatar else { return dismiss() }
        saving = true
        error = nil
        Task {
            defer { saving = false }
            do {
                var config = try await BotRow.read(botId).config
                config["avatar"] = avatar
                try await MeetAgentsAPI.update(id: botId, body: ["config": .object(config)])
                _ = try? await AgentHubStore.shared.refreshAgent(id: botId)
                dismiss()
            } catch {
                self.error = "The picture did not save. The bot keeps the one it has. Try again."
            }
        }
    }
}
