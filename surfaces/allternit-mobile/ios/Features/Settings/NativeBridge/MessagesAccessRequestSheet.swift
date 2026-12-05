import SwiftUI

/// "Grant messages access" (`device.messages.access.request`, contract §5.2):
/// an agent or outside app (Claude Desktop, ChatGPT, a runtime) asks to read
/// Messages. The owner picks the chats on this iPhone and taps Allow, or
/// Don't Allow. Nothing is granted by the request itself (D4).
struct MessagesAccessRequestSheet: View {
    let request: MessageAccessRequest

    @ObservedObject private var model = MessagesSettingsModel.shared
    @Environment(\.dismiss) private var dismiss
    @State private var picked: Set<String> = []
    @State private var allowSend = false

    private var asksToSend: Bool { request.scopes.contains("messages:send") }

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    header
                    SettingsSectionHeading(text: "It asks to")
                    SettingsCardBox {
                        ForEach(request.scopes, id: \.self) { scope in
                            Label(MessagesWords.scope(scope), systemImage: icon(scope))
                                .font(.system(size: 14))
                                .foregroundColor(Color("TextPrimary"))
                        }
                    }
                    if let reason = request.reason, !reason.isEmpty {
                        SettingsDescription(text: "It says: \u{201C}\(reason)\u{201D}")
                    }

                    SettingsSectionHeading(text: "Chats it can read")
                    chatPicker

                    if asksToSend {
                        SettingsCardBox {
                            SettingsSwitchRow(title: "Send texts (asks you every time)",
                                              detail: "It can write texts to these chats. Each one waits for you to tap Send.",
                                              isOn: $allowSend)
                        }
                    }

                    buttons
                }
                .padding(EdgeInsets(top: 8, leading: 16, bottom: 32, trailing: 16))
            }
            .background(Color("BgPrimary").ignoresSafeArea())
            .navigationTitle("Messages access")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .topBarTrailing) { Button("Later") { dismiss() } }
            }
        }
        .presentationDetents([.large])
        .onAppear { model.reload() }
    }

    private var header: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(MessagesWords.agentKind(request.principal).uppercased())
                .font(.system(size: 11, weight: .semibold))
                .foregroundColor(Color("TextSecondary"))
            Text("\(MessagesWords.agentName(request.principal)) wants to use Messages on your iPhone")
                .font(.system(size: 20, weight: .semibold))
                .foregroundColor(Color("TextPrimary"))
                .fixedSize(horizontal: false, vertical: true)
            Text(request.principal)
                .font(.system(size: 12).monospaced())
                .foregroundColor(Color("TextSecondary"))
                .textSelection(.enabled)
        }
        .padding(.bottom, 4)
    }

    @ViewBuilder
    private var chatPicker: some View {
        if model.conversations.isEmpty {
            SettingsDescription(text: "No chats on this iPhone yet. Run the \(MessagesProvider.importShortcutName) shortcut, then come back.")
        } else {
            SettingsDescription(text: "Pick only the chats it needs. You can change this later on its page.")
            SettingsCardBox {
                ForEach(model.conversations, id: \.id) { chat in
                    SettingsLabeledRow(title: chat.title, detail: chat.isGroup ? "Group" : nil) {
                        Toggle(chat.title, isOn: Binding(
                            get: { picked.contains(chat.id) },
                            set: { on in if on { picked.insert(chat.id) } else { picked.remove(chat.id) } }))
                            .labelsHidden()
                            .tint(Color("BrandAccent"))
                    }
                }
            }
        }
    }

    private var buttons: some View {
        HStack(spacing: 10) {
            Button {
                model.deny(request)
                dismiss()
            } label: {
                Text("Don't Allow")
                    .font(.system(size: 15, weight: .semibold))
                    .frame(maxWidth: .infinity, minHeight: 44)
                    .foregroundColor(Color("TextPrimary"))
                    .background(Color("FillNeutral"), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
                    .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).stroke(Color("BorderSubtle")))
            }
            .buttonStyle(.plain)
            Button {
                model.allow(request, chats: picked, canSend: allowSend)
                dismiss()
            } label: {
                Text(picked.isEmpty ? "Pick chats to allow" : "Allow \(picked.count) chat\(picked.count == 1 ? "" : "s")")
                    .font(.system(size: 15, weight: .semibold))
                    .frame(maxWidth: .infinity, minHeight: 44)
                    .foregroundColor(Color("BgPrimary"))
                    .background(Color("TextPrimary").opacity(picked.isEmpty ? 0.28 : 1),
                                in: RoundedRectangle(cornerRadius: 12, style: .continuous))
            }
            .buttonStyle(.plain)
            .disabled(picked.isEmpty)
        }
        .padding(.top, 8)
    }

    private func icon(_ scope: String) -> String {
        switch scope {
        case "messages:send": return "paperplane"
        case "messages:draft": return "square.and.pencil"
        case "messages:attachments": return "paperclip"
        default: return "text.bubble"
        }
    }
}
