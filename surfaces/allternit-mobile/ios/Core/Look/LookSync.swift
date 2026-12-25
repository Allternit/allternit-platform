import Combine
import Foundation
import Network
import UIKit

/// Why something is "Saved on this device" only. `storageFull` and `photo`
/// concern photos; settings are saved.
enum LookDeviceReason: Equatable, Sendable { case signedOut, offline, unavailable, storageFull, photo }

enum LookSyncState: Equatable, Sendable {
    case saved, saving, device(LookDeviceReason)

    /// The panel's line; nil when there is nothing to say.
    var note: String? {
        switch self {
        case .saved: return nil
        case .saving: return "Saving"
        case .device: return "Saved on this device"
        }
    }
}

/// `/api/v1/account/look` on cloud-api with the Clerk session as Bearer, the
/// way `PadTemplatesClient` calls it.
///
/// - `GET` → the document or null.
/// - `PUT` `{ baseRev, doc }` → the saved document; 409's body is the current one (or null).
/// - `POST …/photos` (JPEG) → `{ id }`; `GET`/`DELETE …/photos/:id`.
struct LookClient: Sendable {
    static let path = "api/v1/account/look"

    struct Reply: Sendable {
        let status: Int
        let data: Data
        var ok: Bool { (200...299).contains(status) }
    }

    var baseURL: URL = AppConfig.cloudAPIBaseURL
    var session: URLSession = .shared
    var token: @Sendable () async -> String? = {
        guard let token = try? await AuthManager.shared.getToken(), !token.isEmpty else { return nil }
        return token
    }

    /// nil when the server could not be reached.
    func call(_ method: String, _ suffix: String = "", body: Data? = nil, type: String = "application/json") async -> Reply? {
        var request = URLRequest(url: baseURL.appendingPathComponent(Self.path + suffix))
        request.httpMethod = method
        request.timeoutInterval = 25
        // The photo cache is ours, and it is per person.
        request.cachePolicy = .reloadIgnoringLocalCacheData
        if let body {
            request.setValue(type, forHTTPHeaderField: "Content-Type")
            request.httpBody = body
        }
        if let token = await token() { request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization") }
        guard let (data, response) = try? await session.data(for: request) else { return nil }
        return Reply(status: (response as? HTTPURLResponse)?.statusCode ?? 0, data: data)
    }
}

/// Copies the Look between this device and the account (web look-sync.ts).
/// Nothing is uploaded until the person changes something. When the account
/// cannot be reached, or has no such route, the look keeps working here and
/// goes up later (`state` says so).
@MainActor
final class LookSync: ObservableObject {
    static let shared = LookSync(store: .shared)

    @Published private(set) var state: LookSyncState = .saved

    private static let saveDelay = Duration.milliseconds(800)
    private static let recheck: TimeInterval = 30

    private let store: LookStore
    private let client: LookClient
    private var queue: Task<Void, Never>?
    private var pendingSave: Task<Void, Never>?
    private var checked = Date.distantPast
    private var started = false
    private let network = NWPathMonitor()
    /// Photos the account refused in this session; tried again once a stored one is deleted.
    private var refused: [String: LookDeviceReason] = [:]

    init(store: LookStore, client: LookClient = LookClient()) {
        self.store = store
        self.client = client
    }

    /// Call once the shell shows; later calls do nothing.
    func start() {
        guard !started else { return }
        started = true
        store.onEdit = { [weak self] in self?.edited() }
        store.onUserChange = { [weak self] in
            guard let self else { return }
            self.refused = [:]
            self.pendingSave?.cancel()
            self.pendingSave = nil
            self.sync()
        }
        network.pathUpdateHandler = { path in
            guard path.status == .satisfied else { return }
            Task { @MainActor in LookSync.shared.cameOnline() }
        }
        network.start(queue: .global(qos: .utility))
        sync()
    }

    /// The app came forward: look for changes from other devices.
    func appActive() {
        store.checkAccount()
        guard started, Date().timeIntervalSince(checked) >= Self.recheck else { return }
        sync()
    }

    /// The app is leaving: do not wait out the delay.
    func appBackground() {
        guard pendingSave != nil else { return }
        pendingSave?.cancel()
        pendingSave = nil
        let time = BackgroundTime()
        time.begin()
        let run = sync(pull: false)
        Task {
            await run.value
            time.end()
        }
    }

    private func cameOnline() {
        if state == .device(.offline) { sync() }
    }

    private func edited() {
        guard case .signedIn = store.user else {
            state = .device(.signedOut)
            return
        }
        state = .saving
        pendingSave?.cancel()
        pendingSave = Task { [weak self] in
            try? await Task.sleep(for: Self.saveDelay)
            guard !Task.isCancelled, let self else { return }
            self.pendingSave = nil
            self.sync(pull: false)
        }
    }

    /// Syncs now, one run at a time.
    @discardableResult
    func sync(pull: Bool = true) -> Task<Void, Never> {
        if pull { checked = Date() }
        let before = queue
        let task = Task { [weak self] in
            await before?.value
            await self?.run(pull: pull)
        }
        queue = task
        return task
    }

    // MARK: One run

    /// Ends a run. A nil reason means the person changed, so nothing is reported.
    private struct Stop: Error { let reason: LookDeviceReason? }

    private func check(_ who: LookStore.User) throws { if store.user != who { throw Stop(reason: nil) } }

    private func call(_ who: LookStore.User, _ method: String, _ suffix: String = "", body: Data? = nil,
                      type: String = "application/json") async throws -> LookClient.Reply {
        try check(who)
        let reply = await client.call(method, suffix, body: body, type: type)
        try check(who)
        guard let reply else { throw Stop(reason: .offline) }
        return reply
    }

