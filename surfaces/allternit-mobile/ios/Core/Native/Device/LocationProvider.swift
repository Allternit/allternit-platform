import CoreLocation
import Foundation

/// `device.location.get` (contract CONTRACT-device-mac §3.1). Shared by the
/// iPhone app and the Mac host (PLAN D3). Approximate unless `precision` is
/// `precise` and the person allows full accuracy when the OS asks.
@MainActor
final class LocationProvider: NativeCapabilityProvider {
    let descriptor = NativeCapabilityDescriptor(
        id: "location",
        title: "Location",
        minOS: NativeDevice.minOS,
        methods: ["device.location.get"],
        methodsWithoutSwitch: [],
        requiredPermissions: ["location.whenInUse"],
        executionModes: [.nativeBridge])

    func availability() -> NativeCapabilityAvailability {
        let setup = NativeCapabilityAvailability.needsSetup(
            ["Allow Allternit to use your location when \(NativeDevice.osName) asks."])
        #if os(iOS)
        // The app's cached answer: reading CoreLocation synchronously on the
        // main thread used to freeze launch (LocationAuthMonitor).
        switch LocationAuthMonitor.cached {
        case .granted: return .available
        case .notDetermined: return setup
        default: return .permissionDenied
        }
        #else
        // macOS has no when-in-use status: a when-in-use grant reads as always.
        switch DeviceLocator.shared.authorizationStatus {
        case .authorizedAlways: return .available
        case .notDetermined: return setup
        default: return .permissionDenied
        }
        #endif
    }

    func invoke(method: String, params: [String: Any], caller: NativeCaller) async throws -> Any {
        try NativeDevice.requireAccess(availability(), title: descriptor.title) {
            // Ask without holding the socket open on the prompt.
            Task { @MainActor in _ = await DeviceLocator.shared.requestWhenInUse() }
        }
        guard method == "device.location.get" else {
            throw AppPhoneRPCError(code: "unknown_method", message: "Unknown method \(method)")
        }
        return try await Self.getLocation(params)
    }

    func describeSnapshot() -> [String: Any] {
        NativeDevice.describeSnapshot(descriptor, availability())
    }

    /// Approximate (the default): reduced accuracy, rounded to about 1 km,
    /// with city and region. Precise: full accuracy only when the person has
    /// it on or allows it for now when the OS asks; otherwise the answer stays
    /// approximate and says so in `precision`.
    private static func getLocation(_ p: [String: Any]) async throws -> Any {
        let wantsPrecise: Bool
        switch p["precision"] {
        case nil, is NSNull: wantsPrecise = false
        case let s as String where s == "approximate" || s == "precise": wantsPrecise = s == "precise"
        default: throw NativeDevice.bad("precision must be approximate or precise.")
        }
        let locator = DeviceLocator.shared
        let precise = wantsPrecise ? await locator.allowFullAccuracy() : false
        guard let fix = await locator.currentFix(precise: precise) else {
            throw AppPhoneRPCError(code: "device_failed", message: "This \(NativeDevice.name) could not find its location just now.")
        }
        var lat = fix.lat, lon = fix.lon, accuracy = fix.accuracy
        if !precise {
            // Two decimals is about 1.1 km of latitude.
            lat = (lat * 100).rounded() / 100
            lon = (lon * 100).rounded() / 100
            accuracy = max(accuracy, 1000)
        }
        var row: [String: Any] = [
            "lat": lat,
            "lon": lon,
            "accuracy_m": Int(accuracy.rounded()),
            "precision": precise ? "precise" : "approximate",
        ]
        let place = await locator.place(lat: lat, lon: lon)
        if let city = place.city { row["city"] = city }
        if let region = place.region { row["region"] = region }
        return row
    }
}

/// One-shot when-in-use location for `device.location.get`. Created on the
/// main thread, so CoreLocation calls the delegate there. Also used by
/// `DeviceAccessStore` to ask for location access on the iPhone.
@MainActor
final class DeviceLocator: NSObject {
    static let shared = DeviceLocator()

    struct Fix: Sendable { let lat: Double, lon: Double, accuracy: Double }

