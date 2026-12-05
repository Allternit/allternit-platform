import Foundation

/// Debug-only storage for the Native Bridge P0 probe (plan §4, T1-T10).
/// Everything lands in Application Support/NativeBridgeProbe/.
/// Works only in Debug builds and TestFlight installs; an App Store install
/// gets no screen and the intents refuse (Eoj 2026-12-04: run P0 via TestFlight).
enum NBProbeStore {
    static var isAvailable: Bool {
        #if DEBUG
        return true
        #else
        return Bundle.main.appStoreReceiptURL?.lastPathComponent == "sandboxReceipt"
        #endif
    }

    static let unavailableMessage = "The Native Bridge probe only runs in TestFlight builds."

    struct Capture: Identifiable {
        let id: String
        let name: String
        let bytes: Int
        let date: Date
        let preview: String
    }

    /// Test-send target for T7, set by hand on the NB Probe screen (Eoj's own
    /// number or Apple ID). nil means Get Pending Actions returns nothing.
    static var testRecipient: String? {
        get {
            let v = UserDefaults.standard.string(forKey: "nbProbe.recipient")?.trimmingCharacters(in: .whitespacesAndNewlines)
            return (v?.isEmpty ?? true) ? nil : v
        }
        set { UserDefaults.standard.set(newValue, forKey: "nbProbe.recipient") }
    }

    static var testBody: String {
        get { UserDefaults.standard.string(forKey: "nbProbe.body") ?? "Allternit probe test" }
        set { UserDefaults.standard.set(newValue, forKey: "nbProbe.body") }
    }

    static var directory: URL {
        let base = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        let dir = base.appendingPathComponent("NativeBridgeProbe", isDirectory: true)
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        return dir
    }

    private static func stamp() -> String {
        let f = DateFormatter()
        f.locale = Locale(identifier: "en_US_POSIX")
        f.dateFormat = "yyyyMMdd-HHmmss-SSS"
        return f.string(from: Date())
    }

    /// Rough guess at how many fields a pasted capture has: JSON array/object
    /// count, else non-empty lines.
    static func fieldCountGuess(_ data: Data) -> Int {
        if let obj = try? JSONSerialization.jsonObject(with: data) {
            if let arr = obj as? [Any] { return arr.count }
            if let dict = obj as? [String: Any] { return dict.count }
        }
        let text = String(decoding: data, as: UTF8.self)
        return text.split(whereSeparator: \.isNewline).filter { !$0.trimmingCharacters(in: .whitespaces).isEmpty }.count
    }

    @discardableResult
    static func write(kind: String, ext: String = "txt", header: [String: String], body: Data) -> (name: String, summary: String) {
        let name = "\(stamp())-\(kind).\(ext)"
        var out = Data()
        for (k, v) in header.sorted(by: { $0.key < $1.key }) { out.append(Data("# \(k): \(v)\n".utf8)) }
        out.append(Data("# bytes: \(body.count)\n# fields_guess: \(fieldCountGuess(body))\n---\n".utf8))
        out.append(body)
        try? out.write(to: directory.appendingPathComponent(name), options: .atomic)
        return (name, "\(name): \(body.count) bytes, ~\(fieldCountGuess(body)) fields")
    }

    static func captures() -> [Capture] {
        let urls = (try? FileManager.default.contentsOfDirectory(
            at: directory, includingPropertiesForKeys: [.fileSizeKey, .contentModificationDateKey])) ?? []
        return urls.compactMap { url -> Capture? in
            let v = try? url.resourceValues(forKeys: [.fileSizeKey, .contentModificationDateKey])
            guard let data = try? Data(contentsOf: url) else { return nil }
            return Capture(id: url.lastPathComponent, name: url.lastPathComponent,
                           bytes: v?.fileSize ?? data.count, date: v?.contentModificationDate ?? .distantPast,
                           preview: String(String(decoding: data, as: UTF8.self).prefix(500)))
        }.sorted { $0.date > $1.date }
    }

    static func clear() {
        let urls = (try? FileManager.default.contentsOfDirectory(at: directory, includingPropertiesForKeys: nil)) ?? []
        urls.forEach { try? FileManager.default.removeItem(at: $0) }
    }
}
