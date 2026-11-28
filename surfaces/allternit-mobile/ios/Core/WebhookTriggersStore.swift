import SwiftUI

/// Webhook triggers state: the org's trigger list backing the Webhooks
/// settings panel and the bot detail's read-only card.
///
/// Data source: `GET /api/v1/webhook-triggers` on allternit-api
/// (WebhookTriggersClient; cmd/allternit-api/src/webhook_trigger_routes.rs).
/// On failure the store keeps whatever it last had and exposes `loadError`
/// so views render an error state instead of spinning forever
/// (CronJobStore/ProjectStore convention). Delivery logs are cached
/// per trigger and fetched on demand when a row expands.
@MainActor
final class WebhookTriggersStore: ObservableObject {
    static let shared = WebhookTriggersStore()

    @Published private(set) var triggers: [WebhookTrigger] = []
    @Published private(set) var isLoading = false
    @Published private(set) var loadError: String? = nil
    /// True once a list load succeeded; routine rows offer "Set up" only then (no blind duplicates).
    @Published private(set) var hasLoaded = false

    /// Delivery logs keyed by trigger id — populated on row expansion
    /// (`refreshDeliveries`), evicted with their trigger on delete.
    @Published private(set) var deliveries: [String: [WebhookTriggerDelivery]] = [:]
    /// Trigger ids whose deliveries request is in flight.
    @Published private(set) var loadingDeliveries: Set<String> = []

    private let client: WebhookTriggersClient
    private var fetchTask: Task<Void, Never>? = nil

    init(client: WebhookTriggersClient = WebhookTriggersClient()) {
        self.client = client
    }

    func trigger(withId id: String) -> WebhookTrigger? {
        triggers.first { $0.id == id }
    }

    /// Triggers targeting one bot — the bot detail card's "N triggers wake
    /// this bot" (BotHomeView.tsx `WebhooksCard` parity).
    func triggers(forBotId botId: String) -> [WebhookTrigger] {
        triggers.filter { $0.targetBotId == botId }
    }

    // MARK: - Fetch

    /// Fetches the trigger list once per launch unless forced; concurrent
    /// callers share the in-flight request (CronJobStore's
    /// `fetchJobsIfNeeded` pattern).
    func fetchTriggersIfNeeded(force: Bool = false) {
        guard force || triggers.isEmpty, fetchTask == nil else { return }
        isLoading = true
        loadError = nil
        fetchTask = Task { [weak self] in
            guard let self else { return }
            defer {
                self.isLoading = false
                self.fetchTask = nil
            }
            do {
                self.triggers = try await self.client.listTriggers()
                self.hasLoaded = true
            } catch is CancellationError {
                // View went away mid-flight — keep current state.
            } catch {
                self.loadError = error.localizedDescription
            }
        }
    }

    /// Unconditional refresh (pull-to-refresh, post-mutation resync).
    func refresh() async {
        loadError = nil
        do {
            triggers = try await client.listTriggers()
            hasLoaded = true
        } catch is CancellationError {
            // View went away mid-flight — keep current state.
        } catch {
            loadError = error.localizedDescription
        }
    }

    // MARK: - Mutations

    /// Creates a trigger and prepends it locally (the list is newest-first).
    /// The server generates the signing secret; it is never returned.
    @discardableResult
    func createTrigger(name: String, targetBotId: String) async throws -> WebhookTrigger {
        let trigger = try await client.createTrigger(name: name, targetBotId: targetBotId)
        triggers.insert(trigger, at: 0)
        return trigger
    }

    /// Creates a trigger with source, events and mode; returns it with the secret (shown once).
    func createTrigger(_ body: CreateWebhookTriggerBody) async throws -> (trigger: WebhookTrigger, secret: String?) {
        let made = try await client.createTrigger(body)
        triggers.insert(made.trigger, at: 0)
        return (made.trigger, made.secret)
    }

