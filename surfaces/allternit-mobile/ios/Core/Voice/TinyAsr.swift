import AVFoundation
import Foundation
import TinyAsr

// TinyASR (services/voice/tinyasr-ffi, a static framework). The C module is
// called TinyAsr, so no Swift type may take that name.

struct TinyAsrError: LocalizedError {
    let status: Int32
    let detail: String
    var errorDescription: String? { "Speech recognition failed: \(detail)." }

    /// Runs one C call; `err` is its message buffer.
    fileprivate static func check(_ call: (_ err: UnsafeMutablePointer<CChar>, _ length: Int) -> Int32) throws {
        var message = [CChar](repeating: 0, count: 256)
        let status = message.withUnsafeMutableBufferPointer { call($0.baseAddress!, $0.count) }
        guard status != TASR_OK else { return }
        let detail = message.withUnsafeBufferPointer { String(cString: $0.baseAddress!) }
        throw TinyAsrError(status: status, detail: detail.isEmpty ? String(cString: tasr_status_message(status)) : detail)
    }

    /// Takes over a `char *` result: copied, then freed, whatever follows.
    fileprivate static func take(_ text: UnsafeMutablePointer<CChar>?) -> Data {
        guard let text else { return Data("[]".utf8) }
        defer { tasr_string_free(text) }
        return Data(bytes: text, count: strlen(text))
    }
}

struct TinyAsrWord: Decodable, Equatable, Sendable {
    let text: String
    var join: Bool?
}

/// A loaded language pack (about 100 MB of memory). Loading and recognizing are
/// slow: call from a background queue only.
///
/// Ownership: the handle is created in `init` and freed in `deinit`, nowhere
/// else. Every call keeps `self` alive until C returns, so no call can run on a
/// freed handle.
final class TinyAsrModels: @unchecked Sendable {
    fileprivate let handle: OpaquePointer

    init(paths: TinyAsrPaths) throws {
        dispatchPrecondition(condition: .notOnQueue(.main))
        var models: OpaquePointer?
        try TinyAsrError.check { tasr_models_load_files(paths.model, paths.vad, 2, &models, $0, $1) }
        guard let models else { throw TinyAsrError(status: TASR_ERR_INTERNAL, detail: "no models") }
        handle = models
    }

    deinit { tasr_models_free(handle) }

    /// A finished recording (16 kHz mono). Silence is added around it inside the call.
    func transcribe(_ samples: [Float], code: String) throws -> String {
        dispatchPrecondition(condition: .notOnQueue(.main))
        guard !samples.isEmpty else { return "" }
        var words: UnsafeMutablePointer<CChar>?
        try withExtendedLifetime(self) {
            try TinyAsrError.check { err, length in
                samples.withUnsafeBufferPointer {
                    tasr_transcribe(handle, code, 0, $0.baseAddress, $0.count, &words, err, length)
                }
            }
        }
        var text = TinyAsrText()
        text.commit(try JSONDecoder().decode([TinyAsrWord].self, from: TinyAsrError.take(words)))
        return text.committed
    }

    private final class WeakModels { weak var value: TinyAsrModels? }
    private static let loadLock = NSLock()
    nonisolated(unsafe) private static var loaded: [String: WeakModels] = [:]

    /// Returns once no one holds the pack's models. Whatever takes longer than
    /// ten seconds keeps its copy in memory, which the files don't matter to.
    static func unloaded(_ packId: String) async {
        for _ in 0..<100 {
            guard loadLock.withLock({ loaded[packId]?.value != nil }) else { return }
            try? await Task.sleep(for: .milliseconds(100))
        }
    }

    /// One copy per pack while anyone uses it (conversation and dictation).
    static func shared(_ paths: TinyAsrPaths) throws -> TinyAsrModels {
        try loadLock.withLock {
            if let models = loaded[paths.packId]?.value { return models }
            let models = try TinyAsrModels(paths: paths)
            let entry = WeakModels()
            entry.value = models
            loaded[paths.packId] = entry
            return models
        }
    }
}

/// Live recognition in one language. Same ownership and queue rules as `TinyAsrModels`.
final class TinyAsrLiveSession: @unchecked Sendable {
    private let handle: OpaquePointer
    private let models: TinyAsrModels

    init(models: TinyAsrModels, code: String) throws {
        var session: OpaquePointer?
        try TinyAsrError.check { tasr_session_new(models.handle, code, 0, 0, &session, $0, $1) }
        guard let session else { throw TinyAsrError(status: TASR_ERR_INTERNAL, detail: "no session") }
        handle = session
        self.models = models
    }

    deinit { tasr_session_free(handle) }

    func push(_ samples: [Float]) throws -> [TinyAsrEvent] {
        try events { out in
            samples.withUnsafeBufferPointer { tasr_session_push(handle, $0.baseAddress, $0.count, out) }
        }
    }

    /// Ends the audio; the last words come back as commits.
    func finish() throws -> [TinyAsrEvent] {
        try events { tasr_session_finish(handle, $0) }
    }

    private func events(_ call: (UnsafeMutablePointer<UnsafeMutablePointer<CChar>?>) -> Int32) throws -> [TinyAsrEvent] {
        dispatchPrecondition(condition: .notOnQueue(.main))
        var json: UnsafeMutablePointer<CChar>?
        try withExtendedLifetime(self) { try TinyAsrError.check { _, _ in call(&json) } }
        return try JSONDecoder().decode([TinyAsrEvent].self, from: TinyAsrError.take(json))
    }
}

