import AppKit
import Contacts
import CoreLocation
import EventKit
import Foundation

/// Allternit native host (native-mac PLAN step 6). No Dock icon, no window
/// (LSUIElement). Two modes:
/// - default: answers `device.*` on the Unix socket (contract
///   CONTRACT-device-mac §2) and runs the App Intents in MacAppIntents.swift;
/// - `--request <capability>`: asks macOS for one permission, prints one
///   JSON line and exits (contract Frozen block, §5). No socket.
@main
enum HostMain {
    @MainActor static var host: Host?

    @MainActor static func main() {
        let args = CommandLine.arguments
        if let i = args.firstIndex(of: "--request") {
            PermissionRequest.run(i + 1 < args.count ? args[i + 1] : "")
        }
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
        host.widget.start()
        let app = NSApplication.shared
        app.setActivationPolicy(.accessory)
        app.run()
    }
}

@MainActor
final class Host {
    /// Host protocol version, `describe.version` (contract §10). Absent = spike.
    static let protocolVersion = 1

    var server: SocketServer?

    let switches = MacSwitchStore.shared

    /// The "Allternit Today" widget's data (step 16).
    lazy var widget = WidgetSnapshotWriter(host: self)

    let registry = NativeCapabilityRegistry(
        providers: [CalendarProvider(), RemindersProvider(), ContactsProvider(), LocationProvider()],
        isSwitchOn: { id in MacSwitchStore.shared.isOn(id) })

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
            } else if method == "device.access.set" {
                result = try switches.handleSet(params)
                widget.refreshSoon()
            } else if registry.handles(method) {
                // The registry checks principal, then the switch (re-read on
                // every call), then the provider checks OS access.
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

    /// Same envelope and core keys as the iPhone's `device.describe` (contract §1).
    private func describe() -> [String: Any] {
        let os = ProcessInfo.processInfo.operatingSystemVersion
        return [
            "ok": true, "route": "official", "verified": true,
            "version": Self.protocolVersion,
            "detail": [
                "device": "mac",
                "serial": "mac:\(Self.installID())",
                "os": "macOS \(os.majorVersion).\(os.minorVersion).\(os.patchVersion)",
                "foreground": false,
                "access": switches.snapshot,
                "capabilities": registry.describeSnapshot,
            ] as [String: Any],
        ]
    }

    /// Made once per install, kept in the App Group defaults (key `installID`)
    /// so Desktop and the host read the same id (contract §1).
    static func installID() -> String {
        let defaults = MacAppGroup.defaults
        if let id = defaults.string(forKey: "installID"), !id.isEmpty { return id }
        let id = UUID().uuidString.lowercased()
        defaults.set(id, forKey: "installID")
        return id
    }

    private static func encode(_ object: [String: Any]) -> Data {
        (try? JSONSerialization.data(withJSONObject: object, options: [.sortedKeys]))
            ?? Data(#"{"id":null,"error":{"code":"device_failed","message":"Could not encode the reply."}}"#.utf8)
    }
}

/// `--request <capability>` (contract Frozen block, §5). Desktop runs
/// `open -n -W --stdout <file> <host> --args --request <capability>` so
/// LaunchServices starts the host as a foreground process credited to the
/// outer bundle, which can raise the privacy prompt (a launchd-started host
/// cannot). Prints exactly one line `{"capability","status"}` with status
/// `granted|denied|restricted|not_determined`, also stores it in the App Group
/// defaults (`permission.<capability>.status`), and exits 0 when granted,
/// 1 otherwise, 2 for an unknown capability.
@MainActor
enum PermissionRequest {
    /// The person may take a while to answer; after this the current status
    /// (usually `not_determined`) is reported.
    private static let answerTimeout: UInt64 = 300_000_000_000

    static func run(_ capability: String) -> Never {
        guard DeviceAccessKind(rawValue: capability) != nil else {
            finish(capability, "not_determined", code: 2)
        }
        let app = NSApplication.shared
        app.setActivationPolicy(.accessory)
        Task { @MainActor in
            app.activate()
            let timeout = Task { @MainActor in
                try? await Task.sleep(nanoseconds: answerTimeout)
                if !Task.isCancelled { finish(capability, status(capability)) }
            }
            await ask(capability)
            timeout.cancel()
            finish(capability, status(capability))
        }
        app.run()
        exit(2)
    }

    /// Asks only when macOS has not been asked yet; the OS never asks twice.
    private static func ask(_ capability: String) async {
        switch capability {
        case "calendar":
            if EKEventStore.authorizationStatus(for: .event) == .notDetermined {
                _ = try? await EKEventStore().requestFullAccessToEvents()
            }
        case "reminders":
            if EKEventStore.authorizationStatus(for: .reminder) == .notDetermined {
                _ = try? await EKEventStore().requestFullAccessToReminders()
            }
        case "contacts":
            if CNContactStore.authorizationStatus(for: .contacts) == .notDetermined {
                _ = try? await CNContactStore().requestAccess(for: .contacts)
            }
        case "location":
            _ = await DeviceLocator.shared.requestWhenInUse()
        default:
            break
        }
    }

    static func status(_ capability: String) -> String {
        switch capability {
        case "calendar": return eventKit(EKEventStore.authorizationStatus(for: .event))
        case "reminders": return eventKit(EKEventStore.authorizationStatus(for: .reminder))
        case "contacts":
            let s = CNContactStore.authorizationStatus(for: .contacts)
            switch s {
            case .authorized: return "granted"
            case .denied: return "denied"
            case .restricted: return "restricted"
            case .notDetermined: return "not_determined"
            @unknown default: return s.rawValue == 4 ? "granted" : "denied" // 4 = limited
            }
        case "location":
            switch DeviceLocator.shared.authorizationStatus {
            case .authorizedAlways: return "granted" // macOS reports when-in-use as always
            case .denied: return "denied"
            case .restricted: return "restricted"
            case .notDetermined: return "not_determined"
            @unknown default: return "denied"
            }
        default: return "not_determined"
        }
    }

    /// Write-only calendar access cannot list, so it counts as denied.
    private static func eventKit(_ s: EKAuthorizationStatus) -> String {
        switch s {
        case .fullAccess, .authorized: return "granted"
        case .restricted: return "restricted"
        case .notDetermined: return "not_determined"
        default: return "denied"
        }
    }

    private static func finish(_ capability: String, _ status: String, code: Int32? = nil) -> Never {
        if DeviceAccessKind(rawValue: capability) != nil {
            MacAppGroup.defaults.set(status, forKey: "permission.\(capability).status")
        }
        let line = (try? JSONSerialization.data(withJSONObject: ["capability": capability, "status": status],
                                                 options: [.sortedKeys])) ?? Data()
        FileHandle.standardOutput.write(line + Data("\n".utf8))
        exit(code ?? (status == "granted" ? 0 : 1))
    }
}
