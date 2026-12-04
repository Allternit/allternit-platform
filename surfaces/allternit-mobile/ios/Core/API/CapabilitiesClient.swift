import Foundation

/// Skills and plugins installed on the person's computer, read the way the
/// web's capability scanner does (allternit-ai src/plugins/fileSystem.ts
/// `CapabilityScanner.scanSkills` / `scanPlugins`) over allternit-api's
/// files routes (cmd/allternit-api/src/file_routes.rs):
///
/// - `GET    /api/v1/files/list?path=` → `{ path, entries: [{ name, path, type, size, modified_at }] }`
///   (a missing folder answers 200 with no entries)
/// - `GET    /api/v1/files/read?path=` → `{ content }` (404 when missing)
/// - `POST   /api/v1/files/write` `{ path, content }`
/// - `DELETE /api/v1/files/delete?path=` (removes a folder recursively)
///
/// `~` resolves to the computer's home folder. The files routes live on the
/// computer, and cloud-api has its own `/api/v1/files/:id` upload routes that
/// would shadow them, so every call goes through
/// `InstanceConnection.runtimeAPIData` (straight to the active computer's
/// relay) instead of the cloud data-plane fallback.
final class CapabilitiesClient: @unchecked Sendable {
    static let shared = CapabilitiesClient()

    enum Kind: String, Sendable {
        case skill, plugin
    }

    /// Same folders the web scans, under the computer's home.
    static let skillRoots = ["~/.allternit/skills", "~/.agents/skills", "~/.codex/skills"]
    static let pluginRoots = ["~/.allternit/plugins", "~/.agents/plugins", "~/.codex/plugins"]

    private let client: APIClient

    init(client: APIClient = .shared) {
        self.client = client
    }

    // MARK: - Files routes

    struct FileEntry: Decodable, Sendable {
        let name: String
        let path: String
        let type: String
        let size: Int?
        let modifiedAt: String?

        var isDirectory: Bool { type == "directory" }

        enum CodingKeys: String, CodingKey {
            case name, path, type, size
            case modifiedAt = "modified_at"
        }
    }

    private struct ListResponse: Decodable {
        let entries: [FileEntry]?
    }

    private struct ReadResponse: Decodable {
        let content: String?
    }

    private struct WriteBody: Encodable {
        let path: String
        let content: String
    }

    func list(_ path: String) async throws -> [FileEntry] {
        let request = try await client.authorizedRequest(path: "files/list?path=\(settingsQueryValue(path))&details=true")
        let data = try await send(request)
        do {
            return try JSONDecoder().decode(ListResponse.self, from: data).entries ?? []
        } catch {
            throw APIError.decoding(error)
        }
    }

    /// nil when the file doesn't exist.
    func read(_ path: String) async throws -> String? {
        let request = try await client.authorizedRequest(path: "files/read?path=\(settingsQueryValue(path))")
        do {
            let data = try await send(request)
            return try? JSONDecoder().decode(ReadResponse.self, from: data).content
        } catch let APIError.httpError(status, _) where status == 404 {
            return nil
        }
    }

    func write(_ path: String, content: String) async throws {
        var request = try await client.authorizedRequest(path: "files/write", method: "POST")
        request.httpBody = try JSONEncoder().encode(WriteBody(path: path, content: content))
        _ = try await send(request)
    }

    func delete(_ path: String) async throws {
        let request = try await client.authorizedRequest(path: "files/delete?path=\(settingsQueryValue(path))", method: "DELETE")
        _ = try await send(request)
    }

    private func send(_ request: URLRequest) async throws -> Data {
        let (data, response) = try await InstanceConnection.runtimeAPIData(for: request, session: client.session)
        try client.validate(response, data: data)
        return data
    }

    // MARK: - Skill directory (allternit-ai src/lib/skills/skill-catalog-install.ts)

