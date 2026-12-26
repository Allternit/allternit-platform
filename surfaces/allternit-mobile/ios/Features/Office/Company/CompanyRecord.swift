import Foundation
import zlib

/// Base64 of gzipped JSON, as `metadata.officeData` holds it (web store.ts `pack` / `unpack`).
enum CompanyPack {
    /// The account keeps 64 KiB per row, and the packed record needs a little room around it.
    static let maxPacked = 62_000
    /// Far above any real company: a damaged row can't fill the phone's memory.
    private static let maxUnpacked = 32 * 1024 * 1024

    struct Damaged: Error {}

    static func pack(_ company: CompanyJSON) throws -> String {
        try gzip(Data(company.serialized.utf8)).base64EncodedString()
    }

    static func unpack(_ packed: String) throws -> CompanyJSON {
        guard let data = Data(base64Encoded: packed.trimmingCharacters(in: .whitespacesAndNewlines)) else { throw Damaged() }
        let company = try CompanyJSON(parsing: gunzip(data))
        guard case .object = company else { throw Damaged() }
        return company
    }

    static func gzip(_ data: Data) throws -> Data {
        var stream = z_stream()
        // 15 + 16: the largest window, with a gzip header.
        guard deflateInit2_(&stream, Z_DEFAULT_COMPRESSION, Z_DEFLATED, 15 + 16, 8, Z_DEFAULT_STRATEGY,
                            ZLIB_VERSION, Int32(MemoryLayout<z_stream>.size)) == Z_OK else { throw Damaged() }
        defer { deflateEnd(&stream) }
        return try run(&stream, input: data, limit: .max) { deflate(&$0, Z_FINISH) }
    }

    static func gunzip(_ data: Data) throws -> Data {
        var stream = z_stream()
        guard inflateInit2_(&stream, 15 + 16, ZLIB_VERSION, Int32(MemoryLayout<z_stream>.size)) == Z_OK else { throw Damaged() }
        defer { inflateEnd(&stream) }
        return try run(&stream, input: data, limit: maxUnpacked) { inflate(&$0, Z_NO_FLUSH) }
    }

    private static func run(_ stream: inout z_stream, input: Data, limit: Int, step: (inout z_stream) -> Int32) throws -> Data {
        var source = [UInt8](input)
        var out = Data()
        var chunk = [UInt8](repeating: 0, count: 64 * 1024)
        try source.withUnsafeMutableBufferPointer { src in
            stream.next_in = src.baseAddress
            stream.avail_in = uInt(src.count)
            var status = Z_OK
            while status != Z_STREAM_END {
                let made = chunk.withUnsafeMutableBufferPointer { dst -> Int in
                    stream.next_out = dst.baseAddress
                    stream.avail_out = uInt(dst.count)
                    status = step(&stream)
                    return dst.count - Int(stream.avail_out)
                }
                guard status == Z_OK || status == Z_STREAM_END else { throw Damaged() }
                out.append(chunk, count: made)
                guard out.count <= limit, status == Z_STREAM_END || made > 0 || stream.avail_in > 0 else { throw Damaged() }
            }
        }
        return out
    }
}

/// The company with where it came from. `dirty`: saved here but not in the account yet.
struct CompanyKept: Sendable, Equatable {
    var id: String?
    var rev: String?
    var dirty = false
    var company: CompanyJSON
}

/// Which company: one per account and organization ("personal" without one), as the web's `user:org` scope.
struct CompanyScope: Hashable, Sendable {
    let userId: String
    let org: String

    init(userId: String, orgId: String?) {
        self.userId = userId
        org = orgId ?? "personal"
    }
}

/// The company's row in the account (cloud-api `account_projects`, kind bot).
struct CompanyAccount: Sendable {
    var projects: AccountProjectsClient = .shared

    enum Trouble: Error, Equatable {
        case offline, signin, big, changed, failed
    }

    /// Nil when the account has no company here. Throws when it could not be reached, which is not the same.
    func load(_ scope: CompanyScope) async throws -> CompanyKept? {
        guard let row = try await find(scope), let packed = row.metadata?["officeData"]?.jString else { return nil }
        return CompanyKept(id: row.id, rev: row.metadata?["officeRev"]?.jString, company: try CompanyPack.unpack(packed))
    }

