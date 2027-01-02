import AVFoundation
import Combine
import Foundation
import Speech

/// Live dictation engine for the composer mic (Claude parity): mic tap →
/// live transcription into the editable text field.
///
/// Recognition is a TinyASR live session when the catalog's `light` is TinyASR
/// and the language's pack is installed; otherwise Apple's SFSpeechRecognizer,
/// on-device only. Both sit on AVAudioEngine behind a MainActor surface.
/// Partial results publish into `transcript` as they arrive — the composer
/// renders them as base-text + partial so Speech's word corrections replace
/// earlier words instead of appending. A short silence auto-stops the
/// session. `stop()` ends at once and keeps the last transcript for the field
/// to fold in; `finish()` first recognizes the last words.
///
/// Swift 6 notes: the audio tap runs on the render thread and the Speech
/// result handler on an arbitrary queue, so both cross the actor boundary
/// carrying Sendable values only; deinit inlines resource cleanup (see its
/// comment — `isolated deinit` is unavailable before Swift 6.1).
@MainActor
final class DictationController: ObservableObject {
    /// Latest transcript (partial results included); empty until Speech
    /// delivers the first result.
    @Published private(set) var transcript: String = ""
    @Published private(set) var isRecording: Bool = false
    /// User-facing failure (permission denied, engine start, recognition
    /// error); cleared at the next `start()`.
    @Published var errorMessage: String? = nil

    /// Recognizer is built per session from the user's speech-language
    /// setting (Settings → Voice, or the dictation onboarding sheet); nil =
    /// System default (Locale.current). Rebuilt at every `start()` so a
    /// language change applies without recreating the controller.
    /// Unsupported locales remain unavailable instead of silently switching
    /// languages.
    private var speechRecognizer: SFSpeechRecognizer? {
        if LightListening.usesTinyAsr { return SFSpeechRecognizer(locale: RecognitionLanguage.current.locale) }
        let locale = SettingsStore.shared.speechLanguage
            .map { Locale(identifier: $0.rawValue) } ?? .current
        return SFSpeechRecognizer(locale: locale)
    }
    // `nonisolated(unsafe)`: deinit must tear these down, and Swift 6.0's
    // nonisolated deinit may only read Sendable stored properties (these
    // AVFoundation/Speech types aren't). Safe by invariant: private, every
    // other access is MainActor-isolated, and deinit has exclusive access.
    nonisolated(unsafe) private var audioEngine: AVAudioEngine?
    nonisolated(unsafe) private var recognitionRequest: SFSpeechAudioBufferRecognitionRequest?
    nonisolated(unsafe) private var recognitionTask: SFSpeechRecognitionTask?
    /// The TinyASR recognition in progress; nil while Apple's listens.
    private var live: TinyAsrDictation?
    private var livePackId: String?
    /// Ends the recognition when its pack is removed in Settings.
    private var packRemoval: AnyCancellable?
    /// `finish()` is recognizing the last words; the mic is already off.
    @Published private(set) var isFinishing = false
    /// Languages to switch to while talking, the current one first (TinyASR
    /// only, packs on this phone).
    @Published private(set) var languages: [SpeechLanguage] = []
    /// Silence auto-stop; re-armed by every partial result.
    private var silenceTask: Task<Void, Never>?

    /// No new partials for this long → end the session (stop-on-silence).
    private static let silenceTimeoutNs: UInt64 = 2_500_000_000

    /// `isolated deinit` needs Swift 6.1+ (Xcode 16.2 ships 6.0). A plain
    /// deinit may still READ stored properties — the object is uniquely
    /// referenced here — it just can't call MainActor methods like
    /// `teardown()`, so the resource cleanup is inlined (no @Published
    /// writes; nobody can observe them during deinit anyway).
    deinit {
        silenceTask?.cancel()
        recognitionTask?.cancel()
        recognitionRequest?.endAudio()
        if let engine = audioEngine {
            engine.stop()
            engine.inputNode.removeTap(onBus: 0)
        }
        try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
    }

    // MARK: - Start / stop

    /// Requests permissions (first run surfaces both system prompts), then
    /// starts capture. No-op while already recording.
    func start() async { await start(keepForRetry: false) }

