import Combine
import Contacts
import CoreLocation
import EventKit
import Foundation
import os

/// What a bot can reach on the phone through Device Access. No Health, by
/// design. `shortcuts` and `home` are Phone Use's official actions
/// (contract §3.1): the person's own shortcuts, and HomeKit. `location` is
/// when-in-use only and approximate unless the person allows precise.
/// `messages` is Messages on your iPhone (Native Bridge, contract
/// CONTRACT-native-bridge-2026-12-04 §4): bots read only the chats the person
/// picked on this iPhone (MessageStore share flags), and every text they want
/// to send asks first. No iOS permission: this switch and the chat list are the gates.
enum DeviceAccessKind: String, CaseIterable, Identifiable, Sendable {
    case calendar, reminders, contacts, shortcuts, home, location, messages

    var id: String { rawValue }

    var title: String {
        switch self {
        case .calendar: return "Calendar"
        case .reminders: return "Reminders"
        case .contacts: return "Contacts"
        case .shortcuts: return "Shortcuts"
        case .home: return "Home"
        case .location: return "Location"
        case .messages: return "Messages"
        }
    }

    var systemImage: String {
        switch self {
        case .calendar: return "calendar"
        case .reminders: return "checklist"
        case .contacts: return "person.crop.circle"
        case .shortcuts: return "square.2.layers.3d"
        case .home: return "house"
        case .location: return "location"
        case .messages: return "message"
        }
    }

    var detail: String {
        switch self {
        case .calendar: return "Bots can read your events, add new ones and delete them. Each new or deleted event needs your approval on your computer."
        case .reminders: return "Bots can read your reminders, add new ones and change them. Each new or changed reminder needs your approval on your computer."
        case .contacts: return "Bots can search your contacts by name. Read only."
        case .shortcuts: return "Bots can run your shortcuts on this iPhone. Anything that sends a message, mail or call needs your approval on your computer first."
        case .home: return "Bots can see your Home accessories and scenes, switch lights and run scenes. Locks, garage doors and alarms need your approval on your computer first."
        case .location: return "Lets Gizzi see roughly where you are when you ask. Precise location asks each time."
        case .messages: return "Messages on your iPhone. Bots can read only the chats you pick, and sending a text asks you every time."
        }
    }
}

/// What iOS itself says about the app's access, apart from our own switch.
enum DeviceSystemAccess: Equatable, Sendable {
    /// iOS has not answered yet (location answers through its delegate, never
    /// by a blocking read at launch). Nothing is granted or revoked meanwhile.
    case unknown, notDetermined, granted, denied, restricted

    var isDeniedByUser: Bool { self == .denied || self == .restricted }
}

/// Per-type switches (off by default, saved on this device) plus the real iOS
/// permission state. A type reaches a bot only when the switch is on AND iOS
/// has granted access; the Desktop and the node are told exactly that.
@MainActor
final class DeviceAccessStore: ObservableObject {
    static let shared = DeviceAccessStore()

    @Published private(set) var enabled: [DeviceAccessKind: Bool] = [:]
    @Published private(set) var system: [DeviceAccessKind: DeviceSystemAccess] = [:]

    private let defaults: UserDefaults
    private var locationMonitor: LocationAuthMonitor?

