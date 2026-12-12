import Foundation

/// Account APIs deliberately bypass the selected computer. Runtime APIs use APIClient.
struct ProjectsCloudTransport: Sendable {
    func data(_ method: String, _ path: String, body: Data? = nil) async throws -> Data {
        try await NativeDeleteContext.checkBinding()
        let identity = await MainActor.run { NativeAccountSessionIdentity.current }
        guard let token = try await AuthManager.shared.getToken(), !token.isEmpty else {
            throw APIError.httpError(statusCode: 401, message: "Sign in to use Spaces.")
        }
        let parts = path.split(separator: "?", maxSplits: 1).map(String.init)
        var components = URLComponents(url: AppConfig.cloudAPIBaseURL.appendingPathComponent("api/v1/" + parts[0]), resolvingAgainstBaseURL: false)
        if parts.count > 1 { components?.percentEncodedQuery = parts[1] }
        guard let url = components?.url else { throw APIError.invalidResponse }
        guard await MainActor.run(body: { identity == NativeAccountSessionIdentity.current }) else { throw CancellationError() }
        var request = URLRequest(url: url)
        request.httpMethod = method
        request.httpBody = body
        request.timeoutInterval = 20
        request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        try await NativeDeleteContext.checkBinding()
        let (data, response) = try await URLSession.shared.data(for: request)
        try await NativeDeleteContext.checkBinding()
        guard await MainActor.run(body: { identity == NativeAccountSessionIdentity.current }) else { throw CancellationError() }
        guard let http = response as? HTTPURLResponse else { throw APIError.invalidResponse }
        guard (200..<300).contains(http.statusCode) else {
            throw APIError.httpError(statusCode: http.statusCode, message: APIErrorBody.parse(data).message)
        }
        return data
    }
    func request<T: Decodable>(_ method: String, _ path: String, body: [String: String]? = nil) async throws -> T {
        let data = try await self.data(method, path, body: body.map { try JSONEncoder().encode($0) })
        return try JSONDecoder().decode(T.self, from: data)
    }
}

func projectsPathComponent(_ value: String) -> String {
    value.addingPercentEncoding(withAllowedCharacters: .alphanumerics.union(CharacterSet(charactersIn: "-._~"))) ?? value
}

struct NativeTrashReceipt: Decodable, Equatable, Sendable {
    let id: String
    let kind: String
    let name: String
    let deleted_at: String
    let undo_until: String
    let purge_at: String
    var undoDeadline: Date? { Self.date(undo_until) }
    static func date(_ text: String) -> Date? {
        let formatter = ISO8601DateFormatter()
        formatter.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return formatter.date(from: text) ?? ISO8601DateFormatter().date(from: text)
    }
    var restorePath: String { "trash/\(projectsPathComponent(kind))/\(projectsPathComponent(id))/restore" }
}

struct NativeTrashItem: Decodable, Identifiable {
    let id: String
    let kind: String
    let name: String
    let purge_at: String
    var key: String { kind + ":" + id }
    var path: String { "trash/\(projectsPathComponent(kind))/\(projectsPathComponent(id))" }
}
struct NativeTrashPage: Decodable {
    struct Coverage: Decodable { let local: Bool; let cloud_spaces: Bool }
    let items: [NativeTrashItem]
    let next_cursor: String?
    let coverage: Coverage?
    let warnings: [String]?
    var complete: Bool { coverage?.local == true && coverage?.cloud_spaces == true && (warnings ?? []).isEmpty }
}