    @Published private(set) var canRetry = false
    private var recording: DraftRecording?
    private var failed: AVAudioPCMBuffer?
    private var language: String?
    private var generation = 0

    func discardRetry() {
        failed = nil
        canRetry = false
    }

    func retry() {
        guard !isRecording, let clip = failed, let recognizer = speechRecognizer,
              recognizer.locale.identifier == language, recognizer.isAvailable,
              recognizer.supportsOnDeviceRecognition,
              SFSpeechRecognizer.authorizationStatus() == .authorized else {
            errorMessage = "On-device recognition is unavailable for this recording."
            return
        }
        discardRetry()
        errorMessage = nil
        generation += 1
        let mine = generation
        let request = SFSpeechAudioBufferRecognitionRequest()
        request.requiresOnDeviceRecognition = true
        request.shouldReportPartialResults = false
        recognitionRequest = request
        isRecording = true
        recognitionTask = Self.startRecognition(recognizer, request: request) { [weak self] text, final, error in
            guard let self, self.generation == mine else { return }
            self.handleResult(text: text, isFinal: final, error: error)
        }
        request.append(clip)
        request.endAudio()
        silenceTask = Task { [weak self] in
            try? await Task.sleep(for: .seconds(60))
            guard let self, !Task.isCancelled, self.generation == mine else { return }
            self.errorMessage = "Local retry timed out."
            self.stop()
        }
    }

    func start(keepForRetry: Bool) async {
        guard !isRecording else { return }
        discardRetry()
        generation += 1
        let mine = generation
        errorMessage = nil
        transcript = ""

        if LightListening.usesTinyAsr {
            let wanted = RecognitionLanguage.current
            SpeechPacks.shared.fetch(wanted, asking: true)
            if let paths = SpeechPacks.shared.paths(wanted) {
                guard await requestMicrophone(), mine == generation else { return }
                do {
                    try await startLive(paths, keepForRetry: keepForRetry, generation: mine)
                    return
                } catch {
                    guard mine == generation else { return }
                    teardown()
                    SpeechPacks.shared.markUnusable(wanted, error)
                    // Apple's recognizer, or the reason there is none, below.
                }
            }
            let problem = wanted.packId == nil ? ListeningProblem.unavailable(wanted) : ListeningProblem.notReady(wanted)
            guard SettingsStore.shared.listening == .automatic,
                  speechRecognizer?.supportsOnDeviceRecognition == true else {
                errorMessage = problem
                return
            }
            return await startApple(keepForRetry: keepForRetry)
        }
        await startApple(keepForRetry: keepForRetry)
    }

    private func startApple(keepForRetry: Bool) async {
        let mine = generation
        guard await requestAuthorization(), mine == generation else { return }
        guard let speechRecognizer else {
            errorMessage = "Speech recognition doesn't support the current language."
            return
        }
        guard speechRecognizer.isAvailable else {
            errorMessage = "Speech recognition isn't available right now."
            return
        }

        do {
            language = speechRecognizer.locale.identifier
            try beginRecording(using: speechRecognizer, keepForRetry: keepForRetry)
            isRecording = true
            scheduleSilenceStop()
        } catch {
            teardown()
            errorMessage = "Couldn't start dictation: \(error.localizedDescription)"
        }
    }

    /// End tap: stop capture, keep the last transcript.
    func stop() {
        generation += 1
        discardRetry()
        guard isRecording else { return }
        teardown()
    }

    /// End tap when the words matter: turns the mic off, recognizes what is
    /// left, then ends. Apple's recognizer has nothing to wait for.
    func finish() async {
        guard !isFinishing else { return }
        guard let live, isRecording else { return stop() }
        isFinishing = true
        discardRetry()
        let mine = generation
        silenceTask?.cancel()
        stopCapture()
        let text = await live.finish()
        // stop() in the meantime: the composer has moved on.
        guard mine == generation else { return }
        if !text.isEmpty { transcript = text }
        teardown()
    }

    /// Goes on in another installed language; what was said stays.
    func switchLanguage(_ language: SpeechLanguage) {
        guard let live, isRecording, !isFinishing, language != languages.first,
              let paths = SpeechPacks.shared.paths(.init(language.rawValue, picked: true)) else { return }
        SettingsStore.shared.speechLanguage = language
        languages = Self.switchable()
        livePackId = paths.packId
        live.switchLanguage(paths)
        scheduleSilenceStop()
    }

