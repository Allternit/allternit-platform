import SwiftUI

/// Settings > Device Access > Messages on your iPhone (plan I4).
/// Status, last sync, Sync now, where the messages are kept, the chats your
/// agents can read, each agent's access, access requests, and the shortcut
/// setup. No new tab: it is pushed from the Device Access page.
struct MessagesOnIPhoneView: View {
    @ObservedObject private var model = MessagesSettingsModel.shared
    @ObservedObject private var access = DeviceAccessStore.shared
    @Environment(\.scenePhase) private var scenePhase
    @State private var answering: MessageAccessRequest?

    var body: some View {
        DockingTitleList(title: "Messages",
                         description: "Your agents can read only the chats you pick here, and every text they want to send waits for you to tap Send on a full review screen.") {
            switch model.state {
            case .loading:
                Section { ProgressView().frame(maxWidth: .infinity).padding(.vertical, 12) }
            case .locked:
                Section {
                    Text("Unlock your iPhone to see your messages settings.")
                        .font(.subheadline)
                        .foregroundColor(Color("TextSecondary"))
                }
            case .failed(let message):
                Section {
                    Text(message)
                        .font(.subheadline)
                        .foregroundColor(Theme.statusError)
                    Button("Try again") { model.reload() }
                        .font(.subheadline)
                }
            case .notSetUp:
                statusSection
                Section {
                    Text("Set up in three steps")
                        .font(.subheadline.weight(.medium))
                        .foregroundColor(Color("TextPrimary"))
                    ForEach(Array(MessagesProvider.shared.availability().setupSteps.enumerated()), id: \.offset) { index, step in
                        Text("\(index + 1). \(step)")
                            .font(.caption)
                            .foregroundColor(Color("TextSecondary"))
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
                setupSection
            case .loaded:
                statusSection
                Section("Chats") {
                    NavigationLink {
                        MessagesSelectChatsView()
                    } label: {
                        SettingsRowLabel(title: "Chats your agents can read", systemImage: "text.bubble",
                                         value: "\(model.sharedConversations.count) of \(model.conversations.count)")
                    }
                }
                agentsSection
                setupSection
            }
        }
        .onAppear { model.reload() }
        .onChange(of: scenePhase) { _, phase in if phase == .active { model.reload() } }
        .sheet(item: $answering) { request in
            MessagesAccessRequestSheet(request: request)
        }
    }

    // MARK: Status

    private var switchOn: Bool { access.enabled[.messages] == true }

    private var statusSection: some View {
        Section {
            Toggle(isOn: Binding(
                get: { access.enabled[.messages] == true },
                set: { on in Task { await access.setEnabled(.messages, on) } }
            )) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Messages access")
                        .font(.subheadline)
                        .foregroundColor(Color("TextPrimary"))
                    Text(switchOn
                         ? "Agents you allow can use the chats you pick, while the app is open."
                         : "Off. No agent can read or send texts.")
                        .font(.caption)
                        .foregroundColor(Color("TextSecondary"))
                }
            }
            .tint(Color("AccentPrimary"))

            HStack(spacing: 10) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Last sync")
                        .font(.subheadline)
                        .foregroundColor(Color("TextPrimary"))
                    Text(syncDetail)
                        .font(.caption)
                        .foregroundColor(Color("TextSecondary"))
                }
                Spacer(minLength: 8)
                Button("Sync now") { model.syncNow() }
                    .buttonStyle(SettingsQuietButtonStyle())
                    .accessibilityHint("Runs the \(MessagesProvider.importShortcutName) shortcut")
            }
            if let note = model.syncNote {
                Text(note)
                    .font(.caption)
                    .foregroundColor(Color("TextSecondary"))
                    .fixedSize(horizontal: false, vertical: true)
            }