struct NativeSpace: Decodable, Identifiable, Hashable {
    struct Member: Decodable, Hashable { let user_id: String; let name: String?; let email: String?; let role: String }
    let id: String
    let name: String
    let kind: String
    let role: String
    let color: String?
    let logo: String?
    let identity_version: Int?
    let members: [Member]
}
struct NativeSpaceItem: Decodable, Identifiable {
    struct Owner: Decodable { let user_id: String; let name: String? }
    let owner: Owner?
    let id: String
    let type: String
    let title: String
    let description: String?
    let instructions: String?
    let updated_at: String?
    var key: String { type + ":" + id }
}
struct NativeSpacesClient {
    var runtime: APIClient = .shared
    let cloud = ProjectsCloudTransport()
    func list() async throws -> [NativeSpace] {
        struct Envelope: Decodable { let spaces: [NativeSpace] }
        let result: Envelope = try await cloud.request("GET", "spaces")
        return result.spaces
    }
    func items(_ id: String) async throws -> [NativeSpaceItem] {
        struct Envelope: Decodable { let items: [NativeSpaceItem] }
        let result: Envelope = try await cloud.request("GET", "spaces/\(projectsPathComponent(id))/items")
        return result.items
    }
    func create(_ name: String) async throws -> NativeSpace {
        try await cloud.request("POST", "spaces", body: ["name": name])
    }
    func identity(_ id: String?, name: String, color: String, logo: String) async throws -> NativeSpace {
        let account = await MainActor.run { AuthManager.shared.currentUserId }
        let spaces = try await list()
        guard spaces.first(where: { $0.kind == "private" })?.identity_version == 1 else {
            throw NSError(domain: "Spaces", code: 503, userInfo: [NSLocalizedDescriptionKey: "Update the workspace service before saving names and logos."])
        }
        guard await MainActor.run(body: { account != nil && account == AuthManager.shared.currentUserId }) else { throw CancellationError() }
        return try await cloud.request(id == nil ? "POST" : "PATCH", id.map { "spaces/\(projectsPathComponent($0))" } ?? "spaces", body: ["name": name, "color": color, "logo": logo])
    }
    func rename(_ space: NativeSpace, name: String) async throws -> NativeSpace {
        try await cloud.request("PATCH", "spaces/\(projectsPathComponent(space.id))", body: ["name": name])
    }
    func member(_ space: NativeSpace, email: String) async throws -> NativeSpace {
        try await cloud.request("POST", "spaces/\(projectsPathComponent(space.id))/members", body: ["email": email, "role": "member"])
    }
    func removeMember(_ space: NativeSpace, user: String) async throws {
        _ = try await cloud.data("DELETE", "spaces/\(projectsPathComponent(space.id))/members/\(projectsPathComponent(user))")
    }
    func folder(_ space: NativeSpace, name: String) async throws {
        _ = try await cloud.data("POST", "spaces/\(projectsPathComponent(space.id))/folders", body: JSONEncoder().encode(["name": name]))
    }
    func place(_ project: LibraryProject, spaceId: String) async throws {
        let account = await MainActor.run { AuthManager.shared.currentUserId }
        if let cloudProject = project.account {
            // Account-only rows have an account ID, never a workspace alias.
            let path = "projects/\(projectsPathComponent(cloudProject.id))/space"
            _ = try await cloud.data("PUT", path, body: JSONEncoder().encode(["space_id": spaceId]))
            return
        }
        let selected = await runtime.pinned()
        let canonical = try await canonicalProjectId(project, runtime: selected)
        guard await MainActor.run(body: { account == AuthManager.shared.currentUserId }) else { throw CancellationError() }
        try await selected.put(path: "projects/\(projectsPathComponent(canonical))/space", body: ["space_id": spaceId])
    }

    /// Resolve the workspace registration first, then verify its actual owned
    /// cowork row. A key/nativeId is never treated as a canonical cowork UUID.
    func canonicalProjectId(_ project: LibraryProject, runtime selected: APIClient) async throws -> String {
        let candidate: String
        if let workspace = project.workspace {
            struct Workspace: Decodable { let projectId: String }
            let key = "\(project.mode.rawValue)-\(workspace.nativeId)"
            let resolved: Workspace = try await selected.get(path: "project-workspaces/\(projectsPathComponent(key))")
            candidate = resolved.projectId
        } else if let cowork = project.cowork { candidate = cowork.id }
        else if let bot = project.bot { candidate = bot.id }
        else { throw APIError.httpError(statusCode: 409, message: "Refresh the project before moving it.") }
        struct Envelope: Decodable {
            struct Project: Decodable { let id: String }
            let project: Project
        }
        let owned: Envelope = try await selected.get(path: "cowork/projects/\(projectsPathComponent(candidate))")
        return owned.project.id
    }

}

