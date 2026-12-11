import AppKit
import Foundation

/// Allternit native host (spike, PLAN step 1). No Dock icon, no window
/// (LSUIElement). Answers `device.describe` and `device.calendar.list` on
/// the Unix socket, and runs the App Intents in SpikeIntent.swift.
@main
enum HostMain {
    @MainActor static var host: Host?

    @MainActor static func main() {
        // Spike: D7 makes Desktop Settings own the switches. Until then
        // Calendar is on so a call reaches EventKit.
        UserDefaults.standard.register(defaults: ["deviceAccess.calendar": true])
        let host = Host()
        Self.host = host
        let server = SocketServer(path: SocketServer.defaultPath()) { line in await host.handle(line) }
        do {
            try server.start()
            NSLog("[native-host] listening on %@ (team %@)", server.path, server.team ?? "none, ad-hoc")
        } catch {
            NSLog("[native-host] socket failed: %@", String(describing: error))
            exit(1)
        }
        host.server = server
        let app = NSApplication.shared
        app.setActivationPolicy(.accessory)
        app.run()
    }
}

@MainActor
final class Host {
    var server: SocketServer?

    let registry = NativeCapabilityRegistry(
        providers: [SpikeCalendarProvider()],
        isSwitchOn: { id in
            guard let kind = DeviceAccessKind(rawValue: id) else { return false }
            return DeviceAccessStore.shared.isAllowed(kind)
        })

    func handle(_ line: Data) async -> Data {
        guard let request = (try? JSONSerialization.jsonObject(with: line)) as? [String: Any],
              let method = request["method"] as? String else {
            return Self.encode(["id": NSNull(), "error": ["code": "bad_request", "message": "Expected {id, method, params}."]])
        }
        let id = request["id"] ?? NSNull()
        let params = request["params"] as? [String: Any] ?? [:]
        do {
            let result: Any
            if method == "device.describe" {
                result = describe()
            } else if registry.handles(method) {
                result = try await registry.handle(method: method, params: params)
            } else {
                throw AppPhoneRPCError(code: "unknown_method", message: "Unknown method \(method)")
            }
            return Self.encode(["id": id, "result": result])
        } catch let error as AppPhoneRPCError {
            return Self.encode(["id": id, "error": ["code": error.code, "message": error.message]])
        } catch {
            return Self.encode(["id": id, "error": ["code": "device_failed", "message": error.localizedDescription]])
        }
    }

    /// Same envelope and core keys as the iPhone's `device.describe` (D1).
    private func describe() -> [String: Any] {
        let access = Dictionary(uniqueKeysWithValues: DeviceAccessKind.allCases.map {
            ($0.rawValue, DeviceAccessStore.shared.isAllowed($0))
        })
        let os = ProcessInfo.processInfo.operatingSystemVersion
        return [
            "ok": true, "route": "official", "verified": true,
            "detail": [
                "device": "mac",
                "serial": "mac:\(Self.installID())",
                "os": "macOS \(os.majorVersion).\(os.minorVersion).\(os.patchVersion)",
                "foreground": false,
                "access": access,
                "capabilities": registry.describeSnapshot,
            ] as [String: Any],
        ]
    }

    private static func installID() -> String {
        if let id = UserDefaults.standard.string(forKey: "installID") { return id }
        let id = UUID().uuidString.lowercased()
        UserDefaults.standard.set(id, forKey: "installID")
        return id
    }

    private static func encode(_ object: [String: Any]) -> Data {
        (try? JSONSerialization.data(withJSONObject: object, options: [.sortedKeys]))
            ?? Data(#"{"id":null,"error":{"code":"device_failed","message":"Could not encode the reply."}}"#.utf8)
    }
}
