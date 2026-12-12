import Combine
import CoreLocation
import Foundation
import UIKit

/// Shares the truck's position with the customer's tracking page, only while one of
/// the driver's stops is `en_route` (Delivery crew contract §2 and §16).
///
/// This is separate from `DeviceAccessService`'s one-shot `device.location.get`, which is
/// unchanged. Rules:
/// - Starts only after native human confirmation and permission, when `GET /today` shows a stop in `en_route` on a route that lists this
///   person as a driver. Owners and dispatchers who are not drivers never start it.
/// - `allowsBackgroundLocationUpdates` is true only while tracking; the blue status-bar
///   indicator shows (`showsBackgroundLocationIndicator`).
/// - Stops on Delivered, route end, or a 403/409 from `POST /pings`, and at sign-out.
/// - Posts at most one ping per 5 s, in batches every 20 s (1 to 20 per call).
/// - Nothing is stored on the phone beyond the in-memory batch.
@MainActor
final class DeliveryLocationService: NSObject, CLLocationManagerDelegate {
    static let shared = DeliveryLocationService()

    static let minPingInterval: TimeInterval = 5
    static let flushInterval: TimeInterval = 20
    static let maxBatch = 20
    /// The server drops accuracy over 200 m; do not send those.
    static let maxAccuracy: CLLocationAccuracy = 200

    private let manager = CLLocationManager()
    private let client: DeliveryClient
    private var workspace: DeliveryWorkspace?
    private var routeId: String?
    private var stopId: String?
    private var buffer: [DeliveryClient.Ping] = []
    private var lastKept: Date = .distantPast
    private var flushTask: Task<Void, Never>?
    private var refreshing = false
    private var permissionReply: CheckedContinuation<Bool, Never>?
    private var consentGeneration = 0
    private var consent: (workspace: String, route: String, stop: String)?
    private var authCancellable: AnyCancellable?
    private let formatter: ISO8601DateFormatter = {
        let f = ISO8601DateFormatter()
        f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return f
    }()

    private(set) var isTracking = false

    init(client: DeliveryClient = .shared) {
        self.client = client
        super.init()
        manager.delegate = self
        manager.desiredAccuracy = kCLLocationAccuracyNearestTenMeters
        manager.distanceFilter = 20
        manager.activityType = .automotiveNavigation
        manager.pausesLocationUpdatesAutomatically = false
        // Sign-out ends tracking.
        authCancellable = AuthManager.shared.$isSignedIn.sink { [weak self] signedIn in
            if !signedIn { Task { @MainActor in self?.stop() } }
        }
        NotificationCenter.default.addObserver(forName: UIApplication.didBecomeActiveNotification, object: nil, queue: .main) { [weak self] _ in
            Task { @MainActor in await self?.refresh() }
        }
    }

    // MARK: Start / stop

    /// Called only after the native host shows a human location-sharing confirmation.
    func enable(workspaceId: String, routeId: String, stopId: String) async throws {
        consentGeneration += 1
        let generation = consentGeneration
        guard AuthManager.shared.isSignedIn, let userId = AuthManager.shared.currentUserId,
              OutboxStore.deliveryWorkspaceId == workspaceId,
              let workspace = try await client.workspaces().first(where: { $0.id == workspaceId }) else {
            throw DeliveryError(status: 403, code: "forbidden", message: "Choose this workspace before sharing location.")
        }
        let stops = try await client.todayStops(workspace: workspace, userId: userId)
        guard stops.contains(where: { $0.routeId == routeId && $0.stopId == stopId && $0.status == "en_route" }) else {
            throw DeliveryError(status: 409, code: "not_en_route", message: "You are not driving this en-route stop.")
        }
        if manager.authorizationStatus == .notDetermined {
            let allowed = await withCheckedContinuation { (reply: CheckedContinuation<Bool, Never>) in
                guard permissionReply == nil else { reply.resume(returning: false); return }
                permissionReply = reply
                manager.requestWhenInUseAuthorization()
            }
            guard allowed else { throw DeliveryError(status: 403, code: "permission_denied", message: "Location sharing remains off without permission.") }
        }
        guard manager.authorizationStatus != .denied, manager.authorizationStatus != .restricted else {
            throw DeliveryError(status: 403, code: "permission_denied", message: "Enable location permission in Settings before sharing.")
        }
        guard generation == consentGeneration else { throw DeliveryError(status: 409, code: "cancelled", message: "Location request was cancelled.") }
        stop()
        consent = (workspaceId, routeId, stopId)
        begin(workspace: workspace, routeId: routeId, stopId: stopId)
    }


