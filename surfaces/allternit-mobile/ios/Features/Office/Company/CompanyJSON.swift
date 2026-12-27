import Foundation

/// JSON kept exactly as it was read: key order, number spelling and every
/// field this app doesn't know. The company record is one tree shared by the
/// web, Desktop, Android and this app, and the web takes the first brain in
/// the object as the main one, so an unordered dictionary would not do.
enum CompanyJSON: Sendable, Equatable {
    case null
    case bool(Bool)
    /// The number as written (`1.50` stays `1.50`).
    case number(String)
    case string(String)
    case array([CompanyJSON])
    case object(Fields)

    /// An object's fields, in order.
    struct Fields: Sendable, Equatable {
        private(set) var keys: [String] = []
        private var values: [String: CompanyJSON] = [:]

        var isEmpty: Bool { keys.isEmpty }
        var count: Int { keys.count }
        var pairs: [(key: String, value: CompanyJSON)] { keys.compactMap { key in values[key].map { (key, $0) } } }

        /// A new key goes last; nil removes the key.
        subscript(key: String) -> CompanyJSON? {
            get { values[key] }
            set {
                if let newValue {
                    if values.updateValue(newValue, forKey: key) == nil { keys.append(key) }
                } else if values.removeValue(forKey: key) != nil {
                    keys.removeAll { $0 == key }
                }
            }
        }
    }

    // MARK: Building

    static let empty = CompanyJSON.object(Fields())

    static func int(_ value: Int) -> CompanyJSON { .number(String(value)) }

    static func double(_ value: Double) -> CompanyJSON {
        guard value.isFinite else { return .null }
        return .number(value == value.rounded() && abs(value) < 1e15 ? String(Int(value)) : String(value))
    }

    static func make(_ pairs: [(String, CompanyJSON)]) -> CompanyJSON {
        var fields = Fields()
        for (key, value) in pairs { fields[key] = value }
        return .object(fields)
    }

    static func strings(_ values: [String]) -> CompanyJSON { .array(values.map(CompanyJSON.string)) }

    // MARK: Reading

    var text: String? { if case .string(let value) = self { return value } else { return nil } }
    var flag: Bool? { if case .bool(let value) = self { return value } else { return nil } }
    var double: Double? { if case .number(let value) = self { return Double(value) } else { return nil } }
    var int: Int? { double.flatMap { abs($0) < 1e15 ? Int($0) : nil } }
    var items: [CompanyJSON] { if case .array(let value) = self { return value } else { return [] } }
    var fields: Fields { if case .object(let value) = self { return value } else { return Fields() } }
    var texts: [String] { items.compactMap(\.text) }

    /// Setting a field on anything but an object makes it one.
    subscript(key: String) -> CompanyJSON? {
        get { fields[key] }
        set {
            var next = fields
            next[key] = newValue
            self = .object(next)
        }
    }

    /// `nil` when the list is shorter than that.
    subscript(index: Int) -> CompanyJSON? {
        let list = items
        return list.indices.contains(index) ? list[index] : nil
    }

    // MARK: Text

    struct ParseError: Error {}

    init(parsing text: String) throws { try self.init(parsing: Data(text.utf8)) }

    init(parsing data: Data) throws {
        var parser = Parser(bytes: [UInt8](data))
        self = try parser.document()
    }

    var serialized: String {
        var out = ""
        write(to: &out)
        return out
    }

    private func write(to out: inout String) {
        switch self {
        case .null: out += "null"
        case .bool(let value): out += value ? "true" : "false"
        case .number(let value): out += value
        case .string(let value): Self.quote(value, to: &out)
        case .array(let values):
            out += "["
            for (index, value) in values.enumerated() {
                if index > 0 { out += "," }
                value.write(to: &out)
            }
            out += "]"
        case .object(let fields):
            out += "{"
            for (index, pair) in fields.pairs.enumerated() {
                if index > 0 { out += "," }
                Self.quote(pair.key, to: &out)
                out += ":"
                pair.value.write(to: &out)
            }
            out += "}"
        }
    }

    private static func quote(_ value: String, to out: inout String) {
        out += "\""
        for scalar in value.unicodeScalars {
            switch scalar {
            case "\"": out += "\\\""
            case "\\": out += "\\\\"
            case "\n": out += "\\n"
            case "\r": out += "\\r"
            case "\t": out += "\\t"
            default:
                if scalar.value < 0x20 {
                    out += String(format: "\\u%04x", scalar.value)
                } else {
                    out.unicodeScalars.append(scalar)
                }
            }
        }
        out += "\""
    }