    /// `GET /api/v1/skills/catalog/installed`: directory ids already
    /// installed on the computer, mapped to their folder names.
    func installedCatalogSkills() async throws -> [String: String] {
        struct Body: Decodable {
            struct Skill: Decodable { let id: String; let name: String }
            let skills: [Skill]?
        }
        let request = try await client.authorizedRequest(path: "skills/catalog/installed")
        let body = try JSONDecoder().decode(Body.self, from: try await send(request))
        return Dictionary((body.skills ?? []).map { ($0.id, $0.name) }, uniquingKeysWith: { first, _ in first })
    }

    /// `POST /api/v1/skills/catalog/install` `{ id }`: the API writes the
    /// skill folder into `~/.agents/skills/<name>` and gizzi rescans
    /// (skill_catalog_install.rs). Returns the folder name.
    @discardableResult
    func installCatalogSkill(id: String) async throws -> String {
        struct Body: Decodable { let name: String }
        var request = try await client.authorizedRequest(path: "skills/catalog/install", method: "POST")
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.httpBody = try JSONEncoder().encode(["id": id])
        return try JSONDecoder().decode(Body.self, from: try await send(request)).name
    }

    // MARK: - Scanning

    /// Skills: every folder holding a `SKILL.md` under the skill roots
    /// (breadth-first, a skill's own subfolders aren't searched), named from
    /// `config.json` or the SKILL.md frontmatter. First copy of a folder name wins.
    func scanSkills() async throws -> [InstalledCapability] {
        var found: [(dir: String, name: String, modified: String?, hasConfig: Bool)] = []
        var anySucceeded = false
        var lastError: Error?
        for root in Self.skillRoots {
            var queue: [(path: String, modified: String?, depth: Int)] = [(root, nil, 0)]
            while !queue.isEmpty {
                let current = queue.removeFirst()
                let entries: [FileEntry]
                do {
                    entries = try await list(current.path)
                    anySucceeded = true
                } catch {
                    if current.depth == 0 { lastError = error }
                    continue
                }
                if entries.contains(where: { !$0.isDirectory && $0.name.lowercased() == "skill.md" }) {
                    let hasConfig = entries.contains { !$0.isDirectory && $0.name == "config.json" }
                    found.append((current.path, (current.path as NSString).lastPathComponent, current.modified, hasConfig))
                    continue
                }
                guard current.depth < 4 else { continue }
                for entry in entries where entry.isDirectory && !entry.name.hasPrefix(".") && entry.name != "node_modules" {
                    queue.append((entry.path, entry.modifiedAt, current.depth + 1))
                }
            }
        }
        if !anySucceeded, let lastError { throw lastError }

        let loaded = await withTaskGroup(of: (Int, InstalledCapability).self) { group in
            for (index, item) in found.enumerated() {
                group.addTask { [self] in
                    let config = item.hasConfig ? Self.jsonObject(try? await read("\(item.dir)/config.json")) : [:]
                    let skillMD = (try? await read("\(item.dir)/SKILL.md")) ?? ""
                    let front = Self.frontmatter(skillMD)
                    return (index, InstalledCapability(
                        kind: .skill,
                        dirPath: item.dir,
                        name: Self.string(config["name"]) ?? front.name ?? item.name,
                        description: Self.string(config["description"]) ?? front.description ?? "Skill: \(item.name)",
                        author: Self.string(config["author"]) ?? "System",
                        version: Self.string(config["version"]),
                        updatedAt: Self.string(config["updatedAt"]) ?? item.modified,
                        enabled: (config["enabled"] as? Bool) ?? true,
                        configPath: "\(item.dir)/config.json"
                    ))
                }
            }
            var out: [(Int, InstalledCapability)] = []
            for await pair in group { out.append(pair) }
            return out.sorted { $0.0 < $1.0 }.map(\.1)
        }
        var seen = Set<String>()
        return loaded.filter { seen.insert($0.dirPath).inserted }
            .sorted { $0.name.localizedCaseInsensitiveCompare($1.name) == .orderedAscending }
    }