            if case .loaded = model.state {
                ForEach(model.requests, id: \.principal) { request in
                    HStack(spacing: 10) {
                        VStack(alignment: .leading, spacing: 2) {
                            Text("\(MessagesWords.agentName(request.principal)) asks for access")
                                .font(.subheadline)
                                .foregroundColor(Color("TextPrimary"))
                            Text(request.scopes.map(MessagesWords.scope).joined(separator: " · "))
                                .font(.caption)
                                .foregroundColor(Color("TextSecondary"))
                        }
                        Spacer(minLength: 8)
                        Button("Review") { answering = request }
                            .buttonStyle(SettingsQuietButtonStyle())
                    }
                    .listRowBackground(Color("FillNeutral"))
                }
            }
        }
    }

    private var syncDetail: String {
        let when = MessagesWords.lastSync(model.lastSyncedAt)
        guard model.lastSyncedAt != nil else { return "Never synced." }
        let stale = MessageFreshness(lastSyncedAt: model.lastSyncedAt, now: Date()).stale
        let how = model.syncMode == .automation ? "automatically" : "by hand"
        return "\(when.prefix(1).uppercased() + when.dropFirst()), \(how)." + (stale ? " Agents are told this may be out of date." : "")
    }

    // MARK: Agents and setup

    @ViewBuilder
    private var agentsSection: some View {
        if model.agents.isEmpty {
            Section {
            } header: {
                Text("Agents")
            } footer: {
                Text("No agent can read your messages yet. When an agent or app asks, you'll see it here and choose its chats.")
                    .font(.caption)
                    .foregroundColor(Color("TextSecondary"))
            }
        } else {
            Section("Agents") {
                ForEach(model.agents, id: \.principal) { grant in
                    NavigationLink {
                        MessagesAgentView(principal: grant.principal)
                    } label: {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(MessagesWords.agentName(grant.principal))
                                .font(.subheadline)
                                .foregroundColor(Color("TextPrimary"))
                            Text(agentSummary(grant))
                                .font(.caption)
                                .foregroundColor(Color("TextSecondary"))
                        }
                    }
                }
            }
        }
    }

    private func agentSummary(_ grant: MessageGrant) -> String {
        if grant.revoked { return "No access" }
        let chats = model.readableIds(for: grant).count
        let base = "\(chats) chat\(chats == 1 ? "" : "s")"
        return grant.canSend ? "\(base) · can ask to send texts" : "\(base) · read only"
    }

    private var setupSection: some View {
        Section {
            NavigationLink {
                MessagesShortcutSetupView()
            } label: {
                SettingsRowLabel(title: "Shortcuts and automation", systemImage: "bolt")
            }
        } header: {
            Text("Setup")
        } footer: {
            Text("Stored only on this iPhone, sealed with a key that never leaves it and is not in backups. Allternit's servers never keep your messages. Agents get only the chats you allowed, while the app is open.")
                .font(.caption)
                .foregroundColor(Color("TextSecondary"))
        }
    }
}

/// Select Chats: every imported chat with a switch. Unsharing a chat takes it
/// away from every agent at once.
struct MessagesSelectChatsView: View {
    @ObservedObject private var model = MessagesSettingsModel.shared
    @State private var query = ""

    var body: some View {
        PhoneSettingsPage(title: "Chats your agents can read") {
            SettingsDescription(text: "Turn on the chats agents may use. Then choose, for each agent, which of these it can read.")

            if model.conversations.isEmpty {
                SettingsDescription(text: "No chats yet. Run the \(MessagesProvider.importShortcutName) shortcut to bring in your messages.")
            } else {
                TextField("Search chats", text: $query)
                    .textFieldStyle(.roundedBorder)
                    .padding(.bottom, 12)
                HStack {
                    Button("Turn all off") { model.setAllShared(false) }
                        .buttonStyle(SettingsQuietButtonStyle())
                        .disabled(model.sharedConversations.isEmpty)
                    Spacer()
                }
                .padding(.bottom, 12)
                SettingsCardBox {
                    ForEach(filtered, id: \.id) { chat in
                        SettingsLabeledRow(title: chat.title, detail: detail(chat)) {
                            Toggle(chat.title, isOn: Binding(
                                get: { chat.shared },
                                set: { model.setShared(chat.id, $0) }))
                                .labelsHidden()
                                .tint(Color("BrandAccent"))
                        }
                    }
                }
            }
        }
        .onAppear { model.reload() }
    }

    private var filtered: [StoredConversation] {
        let q = query.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !q.isEmpty else { return model.conversations }
        return model.conversations.filter { $0.title.lowercased().contains(q) }
    }

    private func detail(_ chat: StoredConversation) -> String {
        var parts: [String] = []
        if chat.isGroup { parts.append("Group") }
        parts.append(chat.service == .sms ? "SMS" : "iMessage")
        parts.append("\(chat.messageCount) message\(chat.messageCount == 1 ? "" : "s")")
        if !chat.isContact { parts.append("not in contacts") }
        return parts.joined(separator: " · ")
    }
}

extension MessageAccessRequest: Identifiable {
    var id: String { principal }
}

#if DEBUG
import UIKit

/// Debug only: opens one Native Bridge Messages screen with fixtures, for
/// Simulator screenshots (`-nb-gallery <page>`, add `-nb-gallery-dark` for
/// dark). Pages: messages, chats, agent, shortcuts, access, review.
/// Seeds the Simulator's own message store with three made-up chats, one
/// allowed agent and one access request the first time it runs.
@MainActor enum MessagesBridgeGallery {
    private static var window: UIWindow?
    static let agent = "bot:errand"