    /// One entry per recognizer language, so English (US) and (UK) are one.
    private static func switchable() -> [SpeechLanguage] {
        guard let first = SettingsStore.shared.speechLanguage
            ?? SpeechLanguage.matching(RecognitionLanguage.current.tag) else { return [] }
        var seen: Set<String?> = [RecognitionLanguage(first.rawValue, picked: true).code]
        return [first] + SpeechLanguage.allCases.filter {
            let language = RecognitionLanguage($0.rawValue, picked: true)
            return SpeechPacks.shared.paths(language) != nil && seen.insert(language.code).inserted
        }
    }

    /// Shared teardown for end tap / final result / silence / error: stops
    /// the engine, ends the request, and deactivates the audio session.
    private func teardown() {
        generation += 1
        recording = nil
        silenceTask?.cancel()
        silenceTask = nil
        live?.cancel()
        live = nil
        packRemoval = nil
        isFinishing = false
        languages = []
        recognitionTask?.cancel()
        recognitionTask = nil
        recognitionRequest?.endAudio()
        recognitionRequest = nil
        stopCapture()
        isRecording = false
    }

    private func stopCapture() {
        guard let engine = audioEngine else { return }
        engine.stop()
        engine.inputNode.removeTap(onBus: 0)
        audioEngine = nil
        try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
    }

    // MARK: - Authorization

    /// True while `start()` would still surface a system prompt (Speech or
    /// mic not yet determined). The composer consults this BEFORE calling
    /// `start()` so it can show the app-owned priming sheet first (Claude
    /// iOS parity: an explainer ahead of the iOS dialogs, shown once per
    /// permission via the AppPermission UserDefaults flag).
    static func systemPromptsPending() -> Bool {
        if AVAudioApplication.shared.recordPermission == .undetermined { return true }
        // Speech Recognition is Apple's recognizer's permission; TinyASR only needs the mic.
        if LightListening.usesTinyAsr,
           SettingsStore.shared.listening == .allternit || SpeechPacks.shared.paths(.current) != nil { return false }
        return SFSpeechRecognizer.authorizationStatus() == .notDetermined
    }

    /// Runs the TCC speech request off the main actor. TCC invokes the
    /// callback on a background queue; a closure created inside this
    /// @MainActor class would inherit MainActor isolation and trap in the
    /// Swift 6 runtime isolation check (_dispatch_assert_queue_fail).
    nonisolated static func speechAuthorizationStatus() async -> SFSpeechRecognizerAuthorizationStatus {
        await withCheckedContinuation { (continuation: CheckedContinuation<SFSpeechRecognizerAuthorizationStatus, Never>) in
            SFSpeechRecognizer.requestAuthorization { @Sendable status in
                continuation.resume(returning: status)
            }
        }
    }

    /// Speech + mic authorization; returns false (with `errorMessage` set)
    /// when either is denied.
    private func requestAuthorization() async -> Bool {
        let speechStatus = await Self.speechAuthorizationStatus()
        guard speechStatus == .authorized else {
            errorMessage = "Speech recognition is off. Enable it in Settings to dictate messages."
            return false
        }

        return await requestMicrophone()
    }

    private func requestMicrophone() async -> Bool {
        // iOS 17+ async permission API (AVAudioSession's is deprecated).
        guard await AVAudioApplication.requestRecordPermission() else {
            errorMessage = "Microphone access is off. Enable it in Settings to dictate messages."
            return false
        }
        return true
    }

    // MARK: - Capture

