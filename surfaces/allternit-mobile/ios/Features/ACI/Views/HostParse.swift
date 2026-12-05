import Foundation

/// Quick connect / Add a computer: `user@host:port` (Shell IA 12-04, step I6).
///
/// The rule and the six vectors are the contract's (CONTRACT.md "2026-12-04
/// Shell IA", HOST PARSE), already in `ShellIA.parseHost` /
/// `ShellIA.hostParseVectors`: user defaults to root, port to 22, port must be
/// 1-65535, a bracketed IPv6 keeps its brackets. This wraps that one parser
/// (no second regex) and adds what the add sheet needs. Same behaviour as web
/// `src/components/computers/add/parse-host.ts` (W7) and Android
/// `HostParse.kt` (A6).
enum HostParse {
    typealias Parsed = ShellIA.ParsedHost

    static let defaultUser = "root"
    static let defaultPort = 22

    /// Nil when `input` is not a host.
    static func parse(_ input: String) -> Parsed? { ShellIA.parseHost(input) }

    /// The six contract vectors (shared with web, Android and the CLI).
    static var vectors: [(input: String, expected: Parsed?)] { ShellIA.hostParseVectors }

    /// `user@host:port`, with every default filled in: the key a saved host is
    /// matched by while the sheet is open.
    static func target(_ parsed: Parsed) -> String { "\(parsed.user)@\(parsed.host):\(parsed.port)" }

    /// The host as the runtime dials it: brackets off an IPv6 literal (the
    /// socket resolver does not take `[...]`).
    static func hostForAPI(_ host: String) -> String {
        if host.hasPrefix("["), host.hasSuffix("]"), host.count >= 2 {
            return String(host.dropFirst().dropLast())
        }
        return host
    }

    /// Text for the field from parts (found on the network, ~/.ssh/config).
    /// Leaves out the defaults; a bare IPv6 gets its brackets back so the text
    /// parses again.
    static func format(user: String?, host: String, port: Int?) -> String {
        let h = host.contains(":") && !host.hasPrefix("[") ? "[\(host)]" : host
        let u = (user?.isEmpty == false) ? "\(user!)@" : ""
        let p = (port != nil && port != defaultPort) ? ":\(port!)" : ""
        return "\(u)\(h)\(p)"
    }
}