    /// Plugins: each folder in a plugin root with a manifest
    /// (`.claude-plugin/plugin.json`, `plugin.json` or `config.json`, first
    /// non-empty wins). Folders without one (e.g. `~/.codex/plugins/cache`) are skipped.
    func scanPlugins() async throws -> [InstalledCapability] {
        var dirs: [FileEntry] = []
        var anySucceeded = false
        var lastError: Error?
        for root in Self.pluginRoots {
            do {
                dirs += try await list(root).filter(\.isDirectory)
                anySucceeded = true
            } catch {
                lastError = error
            }
        }
        if !anySucceeded, let lastError { throw lastError }

        let loaded = await withTaskGroup(of: (Int, InstalledCapability?).self) { group in
            for (index, dir) in dirs.enumerated() {
                group.addTask { [self] in
                    for candidate in ["\(dir.path)/.claude-plugin/plugin.json", "\(dir.path)/plugin.json", "\(dir.path)/config.json"] {
                        let config = Self.jsonObject(try? await read(candidate))
                        guard !config.isEmpty else { continue }
                        let author: String
                        if let text = config["author"] as? String { author = text }
                        else if let object = config["author"] as? [String: Any], let name = object["name"] as? String { author = name }
                        else { author = "System" }
                        return (index, InstalledCapability(
                            kind: .plugin,
                            dirPath: dir.path,
                            name: Self.string(config["name"]) ?? dir.name,
                            description: Self.string(config["description"]) ?? "Plugin: \(dir.name)",
                            author: author,
                            version: Self.string(config["version"]),
                            updatedAt: Self.string(config["updatedAt"]) ?? dir.modifiedAt,
                            enabled: (config["enabled"] as? Bool) ?? true,
                            configPath: candidate
                        ))
                    }
                    return (index, nil)
                }
            }
            var out: [(Int, InstalledCapability?)] = []
            for await pair in group { out.append(pair) }
            return out.sorted { $0.0 < $1.0 }.compactMap(\.1)
        }
        var seen = Set<String>()
        return loaded.filter { seen.insert($0.dirPath).inserted }
            .sorted { $0.name.localizedCaseInsensitiveCompare($1.name) == .orderedAscending }
    }

    /// The web's `toggleCapabilityEnabled`: rewrite the manifest/config with
    /// `enabled` and `updatedAt`, keeping every other field.
    func setEnabled(_ capability: InstalledCapability, enabled: Bool) async throws {
        var config = Self.jsonObject(try await read(capability.configPath))
        config["enabled"] = enabled
        config["updatedAt"] = ISO8601DateFormatter().string(from: Date())
        let data = try JSONSerialization.data(withJSONObject: config, options: [.prettyPrinted, .sortedKeys])
        try await write(capability.configPath, content: String(decoding: data, as: UTF8.self))
    }

    enum CreateError: LocalizedError {
        case exists(String)
        var errorDescription: String? {
            switch self {
            case .exists(let name): return "A skill called \u{201C}\(name)\u{201D} is already on this computer. Pick another name."
            }
        }
    }

    /// The web's `createSkill` (capabilityWriter.ts): `~/.allternit/skills/<slug>/`
    /// with `SKILL.md` and `config.json`. SKILL.md also gets `name` and
    /// `description` frontmatter so CLI brains that read skill folders pick it up.
    func createSkill(name: String, description: String, instructions: String) async throws -> InstalledCapability {
        let slug = Self.slugify(name)
        let dir = "\(Self.skillRoots[0])/\(slug)"
        if (try? await read("\(dir)/SKILL.md")) != nil { throw CreateError.exists(name) }
        let now = ISO8601DateFormatter().string(from: Date())
        let body = instructions.trimmingCharacters(in: .whitespacesAndNewlines)
        let skillMD = """
        ---
        name: \(slug)
        description: \(Self.yamlQuoted(description))
        ---

        # \(name)

        \(body.isEmpty ? description : body)

        """
        let config: [String: Any] = [
            "name": name, "description": description, "tags": [String](), "category": "general",
            "enabled": true, "version": "1.0.0", "author": "User", "createdAt": now, "updatedAt": now,
        ]
        let data = try JSONSerialization.data(withJSONObject: config, options: [.prettyPrinted, .sortedKeys])
        try await write("\(dir)/SKILL.md", content: skillMD)
        try await write("\(dir)/config.json", content: String(decoding: data, as: UTF8.self))
        return InstalledCapability(kind: .skill, dirPath: dir, name: name, description: description,
                                   author: "User", version: "1.0.0", updatedAt: now, enabled: true,
                                   configPath: "\(dir)/config.json")
    }

