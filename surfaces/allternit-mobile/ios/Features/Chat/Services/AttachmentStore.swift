import SwiftUI

/// One attachment staged in the composer (Claude iOS parity: the "+" sheet's
/// picks appear as a thumbnail strip above the text field until sent).
/// `data` is the full payload uploaded to `POST /api/v1/uploads` as soon as
/// it is attached to a bound store, or at Send otherwise;
/// `thumbnail` is what the strip renders (nil for files, which get an icon).
struct StagedAttachment: Identifiable {
    enum UploadState: Equatable {
        case pending
        case uploading
        case uploaded(url: String)
        case failed(String)
    }

    let id: UUID
    let thumbnail: UIImage?
    let data: Data
    let filename: String
    let mediaType: String
    var uploadState: UploadState = .pending

    init(id: UUID = UUID(), thumbnail: UIImage?, data: Data, filename: String, mediaType: String) {
        self.id = id
        self.thumbnail = thumbnail
        self.data = data
        self.filename = filename
        self.mediaType = mediaType
    }

    /// SF Symbol for non-image attachments in the strip.
    var fileIcon: String {
        if mediaType.hasPrefix("image/") { return "photo" }
        if mediaType == "application/pdf" { return "doc.text" }
        return "doc"
    }
}

/// How a bound store sends one file: the chat's current computer
/// (`POST /api/v1/uploads`), supplied by the ChatViewModel that owns that
/// client. `uploadsEarly` is false while the next Send would go straight to a
/// model (plan, Allternit Cloud direct, no computer, a computer picked for
/// this first message): those items stay pending, as before.
struct AttachmentUploader {
    /// Uploads one file and returns the URL the agent-chat body references.
    let upload: @Sendable (_ name: String, _ mediaType: String, _ data: Data) async throws -> String
    let uploadsEarly: @MainActor () -> Bool

    init(upload: @escaping @Sendable (_ name: String, _ mediaType: String, _ data: Data) async throws -> String,
         uploadsEarly: @escaping @MainActor () -> Bool = { true }) {
        self.upload = upload
        self.uploadsEarly = uploadsEarly
    }
}

enum AttachmentUploadError: LocalizedError {
    case notBound

    var errorDescription: String? { "This chat can't upload files right now." }
}

/// Staged composer attachments. Owned by the composer's screen; the "+"
/// sheet's pickers (PhotosPicker / camera / document picker) add here, the
/// strip above the text field renders them.
///
/// Once bound (`ChatViewModel.bind(_:)`), each added file starts uploading at
/// once: `uploadState` goes pending → uploading → uploaded(url) / failed(msg).
/// Send reuses an uploaded URL, waits for an upload in flight, and uploads
/// pending or failed items itself (`uploadedURL(for:)`). Uploads are kept by
/// id outside `attachments`, so `clear()` after Send does not stop the
/// uploads that send is waiting on, and `restore(_:)` after a failed send
/// brings items back with their state.
@MainActor
final class AttachmentStore: ObservableObject {
    @Published private(set) var attachments: [StagedAttachment] = []

    private struct Upload {
        let attempt: UUID
        let generation: Int
        let task: Task<String, Error>
        var state: StagedAttachment.UploadState
        /// Stopped because background time ran out; tried again on foreground.
        var expired = false
    }

    private var uploader: AttachmentUploader?
    /// Bumped on every binding change: uploads from an older binding went to
    /// another computer, so their URLs are never reused.
    private var generation = 0
    private var uploads: [UUID: Upload] = [:]

    var isBound: Bool { uploader != nil }

    /// Points the store at a computer (or at none). Any change drops what was
    /// uploaded before: items go back to pending and, when this binding
    /// uploads early, start again.
    func bind(_ uploader: AttachmentUploader?) {
        for upload in uploads.values { upload.task.cancel() }
        uploads = [:]
        generation += 1
        self.uploader = uploader
        for index in attachments.indices { attachments[index].uploadState = .pending }
        startPendingUploads()
    }

    func add(_ attachment: StagedAttachment) {
        var item = attachment
        item.uploadState = .pending
        attachments.append(item)
        if uploadsEarly { start(item) }
    }

    /// Removes the item and stops its upload if one is running.
    func remove(id: UUID) {
        uploads.removeValue(forKey: id)?.task.cancel()
        attachments.removeAll { $0.id == id }
    }

    /// The failed item's retry button: uploads it again.
    func retry(id: UUID) {
        guard let item = attachments.first(where: { $0.id == id }) else { return }
        if case .uploaded = currentUpload(id)?.state { return }
        start(item)
    }

    /// Empties the strip after Send. Uploads keep running: the send awaits them.
    func clear() {
        attachments.removeAll()
    }

    /// Puts a failed send's items back at the front of the strip, with the
    /// state their uploads reached (an uploaded file is not sent twice).
    func restore(_ items: [StagedAttachment]) {
        let present = Set(attachments.map(\.id))
        let back = items.filter { !present.contains($0.id) }.map { item -> StagedAttachment in
            var restored = item
            restored.uploadState = currentUpload(item.id)?.state ?? .pending
            return restored
        }
        guard !back.isEmpty else { return }
        attachments.insert(contentsOf: back, at: 0)
        if uploadsEarly {
            for item in back where item.uploadState == .pending { start(item) }
        }
    }