    private struct Parser {
        let bytes: [UInt8]
        var at = 0

        init(bytes: [UInt8]) { self.bytes = bytes }

        mutating func document() throws -> CompanyJSON {
            let value = try value(depth: 0)
            space()
            guard at == bytes.count else { throw ParseError() }
            return value
        }

        private mutating func space() {
            while at < bytes.count, [0x20, 0x0A, 0x0D, 0x09].contains(bytes[at]) { at += 1 }
        }

        private mutating func take(_ byte: UInt8) -> Bool {
            space()
            guard at < bytes.count, bytes[at] == byte else { return false }
            at += 1
            return true
        }

        private mutating func word(_ text: String, _ value: CompanyJSON) throws -> CompanyJSON {
            let want = Array(text.utf8)
            guard at + want.count <= bytes.count, Array(bytes[at..<(at + want.count)]) == want else { throw ParseError() }
            at += want.count
            return value
        }

        private mutating func value(depth: Int) throws -> CompanyJSON {
            guard depth < 256 else { throw ParseError() }
            space()
            guard at < bytes.count else { throw ParseError() }
            switch bytes[at] {
            case UInt8(ascii: "{"):
                at += 1
                var fields = Fields()
                if take(UInt8(ascii: "}")) { return .object(fields) }
                repeat {
                    space()
                    let key = try string()
                    guard take(UInt8(ascii: ":")) else { throw ParseError() }
                    fields[key] = try value(depth: depth + 1)
                } while take(UInt8(ascii: ","))
                guard take(UInt8(ascii: "}")) else { throw ParseError() }
                return .object(fields)
            case UInt8(ascii: "["):
                at += 1
                var values: [CompanyJSON] = []
                if take(UInt8(ascii: "]")) { return .array(values) }
                repeat { values.append(try value(depth: depth + 1)) } while take(UInt8(ascii: ","))
                guard take(UInt8(ascii: "]")) else { throw ParseError() }
                return .array(values)
            case UInt8(ascii: "\""): return .string(try string())
            case UInt8(ascii: "t"): return try word("true", .bool(true))
            case UInt8(ascii: "f"): return try word("false", .bool(false))
            case UInt8(ascii: "n"): return try word("null", .null)
            default:
                let start = at
                while at < bytes.count, "+-.eE0123456789".utf8.contains(bytes[at]) { at += 1 }
                let raw = String(decoding: bytes[start..<at], as: UTF8.self)
                guard !raw.isEmpty, Double(raw) != nil else { throw ParseError() }
                return .number(raw)
            }
        }

        private mutating func hex() throws -> UInt32 {
            guard at + 4 <= bytes.count,
                  let value = UInt32(String(decoding: bytes[at..<(at + 4)], as: UTF8.self), radix: 16) else { throw ParseError() }
            at += 4
            return value
        }

        private mutating func string() throws -> String {
            guard at < bytes.count, bytes[at] == UInt8(ascii: "\"") else { throw ParseError() }
            at += 1
            var out: [UInt8] = []
            while at < bytes.count {
                let byte = bytes[at]
                at += 1
                if byte == UInt8(ascii: "\"") { return String(decoding: out, as: UTF8.self) }
                guard byte == UInt8(ascii: "\\") else { out.append(byte); continue }
                guard at < bytes.count else { throw ParseError() }
                let code = bytes[at]
                at += 1
                switch code {
                case UInt8(ascii: "n"): out.append(0x0A)
                case UInt8(ascii: "r"): out.append(0x0D)
                case UInt8(ascii: "t"): out.append(0x09)
                case UInt8(ascii: "b"): out.append(0x08)
                case UInt8(ascii: "f"): out.append(0x0C)
                case UInt8(ascii: "\""), UInt8(ascii: "\\"), UInt8(ascii: "/"): out.append(code)
                case UInt8(ascii: "u"):
                    var scalar = try hex()
                    if (0xD800..<0xDC00).contains(scalar), at + 6 <= bytes.count,
                       bytes[at] == UInt8(ascii: "\\"), bytes[at + 1] == UInt8(ascii: "u") {
                        let back = at
                        at += 2
                        let low = try hex()
                        if (0xDC00..<0xE000).contains(low) {
                            scalar = 0x10000 + (scalar - 0xD800) << 10 + (low - 0xDC00)
                        } else {
                            at = back
                        }
                    }
                    // Half of a pair on its own is not text; it becomes the replacement mark.
                    out.append(contentsOf: Array(String(Character(Unicode.Scalar(scalar) ?? "\u{FFFD}")).utf8))
                default: throw ParseError()
                }
            }
            throw ParseError()
        }
    }
}