    /// capabilityWriter.ts `slugify`.
    static func slugify(_ value: String) -> String {
        var out = ""
        var dash = false
        for ch in value.lowercased() {
            if ch.isASCII && (ch.isLetter || ch.isNumber) {
                out.append(ch)
                dash = false
            } else if !dash {
                out.append("-")
                dash = true
            }
        }
        let trimmed = String(out.trimmingCharacters(in: CharacterSet(charactersIn: "-")).prefix(48))
        return trimmed.isEmpty ? "item" : trimmed
    }

    private static func yamlQuoted(_ value: String) -> String {
        let flat = value.replacingOccurrences(of: "\n", with: " ")
            .replacingOccurrences(of: "\\", with: "\\\\")
            .replacingOccurrences(of: "\"", with: "\\\"")
        return "\"\(flat)\""
    }

    /// The web's `deleteCapability` / `uninstallMarketplacePlugin`: removes the folder.
    func remove(_ capability: InstalledCapability) async throws {
        try await delete(capability.dirPath)
    }

    // MARK: - Parsing

    private static func jsonObject(_ text: String?) -> [String: Any] {
        guard let text, let data = text.data(using: .utf8),
              let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else { return [:] }
        return object
    }

    private static func string(_ value: Any?) -> String? {
        guard let text = (value as? String)?.trimmingCharacters(in: .whitespacesAndNewlines), !text.isEmpty else { return nil }
        return text
    }

    /// `name` / `description` from a SKILL.md YAML frontmatter block
    /// (single-line values), as `parseSkillFrontmatter` does.
    static func frontmatter(_ content: String) -> (name: String?, description: String?) {
        let lines = content.replacingOccurrences(of: "\r\n", with: "\n").components(separatedBy: "\n")
        guard lines.first == "---" else { return (nil, nil) }
        var name: String?
        var description: String?
        for line in lines.dropFirst() {
            if line == "---" { break }
            for key in ["name", "description"] where line.hasPrefix("\(key):") {
                var value = String(line.dropFirst(key.count + 1)).trimmingCharacters(in: .whitespaces)
                if value.count >= 2, let first = value.first, (first == "\"" || first == "'"), value.last == first {
                    value = String(value.dropFirst().dropLast())
                }
                guard !value.isEmpty, value != "|", value != ">" else { continue }
                if key == "name" { name = value } else { description = value }
            }
        }
        return (name, description)
    }
}

/// One installed skill or plugin folder on the computer.
struct InstalledCapability: Identifiable, Equatable, Sendable {
    let kind: CapabilitiesClient.Kind
    let dirPath: String
    let name: String
    let description: String
    let author: String
    let version: String?
    let updatedAt: String?
    var enabled: Bool
    /// The file `enabled` is saved in.
    let configPath: String

    var id: String { dirPath }
}

// MARK: - Catalog › Commands and CLI tools

/// A slash command or CLI tool found on the computer (web CapabilityScanner
/// `scanCommands` / `scanCliTools`). Read-only on the phone: they're added
/// and edited on the computer.
struct ComputerCatalogEntry: Identifiable, Equatable, Sendable {
    let id: String
    let name: String
    let description: String
    let author: String
}

extension CapabilitiesClient {
    /// Command files the web reads: JSON records, then gizzi's and Claude's markdown commands.
    static let commandJSONRoots = ["~/.allternit/commands", "~/.agents/commands", "~/.codex/commands"]
    static let commandMarkdownRoots = ["~/.config/gizzi-code/command", "~/.config/gizzi-code/commands", "~/.claude/commands"]
    /// Where Customize's "Add CLI tool" records a tool (one JSON file each).
    static let cliToolRoots = ["~/.allternit/cli-tools", "~/.agents/cli-tools", "~/.codex/cli-tools"]

