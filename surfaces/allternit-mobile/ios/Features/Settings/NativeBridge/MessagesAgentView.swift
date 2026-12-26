import SwiftUI

/// One agent's Messages access on this iPhone (plan I4, I5): which chats it
/// can read, "Send texts (asks you every time)", Revoke, and Recent Activity.
/// "Send without asking" is shown off, with the reason.
struct MessagesAgentView: View {
    let principal: String

    @ObservedObject private var model = MessagesSettingsModel.shared
    @ObservedObject private var activity = MessagesActivityLog.shared
    @State private var confirmRevoke = false

    private var grant: MessageGrant? { model.grant(for: principal) }

    var body: some View {
        PhoneSettingsPage(title: MessagesWords.agentName(principal), barSubtitle: MessagesWords.agentKind(principal)) {
            SettingsDescription(text: grant?.revoked == true
                                ? "This agent cannot read or send texts. Turn on a chat below to allow it again."
                                : "This agent can read only the chats turned on here. It sees nothing else on your iPhone.")

            SettingsSectionHeading(text: "Chats it can read")
            chatsCard

            SettingsSectionHeading(text: "Texts")
            sendCard

            SettingsSectionHeading(text: "Recent activity")
            MessagesActivityList(entries: activity.entries(for: principal), limit: 8)

            if grant?.revoked != true {
                Button(role: .destructive) { confirmRevoke = true } label: {
                    Text("Revoke access")
                        .font(.system(size: 15, weight: .medium))
                        .frame(maxWidth: .infinity, minHeight: 44)
                }
                .buttonStyle(.bordered)
                .tint(.red)
                .padding(.top, 8)
                .confirmationDialog("Revoke access for \(MessagesWords.agentName(principal))?", isPresented: $confirmRevoke,
                                    titleVisibility: .visible) {
                    Button("Revoke", role: .destructive) { model.revoke(principal) }
                } message: {
                    Text("It stops reading your chats and cannot ask to send texts. Texts already waiting for you can still be declined.")
                }
            }
        }
        .onAppear { model.reload() }
    }

    @ViewBuilder
    private var chatsCard: some View {
        if model.conversations.isEmpty {
            SettingsDescription(text: "No chats yet. Run the \(MessagesProvider.importShortcutName) shortcut first.")
        } else {
            let readable = grant.map(model.readableIds(for:)) ?? []
            SettingsCardBox {
                ForEach(model.conversations, id: \.id) { chat in
                    SettingsLabeledRow(title: chat.title, detail: chat.shared ? nil : "Not shared yet. Turning it on shares it.") {
                        Toggle(chat.title, isOn: Binding(
                            get: { readable.contains(chat.id) },
                            set: { model.setChat(chat.id, allowed: $0, for: principal) }))
                            .labelsHidden()
                            .tint(Color("BrandAccent"))
                    }
                }
            }
        }
    }

    private var sendCard: some View {
        SettingsCardBox {
            SettingsLabeledRow(title: "Send texts (asks you every time)",
                               detail: principal.hasPrefix("workflow:")
                                   ? "This task can text the chats you picked, and numbers you type into it. Nothing goes out until you say yes to it on the full review screen."
                                   : "The agent can write a text to a chat it can read. Nothing is sent until you tap Send on the full review screen.") {
                Toggle("Send texts (asks you every time)", isOn: Binding(
                    get: { grant?.canSend == true && grant?.revoked != true },
                    set: { model.setCanSend($0, for: principal) }))
                    .labelsHidden()
                    .tint(Color("BrandAccent"))
                    .disabled(grant == nil || grant?.revoked == true || grant?.canRead != true)
            }
            SettingsLabeledRow(title: "Send without asking",
                               detail: "Not available. A text goes out only after you read the exact recipient and words and tap Send.") {
                Toggle("Send without asking", isOn: .constant(false))
                    .labelsHidden()
                    .disabled(true)
            }
        }
    }
}

/// Recent activity rows (metadata only: what happened and when, never text).
struct MessagesActivityList: View {
    let entries: [MessagesActivityLog.Entry]
    var limit: Int? = nil

    var body: some View {
        if entries.isEmpty {
            SettingsDescription(text: "Nothing yet.")
        } else {
            SettingsCardBox {
                ForEach(shown) { entry in
                    SettingsLabeledRow(title: entry.title, detail: entry.detail) {
                        Text(entry.at, style: .relative)
                            .font(.system(size: 12))
                            .foregroundColor(Color("TextSecondary"))
                    }
                }
                if let limit, entries.count > limit {
                    NavigationLink {
                        PhoneSettingsPage(title: "Recent activity") {
                            MessagesActivityList(entries: entries)
                        }
                    } label: {
                        Text("Show all \(entries.count)")
                            .font(.system(size: 14, weight: .medium))
                            .foregroundColor(Color("TextPrimary"))
                    }
                    .buttonStyle(SettingsQuietButtonStyle())
                }
            }
        }
    }

    private var shown: [MessagesActivityLog.Entry] {
        guard let limit else { return entries }
        return Array(entries.prefix(limit))
    }
}