    /// Gives a trigger its internet address (webhook-api.ts `createWebhookAddress`):
    /// cloud-api makes a route, then the trigger stores `route_id` + `public_url`.
    func makeAddress(for trigger: WebhookTrigger) async throws -> WebhookTrigger {
        guard let runtimeId = EnvironmentStore.shared.pairedRuntimeId, !runtimeId.isEmpty else {
            throw WebhookAddressError.message("Sign in to your Allternit account on this computer to get a public address.")
        }
        struct Route: Decodable { let id: String; let url: String }
        let api = APIClient.shared
        let url = AppConfig.cloudAPIBaseURL.appendingPathComponent("api/v1/channel-inbound-routes")
        var request = try await api.authorizedRequest(url: url, method: "POST")
        request.httpBody = try JSONSerialization.data(withJSONObject: [
            "runtimeId": runtimeId, "provider": "webhook_trigger",
            "label": trigger.name, "botId": trigger.targetBotId,
        ])
        let (data, response) = try await api.session.data(for: request)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        if status == 401 || status == 403 {
            throw WebhookAddressError.message("Your Allternit sign-in has expired on this computer. Sign out and back in, then try again.")
        }
        guard (200..<300).contains(status), let route = try? JSONDecoder().decode(Route.self, from: data) else {
            throw WebhookAddressError.message("Couldn't make a public address (\(status)).")
        }
        return try await updateTrigger(id: trigger.id, routeId: route.id, publicUrl: route.url)
    }

    /// Sends a sample event; the result says why nothing ran, if so.
    func sendTest(id: String) async throws -> WebhookTriggerTestResult {
        try await client.testTrigger(id: id)
    }

    /// Applies a partial update and splices the server-returned row back in
    /// (the PATCH answers `{ trigger }`, so no resync round trip is needed).
    @discardableResult
    func updateTrigger(id: String, name: String? = nil, targetBotId: String? = nil,
                       active: Bool? = nil, routeId: String? = nil,
                       publicUrl: String? = nil) async throws -> WebhookTrigger {
        var body = UpdateWebhookTriggerBody()
        body.routeId = routeId
        body.publicUrl = publicUrl
        body.name = name
        body.targetBotId = targetBotId
        body.active = active
        let trigger = try await client.updateTrigger(id: id, body: body)
        if let index = triggers.firstIndex(where: { $0.id == id }) {
            triggers[index] = trigger
        } else {
            triggers.insert(trigger, at: 0)
        }
        return trigger
    }

    /// Active-toggle convenience (PATCH `{ active }` only).
    func setActive(id: String, active: Bool) async throws {
        try await updateTrigger(id: id, active: active)
    }

    /// Deletes a trigger and removes it (and its cached deliveries) locally.
    func deleteTrigger(id: String) async throws {
        try await client.deleteTrigger(id: id)
        triggers.removeAll { $0.id == id }
        deliveries[id] = nil
        loadingDeliveries.remove(id)
    }

    // MARK: - Deliveries

    /// (Re)fetches a trigger's recent deliveries (last 100, newest first).
    /// Duplicate in-flight requests for the same trigger are dropped.
    func refreshDeliveries(forTriggerId id: String) async {
        guard !loadingDeliveries.contains(id) else { return }
        loadingDeliveries.insert(id)
        defer { loadingDeliveries.remove(id) }
        do {
            deliveries[id] = try await client.listDeliveries(triggerId: id)
        } catch is CancellationError {
            // View went away mid-flight — keep current state.
        } catch {
            // Deliveries are supplementary; a failed fetch leaves the row's
            // previous cache (or the empty state) in place, matching the web
            // panel's `.catch(() => setDeliveries([]))`.
            deliveries[id] = deliveries[id] ?? []
        }
    }
}

enum WebhookAddressError: LocalizedError {
    case message(String)
    var errorDescription: String? { if case .message(let m) = self { return m }; return nil }
}