struct TinyAsrEvent: Decodable, Equatable, Sendable {
    let type: String
    var words: [TinyAsrWord]?
    var open: [TinyAsrWord]?
    var tail: [TinyAsrWord]?
}

/// What a live session has said so far: final words, then the changing ones.
struct TinyAsrText {
    private(set) var committed = ""
    private var partial: [TinyAsrWord] = []

    var text: String { Self.append(partial, to: committed) }

    mutating func commit(_ words: [TinyAsrWord]) { committed = Self.append(words, to: committed) }

    mutating func apply(_ events: [TinyAsrEvent]) {
        for event in events {
            switch event.type {
            case "commit": commit(event.words ?? [])
            case "partial": partial = (event.open ?? []) + (event.tail ?? [])
            default: break // "eou" isn't used; "replace" needs a model we don't load
            }
        }
    }

    private static func append(_ words: [TinyAsrWord], to text: String) -> String {
        words.reduce(into: text) { text, word in
            if !text.isEmpty, word.join != true { text += " " }
            text += word.text
        }
    }
}

/// Conversation: one finished VAD segment at a time.
final class TinyAsrSegmentTranscriber: NativeSegmentTranscriber {
    private let models: TinyAsrModels
    private let code: String
    let isReady = true

    init(paths: TinyAsrPaths) throws {
        models = try TinyAsrModels.shared(paths)
        code = paths.code
    }

    func transcribe(_ samples: [Float]) throws -> String { try models.transcribe(samples, code: code) }
}

/// Dictation: microphone buffers in, the whole text so far out. Recognition
/// runs on its own queue; when it falls behind, waiting audio is pushed in one go.
final class TinyAsrDictation: @unchecked Sendable {
    private let queue = DispatchQueue(label: "com.allternit.voice.tinyasr-dictation", qos: .userInitiated)
    private let onText: @Sendable (String) -> Void
    private let onError: @Sendable (Error) -> Void

    private let lock = NSLock()
    private var waiting: [Float] = []
    private var drainQueued = false

    /// Audio thread only.
    private var converter: AVAudioConverter?

    // `queue` only.
    private var session: TinyAsrLiveSession?
    private var text = TinyAsrText()
    /// Finished text from before a language switch.
    private var earlier = ""

    init(onText: @escaping @Sendable (String) -> Void, onError: @escaping @Sendable (Error) -> Void) {
        self.onText = onText
        self.onError = onError
    }

    /// Loads the pack and opens the session; capture starts after this returns.
    func open(_ paths: TinyAsrPaths) async throws {
        try await withCheckedThrowingContinuation { (done: CheckedContinuation<Void, Error>) in
            queue.async {
                done.resume(with: Result {
                    self.session = try TinyAsrLiveSession(models: .shared(paths), code: paths.code)
                })
            }
        }
    }

    /// Audio thread.
    func append(_ buffer: AVAudioPCMBuffer) {
        if converter?.inputFormat != buffer.format {
            converter = AVAudioConverter(from: buffer.format, to: AppleSpeech.engineFormat)
        }
        let capacity = AVAudioFrameCount(Double(buffer.frameLength) * 16_000 / buffer.format.sampleRate) + 16
        guard let converter, let out = AVAudioPCMBuffer(pcmFormat: AppleSpeech.engineFormat, frameCapacity: capacity) else { return }
        nonisolated(unsafe) var supplied = false
        var error: NSError?
        converter.convert(to: out, error: &error) { _, status in
            if supplied { status.pointee = .noDataNow; return nil }
            supplied = true; status.pointee = .haveData; return buffer
        }
        guard error == nil, out.frameLength > 0, let channel = out.floatChannelData?[0] else { return }
        let samples = UnsafeBufferPointer(start: channel, count: Int(out.frameLength))
        let queueDrain = lock.withLock {
            waiting.append(contentsOf: samples)
            defer { drainQueued = true }
            return !drainQueued
        }
        if queueDrain { queue.async { self.drain() } }
    }

    /// Words said from now on are in another language; earlier ones stay.
    func switchLanguage(_ paths: TinyAsrPaths) {
        queue.async {
            guard self.session != nil else { return }
            self.end()
            self.attempt { self.session = try TinyAsrLiveSession(models: .shared(paths), code: paths.code) }
        }
    }

    /// Recognizes what is left and returns everything said. Capture must have stopped.
    func finish() async -> String {
        await withCheckedContinuation { done in
            queue.async {
                self.end()
                done.resume(returning: self.earlier)
            }
        }
    }

    /// Drops the recognition; nothing more is reported.
    func cancel() {
        queue.async { self.session = nil }
    }

    private func drain() {
        let samples = lock.withLock {
            drainQueued = false
            defer { waiting.removeAll(keepingCapacity: true) }
            return waiting
        }
        guard let session, !samples.isEmpty else { return }
        attempt {
            let events = try session.push(samples)
            guard !events.isEmpty else { return }
            self.text.apply(events)
            self.onText(self.joined(self.text.text))
        }
    }

    private func end() {
        drain()
        guard let session else { return }
        // If the last step fails, what was on screen stays.
        var said = text.text
        if let events = try? session.finish() {
            text.apply(events)
            said = text.committed
        }
        earlier = joined(said)
        text = TinyAsrText()
        self.session = nil
    }

    private func joined(_ said: String) -> String {
        earlier.isEmpty || said.isEmpty ? earlier + said : earlier + " " + said
    }

    private func attempt(_ work: () throws -> Void) {
        do { try work() } catch {
            earlier = joined(text.text)
            text = TinyAsrText()
            session = nil
            onError(error)
        }
    }
}