    /// The purpose key in Info.plist NSLocationTemporaryUsageDescriptionDictionary.
    private static let purposeKey = "PreciseAnswer"
    private static let fixTimeout: UInt64 = 15_000_000_000

    private let manager = CLLocationManager()
    private let geocoder = CLGeocoder()
    private var authWaiters: [CheckedContinuation<Void, Never>] = []
    private var fixWaiters: [UUID: CheckedContinuation<Fix?, Never>] = [:]

    override init() {
        super.init()
        manager.delegate = self
    }

    var authorizationStatus: CLAuthorizationStatus { manager.authorizationStatus }

    private var hasWhenInUse: Bool {
        #if os(iOS)
        manager.authorizationStatus == .authorizedWhenInUse || manager.authorizationStatus == .authorizedAlways
        #else
        manager.authorizationStatus == .authorizedAlways
        #endif
    }

    /// Asks the OS for when-in-use access the first time; true when granted.
    func requestWhenInUse() async -> Bool {
        if manager.authorizationStatus == .notDetermined {
            await withCheckedContinuation { (c: CheckedContinuation<Void, Never>) in
                authWaiters.append(c)
                manager.requestWhenInUseAuthorization()
            }
        }
        return hasWhenInUse
    }

    /// True when full accuracy is on, or the person allows it for now. The
    /// OS asks each time the app has only approximate location.
    func allowFullAccuracy() async -> Bool {
        if manager.accuracyAuthorization == .fullAccuracy { return true }
        await withCheckedContinuation { (c: CheckedContinuation<Void, Never>) in
            manager.requestTemporaryFullAccuracyAuthorization(withPurposeKey: Self.purposeKey) { @Sendable _ in c.resume() }
        }
        return manager.accuracyAuthorization == .fullAccuracy
    }

    func currentFix(precise: Bool) async -> Fix? {
        guard hasWhenInUse else { return nil }
        let token = UUID()
        return await withCheckedContinuation { (c: CheckedContinuation<Fix?, Never>) in
            fixWaiters[token] = c
            manager.desiredAccuracy = precise ? kCLLocationAccuracyBest : kCLLocationAccuracyReduced
            manager.requestLocation()
            Task { @MainActor [weak self] in
                try? await Task.sleep(nanoseconds: Self.fixTimeout)
                self?.fixWaiters.removeValue(forKey: token)?.resume(returning: nil)
            }
        }
    }

    /// City and region for a point; empty when the lookup fails.
    func place(lat: Double, lon: Double) async -> (city: String?, region: String?) {
        let names: [String?] = await withCheckedContinuation { (c: CheckedContinuation<[String?], Never>) in
            geocoder.reverseGeocodeLocation(CLLocation(latitude: lat, longitude: lon)) { @Sendable marks, _ in
                let mark = marks?.first
                c.resume(returning: [mark?.locality, mark?.administrativeArea ?? mark?.country])
            }
        }
        return (names[0], names[1])
    }

    fileprivate func authorizationChanged() {
        guard manager.authorizationStatus != .notDetermined else { return }
        let waiters = authWaiters
        authWaiters.removeAll()
        waiters.forEach { $0.resume() }
    }

    fileprivate func deliver(_ fix: Fix?) {
        let waiters = fixWaiters
        fixWaiters.removeAll()
        waiters.values.forEach { $0.resume(returning: fix) }
    }
}

extension DeviceLocator: CLLocationManagerDelegate {
    nonisolated func locationManagerDidChangeAuthorization(_ manager: CLLocationManager) {
        MainActor.assumeIsolated { self.authorizationChanged() }
    }

    nonisolated func locationManager(_ manager: CLLocationManager, didUpdateLocations locations: [CLLocation]) {
        guard let last = locations.last else { return }
        let fix = Fix(lat: last.coordinate.latitude, lon: last.coordinate.longitude, accuracy: last.horizontalAccuracy)
        MainActor.assumeIsolated { self.deliver(fix) }
    }

    nonisolated func locationManager(_ manager: CLLocationManager, didFailWithError error: Error) {
        // "Unknown for now" is not final: keep waiting until the timeout.
        if (error as? CLError)?.code == .locationUnknown { return }
        MainActor.assumeIsolated { self.deliver(nil) }
    }
}
