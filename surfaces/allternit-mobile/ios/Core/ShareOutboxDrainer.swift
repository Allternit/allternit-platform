import Foundation

/// Sends what the share extension left in `OutboxStore` (plan step I7).
/// Runs on launch and every foreground (`AppDelegate`). Files go through
/// `AgentChatClient.upload` first, then one `BotModeClient.sendUserMessage`
/// carries the note, the text or link and the uploaded file links. An item is
/// removed only after the send succeeds; any failure leaves it for the next
/// run.
@MainActor
final class ShareOutboxDrainer {
    static let shared = ShareOutboxDrainer()

    private var draining = false
    private let chat: AgentChatClient
    private let bots: BotModeClient
    private let agents: AgentClient

    init(chat: AgentChatClient = AgentChatClient(),
         bots: BotModeClient = .shared,
         agents: AgentClient = AgentClient()) {
        self.chat = chat
        self.bots = bots
        self.agents = agents
    }

    func drain() async {
        guard !draining else { return }
        draining = true
        defer { draining = false }

        async let appShares: Void = drainAppShares()
        // Record each bot's model provider for the share sheet's consent text
        // (the snapshot does not carry it). Best effort.
        var records: [String: AgentRecord] = [:]
        if let all = try? await agents.listAgents() {
            records = Dictionary(all.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
            var providers = OutboxStore.botProviders
            for r in all where r.isBot && !r.provider.isEmpty { providers[r.id] = r.provider }
            OutboxStore.botProviders = providers
        }

        // "Add delivery order" items go to the delivery workspace, never to a bot.
        await DeliveryIntakeDrain.refreshAccess()
        await DeliveryIntakeDrain.drain(OutboxStore.pending())
        await DeliveryLocationService.shared.refresh()

        for var item in OutboxStore.pending() where item.delivery != true && item.appTarget == nil {
            if await send(&item, records: records) {
                OutboxStore.remove(item)
            } else {
                item.attempts += 1
                OutboxStore.save(item)
            }
        }
        await appShares
    }

    private func drainAppShares() async {
        struct Destinations: Decodable { let apps: [OutboxStore.AppTarget] }
        guard let token = await ArtifactsV2Client.bearerToken() else { OutboxStore.targets = []; return }
        let base = AppConfig.cloudAPIBaseURL.appendingPathComponent("api/v2")
        var request = URLRequest(url: base.appendingPathComponent("app-captures"))
        request.setValue("Bearer " + token, forHTTPHeaderField: "Authorization")
        request.timeoutInterval = 12
        do {
            let (data, response) = try await URLSession.shared.data(for: request)
            guard (response as? HTTPURLResponse)?.statusCode == 200 else { OutboxStore.targets = []; return }
            let targets = try JSONDecoder().decode(Destinations.self, from: data).apps
            OutboxStore.targets = targets
            for item in OutboxStore.pending() {
                guard let target = item.appTarget, targets.contains(target), item.files.count <= 1 else { continue }
                var payload: [String: Any] = ["request": item.id, "version": target.version,
                    "url": item.url ?? "", "text": item.text ?? "", "note": item.note ?? ""]
                if let file = item.files.first {
                    guard let path = OutboxStore.fileURL(file), let bytes = try? Data(contentsOf: path) else { continue }
                    payload["attachment"] = ["mime": file.mediaType, "data": bytes.base64EncodedString()]
                }
                var post = request
                post.url = base.appendingPathComponent("artifact-runtime").appendingPathComponent(target.id).appendingPathComponent("capture")
                post.httpMethod = "POST"
                post.setValue("application/json", forHTTPHeaderField: "Content-Type")
                post.httpBody = try JSONSerialization.data(withJSONObject: payload)
                if let (_, reply) = try? await URLSession.shared.data(for: post),
                   (reply as? HTTPURLResponse)?.statusCode == 200 { OutboxStore.remove(item) }
            }
        } catch { /* Preserve offline shares for the next foreground event. */ }
    }

    /// True once the message is accepted. Uploaded links are written back to
    /// the item so a retry does not upload twice.
    private func send(_ item: inout OutboxStore.Item, records: [String: AgentRecord]) async -> Bool {
        do {
            guard let sessionId = try await sessionId(for: item.botId, records: records) else { return false }
            for i in item.files.indices where item.files[i].uploadedURL == nil {
                guard let url = OutboxStore.fileURL(item.files[i]),
                      let data = try? Data(contentsOf: url) else { return false }
                let up = try await chat.upload(
                    name: item.files[i].name,
                    mediaType: item.files[i].mediaType,
                    dataBase64: data.base64EncodedString()
                )
                item.files[i].uploadedURL = up.url
                OutboxStore.save(item)
            }
            try await bots.sendUserMessage(sessionId: sessionId, text: Self.message(for: item))
            return true
        } catch {
            return false
        }
    }

    private func sessionId(for botId: String, records: [String: AgentRecord]) async throws -> String? {
        let store = BotModeStore.shared
        if let known = store.canonicalChatIds[botId] { return known }
        guard let record = records[botId] else { return nil }
        return try await store.mainChatSessionId(for: record)
    }

    /// The note first, then the shared text or link, then one link per file.
    static func message(for item: OutboxStore.Item) -> String {
        var parts: [String] = []
        if let n = item.note?.trimmingCharacters(in: .whitespacesAndNewlines), !n.isEmpty { parts.append(n) }
        if let t = item.text, !t.isEmpty { parts.append(t) }
        if let u = item.url, !u.isEmpty { parts.append(u) }
        for f in item.files {
            if let u = f.uploadedURL { parts.append("[\(f.name)](\(u))") }
        }
        return parts.joined(separator: "\n\n")
    }
}
