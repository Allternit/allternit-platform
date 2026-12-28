import Foundation

/// Client for the provider/engine management endpoints used by Model Management.
@MainActor
final class ProviderManagementClient: @unchecked Sendable {
    static let shared = ProviderManagementClient()

    func listProviders() async throws -> [ProviderInfo] {
        let response: ProviderListResponse = try await APIClient.shared.get(path: "providers")
        return response.providers
    }

    func listAuthStatus() async throws -> [ProviderAuthStatus] {
        let response: AuthStatusListResponse = try await APIClient.shared.get(path: "providers/auth/status")
        return response.providers
    }

    func ollamaLiveStatus() async throws -> OllamaLiveStatus {
        try await APIClient.shared.get(path: "provider/ollama/status")
    }

    /// The provider list leaves out the local engines' models; each engine
    /// has its own list on the computer.
    func ollamaModels() async throws -> [String] { try await localModels("provider/ollama/models") }
    func sidecarModels() async throws -> [String] { try await localModels("local-brain/models") }

    private func localModels(_ path: String) async throws -> [String] {
        let response: LocalModelsResponse = try await APIClient.shared.get(path: path)
        return response.models.compactMap { $0.name ?? $0.tag }
    }
}

private struct LocalModelsResponse: Decodable {
    struct Entry: Decodable {
        let name: String?
        let tag: String?
    }
    let models: [Entry]
}

private struct ProviderListResponse: Decodable {
    let providers: [ProviderInfo]
}

private struct AuthStatusListResponse: Decodable {
    let providers: [ProviderAuthStatus]
}
