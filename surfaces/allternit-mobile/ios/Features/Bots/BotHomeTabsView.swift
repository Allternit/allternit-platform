import SwiftUI

/// The bot's Artifacts page: what the bot made in its chats (the library's
/// artifacts whose session belongs to this bot).
struct BotArtifactsList: View {
    let bot: AgentRecord
    @ObservedObject private var library = ArtifactLibraryStore.shared
    @State private var sessionIds: Set<String> = []
    @State private var isLoading = true
    @State private var error: String?
    @State private var selected: ArtifactRecord?

    private var artifacts: [SavedArtifact] {
        library.artifacts.filter { $0.sessionId.map(sessionIds.contains) ?? false }
    }

    var body: some View {
        BotDockList(title: "Artifacts") {
            if isLoading && artifacts.isEmpty {
                ProgressView().frame(maxWidth: .infinity)
            } else if let error, artifacts.isEmpty {
                FriendlyStateView(style: .error, icon: "exclamationmark.triangle", title: "Couldn't load artifacts",
                                  message: error, actionTitle: "Retry", action: { Task { await load() } })
            } else if artifacts.isEmpty {
                BotNameText("Artifacts \(bot.botDisplayName) makes in its chats show here.", size: 13, ink: "TextSecondary")
                    .font(.footnote)
                    .foregroundColor(Color("TextSecondary"))
            } else {
                ForEach(artifacts) { saved in
                    Button { selected = saved.record } label: {
                        HStack(spacing: 12) {
                            BotGlyphTile(systemImage: saved.record.isPreviewable ? "safari" : "doc.text", size: 28)
                            VStack(alignment: .leading, spacing: 2) {
                                Text(saved.record.title)
                                    .foregroundColor(Color("TextPrimary"))
                                    .lineLimit(1)
                                Text(saved.record.fileType.uppercased())
                                    .font(.caption)
                                    .foregroundColor(Color("TextSecondary"))
                            }
                        }
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                }
            }
        }
        .refreshable { await load() }
        .task { await load() }
        .sheet(item: $selected) { ArtifactDetailsView(artifact: $0) }
    }

    private func load() async {
        isLoading = true
        do {
            let sessions = try await AgentChatClient().listSessions()
            sessionIds = Set(sessions.filter { $0.agentId == bot.id }.map(\.id))
            error = nil
        } catch is CancellationError {
        } catch {
            // Nothing there yet is an empty list, not an error.
            self.error = botPageIsMissing(error) ? nil : FriendlyErrorMessage.from(error.localizedDescription)
        }
        // The list shows (or says it is empty) as soon as the sessions are in;
        // the library refresh fills it in behind.
        isLoading = false
        await library.refreshFromBackend()
    }
}