    static func installIfRequested() {
        let args = ProcessInfo.processInfo.arguments
        guard let i = args.firstIndex(of: "-nb-gallery"), i + 1 < args.count else { return }
        let page = args[i + 1]
        let dark = args.contains("-nb-gallery-dark")
        seed()
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.8) {
            guard let scene = UIApplication.shared.connectedScenes.compactMap({ $0 as? UIWindowScene }).first else { return }
            let w = UIWindow(windowScene: scene)
            w.windowLevel = .alert + 1
            w.overrideUserInterfaceStyle = dark ? .dark : .light
            w.rootViewController = UIHostingController(rootView: MessagesBridgeGalleryPage(page: page))
            w.makeKeyAndVisible()
            window = w
        }
    }

    private static func seed() {
        Task { await DeviceAccessStore.shared.setEnabled(.messages, true) }
        let store = MessageStore.shared
        if (try? store.conversations(sharedOnly: false).isEmpty) == false { return }
        let now = Date()
        func iso(_ minutesAgo: Double) -> String {
            ISO8601DateFormatter().string(from: now.addingTimeInterval(-minutesAgo * 60))
        }
        let rows: [[String: Any]] = [
            ["id": "g1", "conversation": "+15555550101", "conversation_title": "Mom", "date": iso(240), "from_me": false,
             "sender": "+15555550101", "body": "Are you coming Sunday?", "is_contact": true],
            ["id": "g2", "conversation": "+15555550101", "conversation_title": "Mom", "date": iso(200), "from_me": true,
             "body": "Yes, around 2."],
            ["id": "g3", "conversation": "+15555550142", "conversation_title": "Sam Rivera", "date": iso(90), "from_me": false,
             "sender": "+15555550142", "body": "Can you send the invoice when you get a chance?", "is_contact": true],
            ["id": "g4", "conversation": "chat-weekend", "conversation_title": "Weekend crew", "is_group": true, "date": iso(30),
             "from_me": false, "sender": "+15555550177", "body": "Lake on Saturday?", "is_contact": true],
        ]
        guard let data = try? JSONSerialization.data(withJSONObject: ["version": 1, "mode": "manual", "messages": rows]) else { return }
        _ = try? MessageImporter(store: store).importPayload(data, mode: .manual)
        guard let chats = try? store.conversations(sharedOnly: false) else { return }
        let oneToOne = chats.filter { !$0.isGroup }.map(\.id)
        try? store.setShared(Set(oneToOne), true)
        try? store.saveGrant(MessageGrant(principal: agent, canRead: true, canSend: true, canAttachments: false,
                                          conversationIds: oneToOne, updatedAt: now, revoked: false))
        try? store.addAccessRequest(MessageAccessRequest(principal: "mcp:claude-desktop",
                                                         scopes: ["messages:read", "messages:send"],
                                                         reason: "Answer texts about the move", requestedAt: now))
        MessagesActivityLog.shared.record(principal: agent, kind: .accessAllowed(chats: oneToOne.count, canSend: true))
    }

    static var textHold: InboxItem {
        // The seeded "Sam Rivera" chat, so the review sheet shows its earlier texts.
        let samId = (try? MessageStore.shared.conversations(sharedOnly: false))?
            .first(where: { $0.title == "Sam Rivera" })?.id ?? "c_demo"
        let expires = ISO8601DateFormatter().string(from: Date().addingTimeInterval(9 * 60))
        let json = """
        {"id":"text:tx1","kind":"approval","botId":"errand","botName":"Errand bot","threadId":"t1",
         "summary":"Errand bot wants to text Sam Rivera","at":"2026-12-05T15:00:00Z",
         "primary":{"action":"open","label":"Review"},"actions":["open","deny"],"subkind":"text_send",
         "approveInline":false,"payloadHash":"sha256:demo","expiresAt":"\(expires)",
         "provenance":{"tainted":true,"source":"messages"},
         "detail":{"textSend":{"jobId":"job1","principal":"bot:errand","conversationId":"\(samId)",
          "conversationTitle":"Sam Rivera","isGroup":false,"channel":"imessage",
          "text":"Hi Sam, the invoice is attached in your email. Thanks for your patience!",
          "payloadHash":"sha256:demo","expiresAt":"\(expires)"}}}
        """
        return try! JSONDecoder().decode(InboxItem.self, from: Data(json.utf8))
    }
}

private struct MessagesBridgeGalleryPage: View {
    let page: String
    @ObservedObject private var model = MessagesSettingsModel.shared

    var body: some View {
        switch page {
        case "review":
            NavigationStack {
                TextSendReviewView(item: MessagesBridgeGallery.textHold,
                                   source: TextSendSource(approve: { _, _ in }, deny: { _ in }))
                .background(Color("BgPrimary").ignoresSafeArea())
                .navigationTitle("Review text")
                .navigationBarTitleDisplayMode(.inline)
            }
        case "access":
            if let request = model.requests.first {
                MessagesAccessRequestSheet(request: request)
            } else {
                Text("No access request").onAppear { model.reload() }
            }
        default:
            NavigationStack {
                switch page {
                case "chats": MessagesSelectChatsView()
                case "agent": MessagesAgentView(principal: MessagesBridgeGallery.agent)
                case "shortcuts": MessagesShortcutSetupView()
                default: MessagesOnIPhoneView()
                }
            }
            .background(Color("BgPrimary").ignoresSafeArea())
        }
    }
}
#endif