    /// Writes the record. `.changed`: another device saved since `kept.rev`, and nothing was written.
    func save(_ kept: CompanyKept, scope: CompanyScope) async throws -> (id: String, rev: String) {
        let data = try CompanyPack.pack(kept.company)
        guard data.utf8.count <= CompanyPack.maxPacked else { throw Trouble.big }
        let row = try await find(scope)
        if let row, row.metadata?["officeRev"]?.jString != kept.rev { throw Trouble.changed }
        let rev = "\(String(Int(Date().timeIntervalSince1970 * 1000), radix: 36))-\(UUID().uuidString.prefix(6).lowercased())"
        let metadata: [String: JSONValue] = [
            "officeCompany": .string(scope.org), "officeRev": .string(rev), "officeData": .string(data), "archived": .bool(true),
        ]
        let title = Self.title(kept.company)
        do {
            if let row {
                try await projects.update(id: row.id, title: title, metadata: metadata)
                return (row.id, rev)
            }
            let made = try await projects.create(kind: .bot, title: title, description: "Your company in Office", metadata: metadata)
            return (made.id, rev)
        } catch { throw Self.trouble(error) }
    }

    static func title(_ company: CompanyJSON) -> String {
        let name = company["name"]?.text ?? ""
        var title = "\(name.isEmpty ? "Your company" : name) (Office)"
        while title.utf16.count > 200 { title.removeLast() }
        return title
    }

    private func find(_ scope: CompanyScope) async throws -> AccountProject? {
        do {
            return try await projects.officeCompanies().first { $0.metadata?["officeCompany"]?.jString == scope.org }
        } catch { throw Self.trouble(error) }
    }

    private static func trouble(_ error: Error) -> Error {
        if error is CancellationError || error is Trouble { return error }
        guard let error = error as? APIError else { return Trouble.failed }
        if case .transport = error { return Trouble.offline }
        // The client answers this when there is no session token to send.
        if case .invalidResponse = error { return Trouble.signin }
        return error.httpStatus == 401 ? Trouble.signin : Trouble.failed
    }
}

/// The copy on this phone, one file per account and organization, so the company opens offline.
struct CompanyCache: Sendable {
    var folder = URL.applicationSupportDirectory.appending(path: "OfficeCompany", directoryHint: .isDirectory)

    func read(_ scope: CompanyScope) -> CompanyKept? {
        guard let data = try? Data(contentsOf: file(scope)), let tree = try? CompanyJSON(parsing: data),
              let company = tree["company"], case .object = company else { return nil }
        return CompanyKept(id: tree["id"]?.text, rev: tree["rev"]?.text, dirty: tree["dirty"]?.flag ?? false, company: company)
    }

    func write(_ kept: CompanyKept, scope: CompanyScope) {
        let tree = CompanyJSON.make([
            ("id", kept.id.map(CompanyJSON.string) ?? .null), ("rev", kept.rev.map(CompanyJSON.string) ?? .null),
            ("dirty", .bool(kept.dirty)), ("company", kept.company),
        ])
        try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        try? Data(tree.serialized.utf8).write(to: file(scope), options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
    }

    /// Whether any copy here still has changes the account does not.
    var hasUnsaved: Bool {
        let files = (try? FileManager.default.contentsOfDirectory(at: folder, includingPropertiesForKeys: nil)) ?? []
        return files.contains { file in
            guard let data = try? Data(contentsOf: file), let tree = try? CompanyJSON(parsing: data) else { return false }
            return tree["dirty"]?.flag == true
        }
    }

    /// Every account's copy, at sign-out and when another person signs in.
    func clear() { try? FileManager.default.removeItem(at: folder) }

    private func file(_ scope: CompanyScope) -> URL {
        let safe = "\(scope.userId)-\(scope.org)".map { $0.isASCII && ($0.isLetter || $0.isNumber || $0 == "-" || $0 == "_") ? $0 : "_" }
        return folder.appending(path: "\(String(safe)).json")
    }
}