    private func document(_ reply: LookClient.Reply) -> LookDoc? {
        guard let value = try? JSONDecoder().decode(JSONValue.self, from: reply.data), value.at("v") == .number(1) else { return nil }
        return LookDoc(value)
    }

    private func run(pull: Bool) async {
        let who = store.user
        switch who {
        case .unknown: return
        case .signedOut:
            state = .device(.signedOut)
            return
        case .signedIn: break
        }
        // The sample workspace has no account behind it.
        if SampleWorkspace.isEnabled {
            state = .saved
            return
        }
        do {
            if pull {
                let reply = try await call(who, "GET")
                guard reply.ok else { throw Stop(reason: .unavailable) }
                store.applyAccount(document(reply))
            }
            try await push(who)
        } catch {
            var reason: LookDeviceReason? = .unavailable
            if let stop = error as? Stop { reason = stop.reason }
            if let reason, store.user == who { state = .device(reason) }
            return
        }
        guard store.user == who else { return }
        if let waiting = store.storedDoc?.photoIds.first(where: { LookPhoto.isDeviceOnly($0) }) {
            state = .device(refused[waiting] ?? .photo)
        } else if pendingSave == nil {
            state = .saved
        }
        await BotLookStore.shared.retryPending()
    }

    private struct Put: Encodable { let baseRev: Int; let doc: LookDoc }

    private func push(_ who: LookStore.User) async throws {
        guard let start = store.stored else { return }
        let known = Set(start.baseDoc.photoIds)
        // Photos taken over from a signed-out look wait for the first real change.
        let changed = start.hasUnsentSettings || start.doc.photoIds.contains { LookPhoto.isDeviceOnly($0) && !known.contains($0) }
        for _ in 0..<6 {
            guard let stored = store.stored else { return }
            if stored.hasUnsentSettings {
                let base = stored.baseDoc
                var sent = LookMerge.toSend(stored.doc, base: base)
                let reply = try await call(who, "PUT", body: try JSONEncoder().encode(Put(baseRev: base.rev, doc: sent)))
                if reply.status == 409 {
                    store.applyAccount(document(reply))
                } else if reply.ok {
                    // Merged against what was sent: a change made meanwhile is kept and goes next.
                    let saved = document(reply)
                    let against = sent
                    sent.rev = base.rev + 1
                    store.applyAccount(saved ?? sent, against: against)
                } else {
                    throw Stop(reason: .unavailable)
                }
                continue
            }
            guard lookPhotosSync else { return }
            try await deleteDropped(who)
            guard changed, try await uploadPhotos(who) else { return }
        }
    }

    /// Uploads the photos only this device has. True when one now has an account id.
    private func uploadPhotos(_ who: LookStore.User) async throws -> Bool {
        var sent = false
        for id in store.storedDoc?.photoIds ?? [] where LookPhoto.isDeviceOnly(id) && refused[id] == nil {
            guard let jpeg = store.files.get(owner: store.ownerId, id: id) else {
                refused[id] = .photo
                continue
            }
            let reply = try await call(who, "POST", "/photos", body: jpeg, type: "image/jpeg")
            guard reply.ok else {
                switch reply.status {
                case 409, 413, 507: refused[id] = .storageFull
                case 400: refused[id] = .photo
                default: throw Stop(reason: .unavailable)
                }
                continue
            }
            guard let to = (try? JSONDecoder().decode(JSONValue.self, from: reply.data))?.at("id")?.jString, !to.isEmpty else {
                throw Stop(reason: .unavailable)
            }
            if store.photoUploaded(id, as: to) {
                sent = true
            } else {
                // Removed here while it was uploading.
                _ = try await call(who, "DELETE", "/photos/\(to)")
            }
        }
        return sent
    }

    /// Deletes stored photos that left the list, only once the account's own
    /// document no longer lists them: another device may show one until then.
    private func deleteDropped(_ who: LookStore.User) async throws {
        guard let stored = store.stored else { return }
        let listed = Set(stored.baseDoc.photoIds)
        for id in stored.drop where !listed.contains(id) {
            let reply = try await call(who, "DELETE", "/photos/\(id)")
            // Anything else stays on the list for the next run.
            guard reply.ok || reply.status == 404 else { continue }
            store.forgetDropped(id)
            refused = [:]
        }
    }

    // MARK: Showing a photo

    /// The JPEG of a photo in the list, from this device or the account.
    func photoData(_ id: String) async -> Data? {
        let who = store.user
        guard who != .unknown else { return nil }
        let (files, owner) = (store.files, store.ownerId)
        if let local = await Task.detached(operation: { files.get(owner: owner, id: id) }).value {
            return store.user == who ? local : nil
        }
        // Only ids the account hands out go into a path.
        guard lookPhotosSync, owner != nil, !SampleWorkspace.isEnabled, UUID(uuidString: id) != nil else { return nil }
        guard let reply = try? await call(who, "GET", "/photos/\(id)"), reply.ok, store.user == who else { return nil }
        // Not kept if it left the list while it was loading.
        if store.storedDoc?.photoIds.contains(id) == true { try? files.put(reply.data, owner: owner, id: id) }
        return reply.data
    }
}

/// A few more seconds after the app leaves the screen.
@MainActor
private final class BackgroundTime {
    private var id = UIBackgroundTaskIdentifier.invalid

    func begin() {
        id = UIApplication.shared.beginBackgroundTask(withName: "look-save") { [weak self] in self?.end() }
    }

    func end() {
        guard id != .invalid else { return }
        UIApplication.shared.endBackgroundTask(id)
        id = .invalid
    }
}