    /// Maintains an existing stop-scoped consent; never acquires a new grant from status refresh.
    /// Called on foreground and after a tool call from the Delivery app.
    func refresh() async {
        guard !refreshing else { return }
        guard let consent, AuthManager.shared.isSignedIn, let userId = AuthManager.shared.currentUserId, OutboxStore.deliveryWorkspaceId == consent.workspace else { stop(); return }
        refreshing = true
        defer { refreshing = false }
        do {
            guard let workspace = try await client.workspace(roles: ["owner", "dispatcher", "driver"]) else { stop(); return }
            let stops = try await client.todayStops(workspace: workspace, userId: userId)
            if let active = stops.first(where: { $0.status == "en_route" && $0.routeId == consent.route && $0.stopId == consent.stop }) {
                begin(workspace: workspace, routeId: active.routeId, stopId: active.stopId)
            } else {
                stop()
            }
        } catch let error as DeliveryError where error.status == 403 || error.status == 404 {
            stop()
        } catch {
            // A network blip while tracking keeps tracking; the next ping answers 409 if the stop ended.
        }
    }

    private func begin(workspace: DeliveryWorkspace, routeId: String, stopId: String) {
        if isTracking, self.stopId == stopId { return }
        if isTracking { buffer.removeAll() }
        self.workspace = workspace
        self.routeId = routeId
        self.stopId = stopId
        switch manager.authorizationStatus {
        case .notDetermined:
            manager.requestWhenInUseAuthorization()
        case .denied, .restricted:
            return
        default: break
        }
        isTracking = true
        manager.allowsBackgroundLocationUpdates = true
        manager.showsBackgroundLocationIndicator = true
        manager.startUpdatingLocation()
        flushTask?.cancel()
        flushTask = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: UInt64(Self.flushInterval * 1_000_000_000))
                guard !Task.isCancelled else { return }
                await self?.flush()
            }
        }
    }

    /// Ends tracking and drops anything not yet sent.
    func stop() {
        consentGeneration += 1
        let reply = permissionReply
        permissionReply = nil
        reply?.resume(returning: false)
        consent = nil
        flushTask?.cancel()
        flushTask = nil
        manager.stopUpdatingLocation()
        manager.allowsBackgroundLocationUpdates = false
        manager.showsBackgroundLocationIndicator = false
        isTracking = false
        buffer.removeAll()
        workspace = nil
        routeId = nil
        stopId = nil
    }

    // MARK: Pings

    private func flush() async {
        guard isTracking, let workspace, let routeId, let stopId, !buffer.isEmpty else { return }
        let batch = Array(buffer.prefix(Self.maxBatch))
        do {
            try await client.postPings(routeId: routeId, stopId: stopId, pings: batch, workspace: workspace)
            buffer.removeFirst(min(batch.count, buffer.count))
        } catch let error as DeliveryError {
            switch error.status {
            case 403, 409:
                // Not en_route any more (Delivered, route finished, reassigned) or no access.
                stop()
                await refresh()
            case 429, 0:
                // Keep the batch for the next round, never more than two batches in memory.
                if buffer.count > 2 * Self.maxBatch { buffer.removeFirst(buffer.count - 2 * Self.maxBatch) }
            default:
                buffer.removeFirst(min(batch.count, buffer.count))
            }
        } catch {
            buffer.removeFirst(min(batch.count, buffer.count))
        }
    }

    nonisolated func locationManager(_ manager: CLLocationManager, didUpdateLocations locations: [CLLocation]) {
        Task { @MainActor in
            guard self.isTracking else { return }
            for location in locations {
                guard location.horizontalAccuracy >= 0, location.horizontalAccuracy <= Self.maxAccuracy else { continue }
                // The server drops pings older than 60 s.
                guard abs(location.timestamp.timeIntervalSinceNow) < 55 else { continue }
                guard location.timestamp.timeIntervalSince(self.lastKept) >= Self.minPingInterval else { continue }
                self.lastKept = location.timestamp
                self.buffer.append(DeliveryClient.Ping(
                    lat: location.coordinate.latitude, lng: location.coordinate.longitude,
                    accuracy_m: location.horizontalAccuracy, at: self.formatter.string(from: location.timestamp)))
            }
            if self.buffer.count >= Self.maxBatch { await self.flush() }
        }
    }

    nonisolated func locationManagerDidChangeAuthorization(_ manager: CLLocationManager) {
        // Read the status here: CLLocationManager is not Sendable, so it must not cross to the main actor.
        let status = manager.authorizationStatus
        Task { @MainActor in
            if status != .notDetermined {
                let reply = self.permissionReply
                self.permissionReply = nil
                reply?.resume(returning: status == .authorizedWhenInUse || status == .authorizedAlways)
            }
            switch status {
            case .authorizedWhenInUse, .authorizedAlways:
                if self.consent != nil { await self.refresh() }
            case .denied, .restricted:
                self.stop()
            default: break
            }
        }
    }

    nonisolated func locationManager(_ manager: CLLocationManager, didFailWithError error: Error) {
        // Transient failures (no fix yet) are normal; denial is handled by the authorization callback.
    }
}