    /// Dictation on TinyASR. Throws before the mic opens when the pack can't be loaded.
    private func startLive(_ paths: TinyAsrPaths, keepForRetry: Bool, generation mine: Int) async throws {
        let live = TinyAsrDictation(
            onText: { [weak self] text in
                Task { @MainActor in
                    guard let self, self.generation == mine, !self.isFinishing, self.transcript != text else { return }
                    self.transcript = text
                    self.scheduleSilenceStop()
                }
            },
            onError: { [weak self] error in
                Task { @MainActor in
                    guard let self, self.generation == mine else { return }
                    self.liveFailed(error)
                }
            })
        try await live.open(paths)
        guard mine == generation else { return live.cancel() }

        do {
            let audioSession = AVAudioSession.sharedInstance()
            try audioSession.setCategory(.record, mode: .measurement, options: .duckOthers)
            try audioSession.setActive(true, options: .notifyOthersOnDeactivation)
            let engine = AVAudioEngine()
            audioEngine = engine
            recording = keepForRetry ? DraftRecording(engine.inputNode.outputFormat(forBus: 0)) : nil
            Self.installCaptureTap(on: engine.inputNode, live: live, recording: recording)
            engine.prepare()
            try engine.start()
        } catch {
            // The microphone's problem, not the recognizer's: Apple's would meet it too.
            teardown()
            errorMessage = "Couldn't start dictation: \(error.localizedDescription)"
            return
        }
        self.live = live
        livePackId = paths.packId
        packRemoval = SpeechPacks.shared.willRemove.sink { [weak self] packId in
            guard let self, self.livePackId == packId else { return }
            Task { await self.finish() }
        }
        languages = Self.switchable()
        isRecording = true
        scheduleSilenceStop()
    }

    private func liveFailed(_ error: Error) {
        // "Retry locally" runs Apple's recognizer, so offer it only where that is allowed.
        if SettingsStore.shared.listening == .automatic, let clip = recording?.take() {
            language = speechRecognizer?.locale.identifier
            failed = clip
            canRetry = true
        }
        errorMessage = "Dictation failed: \(error.localizedDescription)"
        teardown()
    }

    private func beginRecording(using speechRecognizer: SFSpeechRecognizer, keepForRetry: Bool) throws {
        recognitionTask?.cancel()
        recognitionTask = nil

        guard speechRecognizer.supportsOnDeviceRecognition else {
            throw NSError(domain: "Speech", code: 1, userInfo: [NSLocalizedDescriptionKey: "On-device dictation is not available for this language. Choose a supported language in Settings › Speech."])
        }
        let audioSession = AVAudioSession.sharedInstance()
        try audioSession.setCategory(.record, mode: .measurement, options: .duckOthers)
        try audioSession.setActive(true, options: .notifyOthersOnDeactivation)

        let request = SFSpeechAudioBufferRecognitionRequest()
        request.shouldReportPartialResults = true
        request.requiresOnDeviceRecognition = true
        recognitionRequest = request

        let engine = AVAudioEngine()
        audioEngine = engine
        let inputNode = engine.inputNode

        // The tap block is @Sendable and runs on the audio render thread;
        // the non-Sendable request crosses in a box. It is only ever
        // appended there and ended on the MainActor — Speech's documented
        // producer pattern (Apple's own sample does the same).
        let requestBox = UncheckedSendableBox(value: request)
        recording = keepForRetry ? DraftRecording(inputNode.outputFormat(forBus: 0)) : nil
        Self.installCaptureTap(on: inputNode, requestBox: requestBox, recording: recording)

        engine.prepare()
        try engine.start()

        let mine = generation
        recognitionTask = Self.startRecognition(speechRecognizer, request: request) { [weak self] text, isFinal, error in
            guard self?.generation == mine else { return }
            self?.handleResult(text: text, isFinal: isFinal, error: error)
        }
    }

    /// The tap block runs on the audio render thread. Built here, outside the
    /// @MainActor class's isolation: a closure written inside a MainActor
    /// method inherits that isolation, and the Swift 6 runtime traps when the
    /// render thread calls it (_dispatch_assert_queue_fail, 12-01 sim crash).
    nonisolated private static func installCaptureTap(
        on inputNode: AVAudioInputNode,
        requestBox: UncheckedSendableBox<SFSpeechAudioBufferRecognitionRequest>,
        recording: DraftRecording?
    ) {
        inputNode.installTap(onBus: 0, bufferSize: 1024, format: inputNode.outputFormat(forBus: 0)) { @Sendable buffer, _ in
            recording?.append(buffer)
            requestBox.value.append(buffer)
            // Live mode's speaker look follows the mic.
            VoiceLevels.shared.pushMic(buffer)
        }
    }

