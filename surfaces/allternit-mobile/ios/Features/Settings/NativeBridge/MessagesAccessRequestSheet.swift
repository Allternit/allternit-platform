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
            List {
                Section {
                    header
                        .listRowBackground(Color.clear)
                        .listRowSeparator(.hidden)
                    chips
                        .listRowBackground(Color.clear)
                        .listRowSeparator(.hidden)
                }

                Section {
                    if model.conversations.isEmpty {
                        Text("No chats on this iPhone yet. Run the \(MessagesProvider.importShortcutName) shortcut, then come back.")
                            .font(.caption)
                            .foregroundColor(Color("TextSecondary"))
                    } else {
                        ForEach(model.conversations, id: \.id) { chat in
                            Toggle(isOn: Binding(
                                get: { picked.contains(chat.id) },
                                set: { on in if on { picked.insert(chat.id) } else { picked.remove(chat.id) } })) {
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(chat.title)
                                        .font(.subheadline)
                                        .foregroundColor(Color("TextPrimary"))
                                    if chat.isGroup {
                                        Text("Group")
                                            .font(.caption)
                                            .foregroundColor(Color("TextSecondary"))
                                    }
                                }
                            }
                            .tint(Color("AccentPrimary"))
                        }
                    }
                } header: {
                    Text("Chats it can read")
                } footer: {
                    if !model.conversations.isEmpty {
                        Text("Pick only the chats it needs. You can change this later on its page.")
                            .font(.caption)
                            .foregroundColor(Color("TextSecondary"))
                    }
                }

                if asksToSend {
                    Section("Sending") {
                        Toggle(isOn: $allowSend) {
                            VStack(alignment: .leading, spacing: 2) {
                                Text("Ask to send texts")
                                    .font(.subheadline)
                                    .foregroundColor(Color("TextPrimary"))
                                Text("Each text waits for you to tap Send.")
                                    .font(.caption)
                                    .foregroundColor(Color("TextSecondary"))
                            }
                        }
                        .tint(Color("AccentPrimary"))
                    }
                }
            }
            .listStyle(.plain)
            .scrollContentBackground(.hidden)
            .background(Color("BgPrimary").ignoresSafeArea())
            .safeAreaInset(edge: .bottom, spacing: 0) {
                buttons
                    .padding(EdgeInsets(top: 10, leading: 16, bottom: 10, trailing: 16))
                    .frame(maxWidth: .infinity)
                    .background(Color("BgPrimary"))
                    .overlay(alignment: .top) {
                        Rectangle().fill(Color("BorderSubtle")).frame(height: 1)
                    }
            }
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
            Text("\(MessagesWords.agentName(request.principal)) wants to use Messages")
                .font(.system(size: 20, weight: .semibold))
                .foregroundColor(Color("TextPrimary"))
                .fixedSize(horizontal: false, vertical: true)
            Text(MessagesWords.agentKind(request.principal)
                 + ((request.reason ?? "").isEmpty ? "" : " · It says: \u{201C}\(request.reason ?? "")\u{201D}"))
                .font(.subheadline)
                .foregroundColor(Color("TextSecondary"))
                .fixedSize(horizontal: false, vertical: true)
            Text(request.principal)
                .font(.system(size: 11).monospaced())
                .foregroundColor(Color("TextSecondary"))
                .textSelection(.enabled)
        }
    }

    /// The scopes as chips: one row when they fit, else stacked.
    private var chips: some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 8) { chipList; Spacer(minLength: 0) }
            VStack(alignment: .leading, spacing: 6) { chipList }
        }
    }

    private var chipList: some View {
        ForEach(request.scopes, id: \.self) { scope in
            HStack(spacing: 6) {
                Image(systemName: icon(scope))
                Text(MessagesWords.scope(scope))
            }
                .font(.system(size: 12.5))
                .foregroundColor(Color("TextPrimary"))
                .lineLimit(1)
                .fixedSize()
                .padding(.horizontal, 10)
                .padding(.vertical, 6)
                .background(Color("FillNeutral"), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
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
