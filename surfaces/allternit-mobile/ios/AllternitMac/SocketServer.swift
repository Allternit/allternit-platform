import Darwin
import Foundation
import Security

/// Unix socket for Electron main (PLAN D2). Newline-delimited JSON:
/// `{id, method, params}` -> `{id, result}` | `{id, error:{code,message}}`.
/// A peer is accepted only when its code signature carries our team ID
/// (`LOCAL_PEERTOKEN` audit token -> SecCode -> SecCodeCheckValidity).
final class SocketServer: @unchecked Sendable {
    let path: String
    private let handler: @Sendable (Data) async -> Data
    /// Our own team ID; nil when the host is ad-hoc signed (check is a no-op).
    let team: String?
    private var listenFD: Int32 = -1

    init(path: String, handler: @escaping @Sendable (Data) async -> Data) {
        self.path = path
        self.handler = handler
        self.team = Self.ownTeamID()
    }

    /// `~/Library/Group Containers/MQ85968PQP.com.allternit.desktop/native-host.sock`
    /// (decided in native-mac step 6). Only processes of our team may use that
    /// container, so release builds always bind there.
    ///
    /// Length: `sun_path` holds 104 bytes with the NUL, so the path is at most
    /// 103. The fixed part after the home folder is 75 bytes
    /// (`/Library/Group Containers/` 26 + group id 32 + `/native-host.sock` 17),
    /// so the home folder may be at most 28 bytes: `/Users/` plus a 21-byte
    /// short name (`/Users/joe` gives 85). Longer homes fail in `start()` with
    /// `ENAMETOOLONG`.
    static func defaultPath() -> String {
        #if DEBUG
        // A Debug build that is not signed by our team (ad-hoc) and has no App
        // Group entitlement keeps the spike path. Any process can write there,
        // so release builds never use it.
        if Self.ownAppGroup() != MacAppGroup.identifier || Self.ownTeamID() != MacAppGroup.teamID {
            let dir = FileManager.default.homeDirectoryForCurrentUser
                .appendingPathComponent("Library/Application Support/Allternit", isDirectory: true)
            try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true,
                                                     attributes: [.posixPermissions: 0o700])
            return dir.appendingPathComponent("native-host.sock").path
        }
        #endif
        return MacAppGroup.containerURL().appendingPathComponent("native-host.sock").path
    }

    func start() throws {
        unlink(path)
        let fd = socket(AF_UNIX, SOCK_STREAM, 0)
        guard fd >= 0 else { throw POSIXError(.init(rawValue: errno) ?? .EIO) }
        var addr = sockaddr_un()
        addr.sun_family = sa_family_t(AF_UNIX)
        let bytes = Array(path.utf8)
        guard bytes.count < MemoryLayout.size(ofValue: addr.sun_path) else { throw POSIXError(.ENAMETOOLONG) }
        withUnsafeMutableBytes(of: &addr.sun_path) { buf in
            buf.copyBytes(from: bytes)
            buf[bytes.count] = 0
        }
        addr.sun_len = UInt8(MemoryLayout<sockaddr_un>.size)
        let bound = withUnsafePointer(to: &addr) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { bind(fd, $0, socklen_t(MemoryLayout<sockaddr_un>.size)) }
        }
        guard bound == 0, chmod(path, 0o600) == 0, listen(fd, 8) == 0 else {
            close(fd)
            throw POSIXError(.init(rawValue: errno) ?? .EIO)
        }
        listenFD = fd
        Thread.detachNewThread { [self] in acceptLoop() }
    }

    private func acceptLoop() {
        while true {
            let client = accept(listenFD, nil, nil)
            if client < 0 { if errno == EINTR { continue }; return }
            var noSigPipe: Int32 = 1
            setsockopt(client, SOL_SOCKET, SO_NOSIGPIPE, &noSigPipe, socklen_t(MemoryLayout<Int32>.size))
            let verdict = peerAllowed(client)
            guard verdict.ok else {
                NSLog("[native-host] refused peer: %@", verdict.reason)
                let line = #"{"id":null,"error":{"code":"permission_denied","message":"This process is not signed by Allternit."}}"# + "\n"
                _ = line.withCString { write(client, $0, strlen($0)) }
                close(client)
                continue
            }
            Thread.detachNewThread { [self] in serve(client) }
        }
    }

    private func serve(_ fd: Int32) {
        let writeLock = NSLock()
        var buffer = Data()
        var chunk = [UInt8](repeating: 0, count: 64 * 1024)
        while true {
            let n = read(fd, &chunk, chunk.count)
            if n <= 0 { break }
            buffer.append(contentsOf: chunk[0..<n])
            if buffer.count > 1 << 20 { break } // 1 MB line cap
            while let newline = buffer.firstIndex(of: 0x0A) {
                let line = Data(buffer[buffer.startIndex..<newline])
                buffer.removeSubrange(buffer.startIndex...newline)
                guard !line.isEmpty else { continue }
                let handler = self.handler
                Task {
                    var reply = await handler(line)
                    reply.append(0x0A)
                    let bytes = reply
                    writeLock.withLock {
                        bytes.withUnsafeBytes { raw in
                            var off = 0
                            while off < raw.count {
                                let w = write(fd, raw.baseAddress! + off, raw.count - off)
                                if w <= 0 { break }
                                off += w
                            }
                        }
                    }
                }
            }
        }
        // Spike: replies still in flight after a close are dropped.
        close(fd)
    }

    // MARK: - Peer check

    private func peerAllowed(_ fd: Int32) -> (ok: Bool, reason: String) {
        #if DEBUG
        if ProcessInfo.processInfo.environment["ALLTERNIT_NATIVE_HOST_ALLOW_ANY_PEER"] == "1" {
            return (true, "debug override")
        }
        #endif
        guard let team else { return (true, "host is ad-hoc signed; team check off") }
        var token = audit_token_t()
        var len = socklen_t(MemoryLayout<audit_token_t>.size)
        guard getsockopt(fd, SOL_LOCAL, LOCAL_PEERTOKEN, &token, &len) == 0 else {
            return (false, "no peer token (errno \(errno))")
        }
        let tokenData = withUnsafeBytes(of: &token) { Data($0) }
        var code: SecCode?
        let attrs = [kSecGuestAttributeAudit: tokenData] as CFDictionary
        guard SecCodeCopyGuestWithAttributes(nil, attrs, [], &code) == errSecSuccess, let code else {
            return (false, "no SecCode for peer")
        }
        var requirement: SecRequirement?
        let text = "anchor apple generic and certificate leaf[subject.OU] = \"\(team)\""
        guard SecRequirementCreateWithString(text as CFString, [], &requirement) == errSecSuccess, let requirement else {
            return (false, "bad requirement")
        }
        let status = SecCodeCheckValidity(code, [], requirement)
        return status == errSecSuccess ? (true, "team \(team)") : (false, "peer not signed by team \(team) (OSStatus \(status))")
    }

    private static func signingInfo() -> [String: Any]? {
        var selfCode: SecCode?
        var staticCode: SecStaticCode?
        var info: CFDictionary?
        guard SecCodeCopySelf([], &selfCode) == errSecSuccess, let selfCode,
              SecCodeCopyStaticCode(selfCode, [], &staticCode) == errSecSuccess, let staticCode,
              SecCodeCopySigningInformation(staticCode, SecCSFlags(rawValue: kSecCSSigningInformation), &info) == errSecSuccess
        else { return nil }
        return info as? [String: Any]
    }

    static func ownTeamID() -> String? {
        signingInfo()?[kSecCodeInfoTeamIdentifier as String] as? String
    }

    static func ownAppGroup() -> String? {
        let entitlements = signingInfo()?[kSecCodeInfoEntitlementsDict as String] as? [String: Any]
        return (entitlements?["com.apple.security.application-groups"] as? [String])?.first
    }
}