    nonisolated private static func installCaptureTap(
        on inputNode: AVAudioInputNode, live: TinyAsrDictation, recording: DraftRecording?
    ) {
        inputNode.installTap(onBus: 0, bufferSize: 1024, format: inputNode.outputFormat(forBus: 0)) { @Sendable buffer, _ in
            recording?.append(buffer)
            live.append(buffer)
            VoiceLevels.shared.pushMic(buffer)
        }
    }

    /// Speech calls its result handler on a background queue; same rule as
    /// the tap: build it nonisolated, pull out Sendable values, then hop to
    /// the MainActor (SFSpeechRecognitionResult isn't Sendable).
    nonisolated private static func startRecognition(
        _ speechRecognizer: SFSpeechRecognizer,
        request: SFSpeechAudioBufferRecognitionRequest,
        onResult: @escaping @MainActor @Sendable (String?, Bool, Error?) -> Void
    ) -> SFSpeechRecognitionTask {
        speechRecognizer.recognitionTask(with: request) { @Sendable result, error in
            let text = result?.bestTranscription.formattedString
            let isFinal = result?.isFinal ?? false
            Task { @MainActor in
                onResult(text, isFinal, error)
            }
        }
    }

    /// Applies one Speech callback on the MainActor. Late deliveries after
    /// `teardown()` are dropped so a stale final can't resurrect text the
    /// composer already sent.
    private func handleResult(text: String?, isFinal: Bool, error: (any Error)?) {
        guard isRecording else { return }

        if let text {
            transcript = text
            if isFinal {
                teardown()
                return
            }
            scheduleSilenceStop()
        }

        guard let error else { return }
        // Benign assistant-domain codes from natural teardown (cancel on
        // our own stop, "no speech detected", short-utterance retry) —
        // finish silently; anything else surfaces once via `errorMessage`.
        if let clip = recording?.take() {
            failed = clip
            canRetry = true
        }
        let nsError = error as NSError
        let benignCodes: Set<Int> = [203, 209, 1110]
        if !(nsError.domain == "kAFAssistantErrorDomain" && benignCodes.contains(nsError.code)) {
            errorMessage = "Dictation failed: \(error.localizedDescription)"
        }
        teardown()
    }

    /// Re-arms the silence auto-stop; every partial result pushes it out.
    private func scheduleSilenceStop() {
        silenceTask?.cancel()
        silenceTask = Task { [weak self] in
            try? await Task.sleep(nanoseconds: Self.silenceTimeoutNs)
            guard let self, !Task.isCancelled else { return }
            if self.live != nil { await self.finish() } else { self.teardown() }
        }
    }
}

/// Swift 6 capture helper: @Sendable closures (the audio tap) can't capture
/// the non-Sendable SFSpeechAudioBufferRecognitionRequest. The boxed value
/// is only touched from the tap thread (`append`) and the MainActor
/// (`endAudio`), matching Speech's documented usage.
private struct UncheckedSendableBox<Value>: @unchecked Sendable {
    let value: Value
}

// Preallocate off the render thread. Never block capture or replay a truncated take.
private final class DraftRecording: @unchecked Sendable {
    private let lock = NSLock()
    private var clip: AVAudioPCMBuffer?

    init?(_ format: AVAudioFormat) {
        guard format.commonFormat == .pcmFormatFloat32, !format.isInterleaved,
              format.channelCount == 1, (8000...48000).contains(format.sampleRate) else { return nil }
        clip = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: AVAudioFrameCount(format.sampleRate * 60))
    }

    func append(_ input: AVAudioPCMBuffer) {
        guard lock.try() else { return }
        defer { lock.unlock() }
        guard let clip, input.format == clip.format,
              input.frameLength <= clip.frameCapacity - clip.frameLength,
              let source = input.floatChannelData, let dest = clip.floatChannelData else {
            self.clip = nil
            return
        }
        dest[0].advanced(by: Int(clip.frameLength)).update(from: source[0], count: Int(input.frameLength))
        clip.frameLength += input.frameLength
    }

    func take() -> AVAudioPCMBuffer? {
        lock.lock()
        defer { clip = nil; lock.unlock() }
        guard let clip, clip.frameLength > 0 else { return nil }
        return clip
    }
}
