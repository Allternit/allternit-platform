import Foundation

/// One model of a provider, from `models` in `GET /api/v1/providers`
/// (provider_routes.rs `ModelInfo`). Context and list prices are absent on
/// computers from before the cost table; the screen then shows "–".
struct ProviderModel: Sendable, Equatable, Identifiable {
    let id: String
    let name: String
    var contextWindow: Int? = nil
    var inputPer1mUsd: Double? = nil
    var outputPer1mUsd: Double? = nil
}

/// One provider/engine row from `GET /api/v1/providers` (provider_routes.rs).
struct ProviderInfo: Decodable, Sendable, Identifiable {
    let id: String
    let name: String
    let providerType: String
    let baseUrl: String?
    let apiKeySet: Bool
    let models: [String]
    /// The same models with their name, context and list prices.
    let modelRows: [ProviderModel]
    let status: String

    private enum CodingKeys: String, CodingKey {
        case id, name, models, status
        case providerType = "provider_type"
        case baseUrl = "base_url"
        case apiKeySet = "api_key_set"
    }

    /// `GET /api/v1/providers` sends `models` as `[{id, name}]` objects
    /// (provider_routes.rs `ModelInfo`); older servers sent plain strings.
    /// Accept both, and read every field but the id leniently, so one shape
    /// change never fails the whole provider list.
    private struct ModelEntry: Decodable {
        let model: ProviderModel
        init(from decoder: Decoder) throws {
            if let plain = try? decoder.singleValueContainer().decode(String.self) {
                model = ProviderModel(id: plain, name: plain)
                return
            }
            let keyed = try decoder.container(keyedBy: Keys.self)
            func number(_ key: Keys) -> Double? { (try? keyed.decodeIfPresent(Double.self, forKey: key)) ?? nil }
            let id = try keyed.decode(String.self, forKey: .id)
            let name = (try? keyed.decodeIfPresent(String.self, forKey: .name)) ?? nil
            model = ProviderModel(
                id: id,
                name: name.flatMap { $0.isEmpty ? nil : $0 } ?? id,
                contextWindow: number(.contextWindow).flatMap { Int(exactly: $0) },
                inputPer1mUsd: number(.input),
                outputPer1mUsd: number(.output)
            )
        }
        private enum Keys: String, CodingKey {
            case id, name
            case contextWindow = "context_window"
            case input = "input_per_1m_usd"
            case output = "output_per_1m_usd"
        }
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        name = try c.decode(String.self, forKey: .name)
        providerType = try c.decode(String.self, forKey: .providerType)
        baseUrl = try c.decodeIfPresent(String.self, forKey: .baseUrl)
        apiKeySet = try c.decodeIfPresent(Bool.self, forKey: .apiKeySet) ?? false
        modelRows = (try c.decodeIfPresent([ModelEntry].self, forKey: .models) ?? []).map(\.model)
        models = modelRows.map(\.id)
        status = try c.decode(String.self, forKey: .status)
    }

    var isLocal: Bool { providerType == "local" }
    var isSubprocess: Bool { providerType == "subprocess" }

    var kindLabel: String {
        if isLocal { return "Local" }
        if isSubprocess { return "CLI" }
        return "Cloud"
    }

    var isReady: Bool {
        status == "active" || status == "ok" || status == "online"
    }
}

/// Auth status row from `GET /api/v1/providers/auth/status`.
struct ProviderAuthStatus: Decodable, Sendable, Identifiable {
    var id: String { providerId }
    let providerId: String
    let status: String
    let authenticated: Bool
    /// `details.provider_type`: subprocess, local or api; nil when not sent.
    let providerType: String?

    private enum CodingKeys: String, CodingKey {
        case providerId = "provider_id"
        case status
        case authenticated
        case details
    }

    private struct Details: Decodable {
        let providerType: String?
        enum CodingKeys: String, CodingKey { case providerType = "provider_type" }
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        providerId = try c.decode(String.self, forKey: .providerId)
        status = try c.decode(String.self, forKey: .status)
        authenticated = try c.decode(Bool.self, forKey: .authenticated)
        providerType = ((try? c.decodeIfPresent(Details.self, forKey: .details)) ?? nil)?.providerType
    }
}

/// Ollama live probe response from `GET /api/v1/provider/ollama/status`.
struct OllamaLiveStatus: Decodable, Sendable {
    let running: Bool
    let models: [String]
}