    /// Forgets finished uploads once their message was sent (items still in
    /// the strip are kept).
    func release(_ ids: [UUID]) {
        let staged = Set(attachments.map(\.id))
        for id in ids where !staged.contains(id) { uploads.removeValue(forKey: id) }
    }

    /// Back in the foreground: uploads that ran out of background time start again.
    func resumeAfterBackground() {
        for (id, upload) in uploads where upload.expired && upload.generation == generation {
            if let item = attachments.first(where: { $0.id == id }) { start(item) }
        }
    }

    /// Starts every pending item (a binding that now uploads early).
    func startPendingUploads() {
        guard uploadsEarly else { return }
        for item in attachments where item.uploadState == .pending { start(item) }
    }

    /// The URL Send references: an uploaded item's URL, the result of the
    /// upload in flight, or a new upload for a pending or failed item. When an
    /// earlier upload fails while Send waits, Send tries once itself; its own
    /// failure is thrown.
    func uploadedURL(for attachment: StagedAttachment) async throws -> String {
        var triedInGeneration: Int?
        while true {
            try Task.checkCancellation()
            if let upload = currentUpload(attachment.id) {
                switch upload.state {
                case .uploaded(let url):
                    return url
                case .uploading:
                    do {
                        return try await upload.task.value
                    } catch {
                        try Task.checkCancellation()
                        // A retry or a new computer replaced it: wait for that one.
                        if currentUpload(attachment.id)?.attempt != upload.attempt { continue }
                        if triedInGeneration == generation { throw error }
                    }
                case .pending, .failed:
                    break
                }
            }
            guard triedInGeneration != generation else { throw AttachmentUploadError.notBound }
            guard start(attachment) else { throw AttachmentUploadError.notBound }
            triedInGeneration = generation
        }
    }

    func update(id: UUID, _ mutate: (inout StagedAttachment) -> Void) {
        guard let index = attachments.firstIndex(where: { $0.id == id }) else { return }
        mutate(&attachments[index])
    }

    // MARK: - Upload tasks

    private var uploadsEarly: Bool { uploader?.uploadsEarly() ?? false }

    private func currentUpload(_ id: UUID) -> Upload? {
        guard let upload = uploads[id], upload.generation == generation else { return nil }
        return upload
    }

    /// Starts (or restarts) one upload under the current binding, in its own
    /// task and its own background time.
    @discardableResult
    private func start(_ attachment: StagedAttachment) -> Bool {
        guard let uploader else { return false }
        uploads[attachment.id]?.task.cancel()
        let id = attachment.id
        let attempt = UUID()
        let upload = uploader.upload
        let name = attachment.filename
        let mediaType = attachment.mediaType
        let data = attachment.data
        let time = BackgroundUploadTime(name: "Upload attachment") { [weak self] in
            self?.expire(id, attempt: attempt)
        }
        let task = Task<String, Error> { [weak self] in
            defer { time.end() }
            do {
                let url = try await upload(name, mediaType, data)
                try Task.checkCancellation()
                self?.settle(id, attempt: attempt, .uploaded(url: url))
                return url
            } catch {
                self?.settle(id, attempt: attempt, .failed(FriendlyErrorMessage.from(error)))
                throw error
            }
        }
        uploads[id] = Upload(attempt: attempt, generation: generation, task: task, state: .uploading)
        setVisibleState(id, .uploading)
        return true
    }

    private func settle(_ id: UUID, attempt: UUID, _ state: StagedAttachment.UploadState) {
        guard var upload = uploads[id], upload.attempt == attempt, !upload.expired else { return }
        upload.state = state
        uploads[id] = upload
        setVisibleState(id, state)
    }

    /// Background time ran out mid-upload: stop it, show it failed, and try
    /// again when the app is back (`resumeAfterBackground`).
    private func expire(_ id: UUID, attempt: UUID) {
        guard var upload = uploads[id], upload.attempt == attempt, upload.state == .uploading else { return }
        upload.state = .failed("The upload stopped while Allternit was in the background.")
        upload.expired = true
        uploads[id] = upload
        upload.task.cancel()
        setVisibleState(id, upload.state)
    }

    private func setVisibleState(_ id: UUID, _ state: StagedAttachment.UploadState) {
        guard let index = attachments.firstIndex(where: { $0.id == id }) else { return }
        attachments[index].uploadState = state
    }
}

/// Background time for work that must finish after the app leaves the
/// screen (an upload, or a send waiting on one). `end()` is safe to call twice.
@MainActor
final class BackgroundUploadTime {
    private var identifier: UIBackgroundTaskIdentifier = .invalid

    init(name: String, onExpire: @escaping @MainActor () -> Void = {}) {
        identifier = UIApplication.shared.beginBackgroundTask(withName: name) { [weak self] in
            MainActor.assumeIsolated {
                onExpire()
                self?.end()
            }
        }
    }

    func end() {
        guard identifier != .invalid else { return }
        UIApplication.shared.endBackgroundTask(identifier)
        identifier = .invalid
    }
}