    /// Slash commands, deduplicated by trigger ("/plan"), first folder wins.
    func scanCommands() async throws -> [ComputerCatalogEntry] {
        var out: [ComputerCatalogEntry] = []
        var seen = Set<String>()
        var anySucceeded = false
        var lastError: Error?
        func add(_ entry: ComputerCatalogEntry) {
            if seen.insert(entry.name.lowercased()).inserted { out.append(entry) }
        }
        for root in Self.commandJSONRoots {
            let entries: [FileEntry]
            do { entries = try await list(root); anySucceeded = true } catch { lastError = error; continue }
            for file in entries where !file.isDirectory && file.name.hasSuffix(".json") {
                let config = Self.jsonObject(try? await read(file.path))
                let base = String(file.name.dropLast(5))
                let trigger = Self.string(config["trigger"]) ?? "/\(Self.string(config["name"]) ?? base)"
                add(ComputerCatalogEntry(
                    id: file.path,
                    name: trigger.hasPrefix("/") ? trigger : "/\(trigger)",
                    description: Self.string(config["description"]) ?? "Slash command \(base)",
                    author: Self.string(config["author"]) ?? "You"))
            }
        }
        for root in Self.commandMarkdownRoots {
            let entries: [FileEntry]
            do { entries = try await list(root); anySucceeded = true } catch { lastError = error; continue }
            for file in entries where !file.isDirectory && file.name.lowercased().hasSuffix(".md") {
                let base = String(file.name.dropLast(3))
                let markdown = (try? await read(file.path)) ?? ""
                add(ComputerCatalogEntry(
                    id: file.path,
                    name: "/\(base)",
                    description: Self.markdownSummary(markdown) ?? "Slash command \(base)",
                    author: root.contains("gizzi-code") ? "gizzi" : "Claude CLI"))
            }
        }
        if !anySucceeded, let lastError { throw lastError }
        return out.sorted { $0.name.localizedCaseInsensitiveCompare($1.name) == .orderedAscending }
    }

    /// CLI tools added in Customize (web `scanCliTools`' first source).
    func scanCliTools() async throws -> [ComputerCatalogEntry] {
        var out: [ComputerCatalogEntry] = []
        var seen = Set<String>()
        var anySucceeded = false
        var lastError: Error?
        for root in Self.cliToolRoots {
            let entries: [FileEntry]
            do { entries = try await list(root); anySucceeded = true } catch { lastError = error; continue }
            for file in entries where !file.isDirectory && file.name.hasSuffix(".json") {
                let record = Self.jsonObject(try? await read(file.path))
                let name = Self.string(record["command"]) ?? Self.string(record["name"]) ?? String(file.name.dropLast(5))
                guard seen.insert(name.lowercased()).inserted else { continue }
                out.append(ComputerCatalogEntry(
                    id: file.path,
                    name: name,
                    description: Self.string(record["description"]) ?? "CLI tool",
                    author: Self.string(record["author"]) ?? "You"))
            }
        }
        if !anySucceeded, let lastError { throw lastError }
        return out.sorted { $0.name.localizedCaseInsensitiveCompare($1.name) == .orderedAscending }
    }

    /// The frontmatter description, else the first plain line of the body.
    static func markdownSummary(_ markdown: String) -> String? {
        if let description = frontmatter(markdown).description, !description.isEmpty { return description }
        var body = markdown
        if body.hasPrefix("---"), let end = body.range(of: "\n---", range: body.index(body.startIndex, offsetBy: 3)..<body.endIndex) {
            body = String(body[end.upperBound...])
        }
        return body.split(separator: "\n")
            .map { $0.trimmingCharacters(in: .whitespaces) }
            .first { !$0.isEmpty && !$0.hasPrefix("#") }
    }
}