struct NativeDriveSource: Decodable, Identifiable {
    let id: String
    let kind: String
    let label: String
    let status: String
    let error: String?
}
struct NativeDriveTarget: Codable { let kind: String; let id: String }
struct NativeDriveMount: Decodable, Identifiable {
    let id: String
    let label: String
    let status: String
    let targets: [NativeDriveTarget]
    let error: String?
}
struct NativeDriveFile: Decodable, Identifiable {
    let file_id: String
    let name: String
    let path: String
    var id: String { file_id }
}
struct NativeDriveHit: Decodable, Identifiable {
    let file_id: String
    let name: String
    let snippet: String
    var id: String { file_id }
}
struct NativeDriveText: Decodable, Sendable {
    let name: String
    let text: String
    let truncated: Bool
    var isReadableText: Bool {
        // Runtime security follow-up deliberately stopped PDF/Office parsing.
        let formats: Set<String> = ["txt", "md", "markdown", "csv", "tsv", "log", "json", "jsonl", "xml", "html", "htm", "css", "js", "ts", "tsx", "jsx", "rs", "py", "swift", "kt", "java", "c", "h", "cpp", "toml", "yaml", "yml", "sh", "sql"]
        return formats.contains((name as NSString).pathExtension.lowercased())
    }
}
struct NativeDriveClient {
    let runtime: APIClient
    func mounts(kind: String, id: String) async throws -> [NativeDriveMount] {
        struct Envelope: Decodable { let mounts: [NativeDriveMount] }
        let result: Envelope = try await runtime.get(path: "drive/mounts?target_kind=\(projectsPathComponent(kind))&target_id=\(projectsPathComponent(id))")
        return result.mounts
    }
    func create(sourceId: String, path: String, kind: String, id: String) async throws {
        struct Body: Encodable { let source_id: String; let path: String; let targets: [NativeDriveTarget]; let access = "read" }
        let _: NativeDriveMount = try await runtime.post(path: "drive/mounts", body: Body(source_id: sourceId, path: path, targets: [.init(kind: kind, id: id)]))
    }
    func files(_ mount: String, offset: Int) async throws -> [NativeDriveFile] {
        struct Envelope: Decodable { let files: [NativeDriveFile]; let total: Int }
        let result: Envelope = try await runtime.get(path: "drive/mounts/\(projectsPathComponent(mount))/files?limit=100&offset=\(offset)")
        return result.files
    }
    func search(_ mount: String, query: String) async throws -> [NativeDriveHit] {
        struct Body: Encodable { let query: String; let limit = 20 }
        return try await runtime.post(path: "drive/mounts/\(projectsPathComponent(mount))/search", body: Body(query: query))
    }
    func read(_ mount: String, file: String) async throws -> NativeDriveText {
        try await runtime.get(path: "drive/mounts/\(projectsPathComponent(mount))/files/\(projectsPathComponent(file))/text")
    }
}

/// Additive Files roots envelope. A virtual mount is never a writable engine root.
struct NativeDriveLocation: Decodable, Identifiable {
    let id: String
    let name: String
    let kind: String
    let read_only: Bool
    let path_hint: String
    let status: String
    let files_url: String
    let search_url: String
    let text_url_template: String
    var mount: NativeDriveMount { .init(id: id, label: name, status: status, targets: [], error: nil) }
}
extension NativeDriveClient {
    func virtualLocations() async throws -> [NativeDriveLocation] {
        struct Roots: Decodable { let drive_mounts: [NativeDriveLocation]? }
        let result: Roots = try await runtime.get(path: "files/v2/roots")
        return (result.drive_mounts ?? []).filter { $0.read_only }
    }
}


@MainActor
enum NativeProjectRuntimeIdentity {
    static var current: String {
        let environment = EnvironmentStore.shared
        return "\(AuthManager.shared.currentUserId ?? "signed-out")|\(AuthManager.shared.currentSession?.id ?? "no-session")|\(environment.environment.rawValue)|\(environment.pairedRuntimeId ?? "direct")|\(RuntimeRelayStore.shared.activeRuntimeId ?? "no-relay")|\(InstanceStore.shared.selectedInstanceID ?? "auto-instance")|\(InstanceStore.shared.preferredInstance?.id ?? "no-instance")|\(AppConfig.apiBaseURL.absoluteString)"
    }
}
