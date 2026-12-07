import Combine
import Contacts
import CoreLocation
import EventKit
import Foundation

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
    case notDetermined, granted, denied, restricted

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

    init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
        for kind in DeviceAccessKind.allCases {
            enabled[kind] = defaults.bool(forKey: Self.key(kind))
        }
        refresh()
    }

    private static func key(_ kind: DeviceAccessKind) -> String { "deviceAccess.\(kind.rawValue)" }

    /// Re-reads the iOS permission state (call when the app becomes active:
    /// the person may have changed it in the Settings app).
    func refresh() {
        // Location is read off the main thread; a changed answer runs refresh again.
        LocationAccessCache.shared.refresh { [weak self] in self?.refresh() }
        for kind in DeviceAccessKind.allCases {
            system[kind] = Self.systemAccess(kind)
        }
        // A permission revoked in iOS Settings turns our switch off too. Location
        // waits for its first real answer, so launch never turns it off by mistake.
        for kind in DeviceAccessKind.allCases where enabled[kind] == true && system[kind] != .granted {
            if kind == .location, LocationAccessCache.shared.cachedAccess == nil { continue }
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
        if kind == .location { _ = await LocationAccessCache.shared.reload() }
        var state = Self.systemAccess(kind)
        if state == .notDetermined {
            _ = await Self.request(kind)
            if kind == .location { _ = await LocationAccessCache.shared.reload() }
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
        // Never asked on the calling thread: see LocationAccessCache.
        case .location: return LocationAccessCache.shared.cachedAccess ?? .notDetermined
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

/// The location permission, read off the main thread. `CLLocationManager()
/// .authorizationStatus` waits on a synchronous call to locationd, and
/// `DeviceAccessStore.shared` is first built from `AppPhoneService.setForeground`
/// at launch. A slow locationd parked the main thread there for good (12-06,
/// busy Simulator: nothing on the main actor ran again, so the bot list never
/// loaded). Like `HomeAccessService.cachedAccess`: callers read the last answer
/// at once and a background read keeps it current.
final class LocationAccessCache: @unchecked Sendable {
    static let shared = LocationAccessCache()

    private let lock = NSLock()
    private var last: DeviceSystemAccess?
    private let queue = DispatchQueue(label: "com.allternit.device-access.location", qos: .utility)

    /// The last answer; nil until the first read finishes.
    var cachedAccess: DeviceSystemAccess? {
        lock.lock(); defer { lock.unlock() }
        return last
    }

    /// Reads again in the background; `changed` runs on the main actor when
    /// the answer differs from the last one.
    func refresh(changed: (@MainActor @Sendable () -> Void)? = nil) {
        queue.async { [self] in
            let fresh = Self.read()
            lock.lock()
            let old = last
            last = fresh
            lock.unlock()
            if fresh != old, let changed { Task { @MainActor in changed() } }
        }
    }

    /// Reads now in the background and waits for the answer (after a prompt).
    func reload() async -> DeviceSystemAccess {
        await withCheckedContinuation { (continuation: CheckedContinuation<DeviceSystemAccess, Never>) in
            queue.async { [self] in
                let fresh = Self.read()
                lock.lock()
                last = fresh
                lock.unlock()
                continuation.resume(returning: fresh)
            }
        }
    }

    private static func read() -> DeviceSystemAccess {
        switch CLLocationManager().authorizationStatus {
        case .authorizedWhenInUse, .authorizedAlways: return .granted
        case .notDetermined: return .notDetermined
        case .restricted: return .restricted
        case .denied: return .denied
        @unknown default: return .denied
        }
    }
}