    init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
        for kind in DeviceAccessKind.allCases {
            enabled[kind] = defaults.bool(forKey: Self.key(kind))
        }
        // Location answers later, through the delegate; until then it is .unknown.
        locationMonitor = LocationAuthMonitor { [weak self] in self?.refresh() }
        refresh()
    }

    private static func key(_ kind: DeviceAccessKind) -> String { "deviceAccess.\(kind.rawValue)" }

    /// Re-reads the iOS permission state (call when the app becomes active:
    /// the person may have changed it in the Settings app).
    func refresh() {
        for kind in DeviceAccessKind.allCases {
            system[kind] = Self.systemAccess(kind)
        }
        // A permission revoked in iOS Settings turns our switch off too.
        for kind in DeviceAccessKind.allCases where enabled[kind] == true && system[kind] != .granted && system[kind] != .unknown {
            store(kind, false)
        }
        AppPhoneService.shared.deviceAccessChanged()
    }

    /// True when a bot may use this type right now.
    func isAllowed(_ kind: DeviceAccessKind) -> Bool {
        enabled[kind] == true && Self.systemAccess(kind) == .granted
    }

    /// Both gates for the control socket's `state` frame.
    var allowedSnapshot: [String: Bool] {
        Dictionary(uniqueKeysWithValues: DeviceAccessKind.allCases.map { ($0.rawValue, isAllowed($0)) })
    }

    /// Turning a type on asks iOS the first time. Denied leaves it off.
    func setEnabled(_ kind: DeviceAccessKind, _ on: Bool) async {
        guard on else {
            store(kind, false)
            refresh()
            return
        }
        var state = Self.systemAccess(kind)
        if state == .notDetermined || state == .unknown {
            _ = await Self.request(kind)
            state = Self.systemAccess(kind)
        }
        store(kind, state == .granted)
        refresh()
    }

    /// Signing out or unpairing: nothing stays switched on.
    func disableAll() {
        for kind in DeviceAccessKind.allCases { store(kind, false) }
        refresh()
    }

    private func store(_ kind: DeviceAccessKind, _ value: Bool) {
        enabled[kind] = value
        defaults.set(value, forKey: Self.key(kind))
    }

    // MARK: - iOS permission state

    nonisolated static func systemAccess(_ kind: DeviceAccessKind) -> DeviceSystemAccess {
        switch kind {
        case .calendar: return map(EKEventStore.authorizationStatus(for: .event))
        case .reminders: return map(EKEventStore.authorizationStatus(for: .reminder))
        case .contacts:
            switch CNContactStore.authorizationStatus(for: .contacts) {
            case .authorized: return .granted
            case .notDetermined: return .notDetermined
            case .restricted: return .restricted
            case .denied: return .denied
            @unknown default:
                // iOS 18 "limited" access still lets a search run.
                return CNContactStore.authorizationStatus(for: .contacts).rawValue == 4 ? .granted : .denied
            }
        // Running a shortcut needs no iOS permission: the switch is the gate.
        // Messages arrive through the import shortcut; the switch and the
        // chats picked on this iPhone are the gates.
        case .shortcuts, .messages: return .granted
        case .home: return HomeAccessService.cachedAccess
        case .location:
            return LocationAuthMonitor.cached
        }
    }

    /// Only full access reads events; write-only is not enough for list.
    private nonisolated static func map(_ status: EKAuthorizationStatus) -> DeviceSystemAccess {
        switch status {
        case .fullAccess: return .granted
        case .notDetermined: return .notDetermined
        case .restricted: return .restricted
        case .denied, .writeOnly: return .denied
        case .authorized: return .granted
        @unknown default: return .denied
        }
    }

    private nonisolated static func request(_ kind: DeviceAccessKind) async -> Bool {
        switch kind {
        case .calendar: return (try? await EKEventStore().requestFullAccessToEvents()) ?? false
        case .reminders: return (try? await EKEventStore().requestFullAccessToReminders()) ?? false
        case .contacts: return (try? await CNContactStore().requestAccess(for: .contacts)) ?? false
        case .shortcuts, .messages: return true
        case .home: return await HomeAccessService.shared.requestAccess()
        case .location: return await DeviceLocator.shared.requestWhenInUse()
        }
    }
}

/// Location permission without a blocking read. A CLLocationManager reports
/// its status through `locationManagerDidChangeAuthorization`, which fires
/// once the location service answers; until then the answer is `.unknown`.
/// The simulator's locationd (and a slow one on a phone) used to freeze the
/// launch when the status was read synchronously on the main thread.
@MainActor
final class LocationAuthMonitor: NSObject, CLLocationManagerDelegate {
    nonisolated private static let state = OSAllocatedUnfairLock<DeviceSystemAccess>(initialState: .unknown)

    /// Last answer from CoreLocation; `.unknown` until the first delegate call.
    nonisolated static var cached: DeviceSystemAccess { state.withLock { $0 } }

    nonisolated static func publish(_ status: CLAuthorizationStatus) {
        let value: DeviceSystemAccess
        switch status {
        case .authorizedWhenInUse, .authorizedAlways: value = .granted
        case .notDetermined: value = .notDetermined
        case .restricted: value = .restricted
        case .denied: value = .denied
        @unknown default: value = .denied
        }
        state.withLock { $0 = value }
    }

    private let manager = CLLocationManager()
    private let onChange: @MainActor () -> Void

    init(onChange: @escaping @MainActor () -> Void) {
        self.onChange = onChange
        super.init()
        // Setting the delegate makes CoreLocation call back with the status.
        manager.delegate = self
    }

    nonisolated func locationManagerDidChangeAuthorization(_ manager: CLLocationManager) {
        let status = manager.authorizationStatus
        Self.publish(status)
        MainActor.assumeIsolated { self.onChange() }
    }
}
