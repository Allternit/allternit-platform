import AVFoundation
import Combine
import Foundation
import SwiftUI

/// Turn state machine behind VoiceModeView (Phase 7b, Claude iOS voice-mode
/// parity). One turn: user speaks → live transcript (on-device Speech via
/// DictationController) → transcript sent through the EXISTING chat stream
/// path (ChatViewModel.sendMessage — the conversation stays in the normal
/// text thread) → the streamed reply is read aloud sentence-chunked
/// (SpeechSpeaker) → back to listening (hands-free) or idle (push-to-talk).
///
/// The view owns the DictationController/SpeechSpeaker objects and forwards
/// their changes here via SwiftUI `onChange` (the same wiring pattern
/// ComposerView uses for dictation) — no Combine inside the view model.
/// Errors surface in-place as a small status line; nothing here crashes.
@MainActor
final class VoiceModeViewModel: ObservableObject {
    /// Gradient-driving turn state. idle → listening → thinking (stream in
    /// flight) → speaking → listening…
    enum TurnState: String, Equatable, Sendable {
        case idle
        case listening
        case thinking
        case speaking
    }

    @Published private(set) var state: TurnState = .idle
    /// Live STT partial, rendered in italics at the bottom of the takeover.
    @Published var liveTranscript: String = ""
    /// The current reply's streamed text, rendered in serif.
    @Published private(set) var replyText: String = ""
    @Published var guideNext = false
    /// Mute gates BOTH directions: recognition won't (re)start and replies
    /// aren't read aloud while on.
    @Published private(set) var isMuted: Bool = false
    /// Small in-place error/status line (permission, engine, stream).
    @Published private(set) var statusLine: String? = nil
    /// "Cloud voice" / "On this device" once a session engine is running;
    /// nil on the system-recognizer path. Shown under the orb.
    @Published private(set) var engineLabel: String? = nil
    /// True while an engine is being chosen/connected (or its model is
    /// downloading) — the view shows "Connecting…" instead of "Tap to talk".
    @Published private(set) var isConnecting: Bool = false
    /// 0…1 while the on-device voice model downloads.
    @Published private(set) var modelProgress: Double? = nil

    /// Allternit Live: the run this call steers (live_run.v1). nil = no run.
    @Published private(set) var liveRun: LiveRunSnapshot? = nil
    /// The "+ On it." tool line after a steer (Eoj's pick: tool lines read "+ On it.").
    @Published private(set) var toolLine: String? = nil
    /// The needs-you item being edited (from the Edit button), if any.
    @Published var editingAskId: String? = nil
    private var liveTask: Task<Void, Never>?
    private var editObserver: NSObjectProtocol?

    private let chatViewModel: ChatViewModel
    /// voice_control state: replies stay text (not spoken) after reply_mode "text";
    /// end_call waits for the current speech, then ends the session.
    @Published private(set) var repliesAreText: Bool = false
    private var pendingEndCall = false
    private var appliedControlParts: Set<String> = []
    private var sessionOptions = VoiceSessionOptions()
    /// Called when a voice_control end_call finishes its speech. The host
    /// (VoiceHost) should run its normal end flow; when nil the model ends itself.
    var onEndCall: (() -> Void)?
    private let runtimeModelId: String?
    private let effort: String?
    // Owned by the view (its @StateObjects); weak so teardown can't keep
    // audio resources alive past the cover's dismissal.
    private weak var dictation: DictationController?
    private weak var speaker: SpeechSpeaker?

    /// The in-flight assistant reply's message id (captured right after
    /// sendMessage appends its placeholder).
    private var replyMessageId: String? = nil

    // Voice Session path (cloud or on-device engine). nil = system path.
    private var sessionClient: VoiceSessionClient?
    private var startTask: Task<Void, Never>?
    private var utteranceId = ""
    private var spokenLength = 0
    private var currentSpeakId: String?
    private var inSession: Bool { sessionClient != nil }
    /// Ends a conversation that listens with a pack being removed in Settings.
    private var packRemoval: AnyCancellable?
    private var startedAt: Date = Date()
    /// False once `endSession()` runs — late dictation/speech callbacks are
    /// dropped after the cover is gone.
    private var isActive: Bool = false
    /// Set when a dictation session is torn down by mute/interruption so its
    /// end isn't treated as a finished user turn.
    private var suppressNextDictationEnd: Bool = false
    /// `nonisolated(unsafe)` so deinit can unregister — same Swift 6.0
    /// deinit constraint DictationController documents (non-Sendable stored
    /// properties can't be read from a nonisolated deinit; here access is
    /// MainActor-only everywhere else and deinit has exclusive access).
    nonisolated(unsafe) private var interruptionObserver: NSObjectProtocol? = nil

    /// The bot's own Kokoro voice id, when it has one (replies on iOS 18+).
    var botVoice: String?

    init(chatViewModel: ChatViewModel, runtimeModelId: String? = nil, effort: String? = nil) {
        self.chatViewModel = chatViewModel
        self.runtimeModelId = runtimeModelId
        self.effort = effort
    }

    deinit {
        if let observer = interruptionObserver {
            NotificationCenter.default.removeObserver(observer)
        }
    }

    private var interactionMode: VoiceInteractionMode {
        SettingsStore.shared.voiceInteractionMode
    }

    /// True in push-to-talk mode — the mic button's hold gesture owns
    /// recognition starts (Settings → Voice settings → Mode).
    var isPushToTalk: Bool { interactionMode == .pushToTalk }

    // MARK: - Lifecycle

    /// Called from the view's onAppear with its audio objects. Configures
    /// the `.playAndRecord` session and enters the first turn — unless a
    /// DEBUG `-voice-state` fixture forces a static state for screenshots
    /// (no audio hardware on the simulator).
    func begin(dictation: DictationController, speaker: SpeechSpeaker) {
        self.dictation = dictation
        self.speaker = speaker
        startedAt = Date()
        isActive = true
        startLiveWatch()

        #if DEBUG
        if applyForcedStateIfAny() { return }
        #endif

        statusLine = nil
        startTask = Task { [weak self] in await self?.startBestRoute() }
    }

    /// Tries each engine `VoiceRouter` lists for the user's "Where voice
    /// runs" setting; the system recognizer path is the last resort.
    private func startBestRoute() async {
        let preference = SettingsStore.shared.voiceRoute
        let routes = VoiceRouter.candidates(preference: preference, pushToTalk: isPushToTalk)
        isConnecting = true
        defer { isConnecting = false; modelProgress = nil }
        var notice: String?
        for route in routes {
            guard isActive, !Task.isCancelled else { return }
            switch route {
            case .legacy:
                if let notice { statusLine = notice }
                startLegacy()
                return
            case .device, .openai, .openaiSTT, .openaiEleven, .openaiTTS, .elevenlabs:
                do {
                    try await startSession(route: route)
                    if let notice { statusLine = notice }
                    return
                } catch {
                    guard isActive else { return }
                    // Keep the first reason (e.g. a bad OpenAI key) over later ones.
                    notice = notice ?? VoiceRouter.fallbackNotice(for: error, from: route)
                }
            }
        }
    }

    private func startLegacy() {
        configurePlaybackSession()
        installInterruptionObserver()
        switch interactionMode {
        case .handsFree:
            startListening()
        case .pushToTalk:
            // The mic button's hold gesture owns recognition starts.
            state = .idle
        }
    }

    /// Starts a Voice Session on `route` (.device, .openai, .elevenlabs). Throws when it
    /// can't (the caller falls back or surfaces the error).
    private func startSession(route: VoiceRoute) async throws {
        guard await Self.ensureMicPermission() else {
            throw VoiceClientError.server(code: "mic_denied",
                message: "Microphone access is off. Turn it on in Settings › Allternit.")
        }
        let factory: VoiceTransportFactory
        var options = VoiceSessionOptions()
        options.language = SettingsStore.shared.speechLanguage?.rawValue
            ?? Locale.current.language.languageCode?.identifier ?? "en"
        switch route {
        case .openaiSTT, .openaiEleven:
            try ByokVoiceTransport.requireKey(.openai)
            let eleven = route == .openaiEleven
            if eleven { try ByokVoiceTransport.requireKey(.elevenlabs) }
            factory = { try ByokVoiceTransport.openAIListening(eleven: eleven) }
            engineLabel = eleven ? "OpenAI listens · ElevenLabs speaks" : "OpenAI listens · Phone speaks"
        case .openai:
            options.voice = SettingsStore.shared.voiceIdentifier
            try ByokVoiceTransport.requireKey(.openai)  // no key: the router falls back now
            factory = { try ByokVoiceTransport.openAI() }
            engineLabel = "On your OpenAI account"
        case .device, .openaiTTS, .elevenlabs:
            if route == .openaiTTS { try ByokVoiceTransport.requireKey(.openai) }
            if route == .elevenlabs { try ByokVoiceTransport.requireKey(.elevenlabs) }
            let packs = VoicePackManager.shared
            if !packs.isReady {
                statusLine = "Downloading the voice model…"
                let progressTask = Task { @MainActor [weak self] in
                    while !Task.isCancelled {
                        if case .downloading(let p) = packs.state { self?.modelProgress = p }
                        try? await Task.sleep(nanoseconds: 250_000_000)
                    }
                }
                await packs.install()
                progressTask.cancel()
                statusLine = nil
            }
            guard let paths = packs.paths else {
                if case .failed(let message) = packs.state { throw VoiceClientError.server(code: "pack", message: message) }
                throw VoiceClientError.server(code: "pack", message: "The on-device voice model isn't installed.")
            }
            options.voice = SettingsStore.shared.voiceIdentifier
            let listening = SettingsStore.shared.listening
            if LightListening.usesTinyAsr {
                let language = RecognitionLanguage.current
                options.language = language.tag
                packRemoval = SpeechPacks.shared.willRemove.sink { [weak self] packId in
                    guard let self, self.inSession, self.isActive,
                          packId == RecognitionLanguage(self.sessionOptions.language, picked: true).packId else { return }
                    if let onEndCall = self.onEndCall { onEndCall() } else { _ = self.endSession() }
                }
                try await ensureListening(in: language, listening: listening)
            }
            if route == .openaiTTS {
                factory = { try await ByokVoiceTransport.localListening(paths: paths, listening: listening, vendor: .openai) }
                engineLabel = "This phone listens · OpenAI reads replies"
            } else if route == .elevenlabs {
                // Your ElevenLabs account speaks; the device still listens.
                factory = { try await ByokVoiceTransport.elevenLabs(paths: paths, listening: listening) }
                engineLabel = "Voice by your ElevenLabs account"
            } else {
                if KokoroVoices.deviceSupported, !VoicePackManager.kokoro.isReady {
                    // Replies use the system voice until the Kokoro pack lands;
                    // the first session fetches it on Wi-Fi in the background.
                    Task { await VoicePackManager.kokoro.install(cellular: false) }
                }
                let engine = LocalVoiceEngineFactory.make(
                    paths: paths, listening: listening,
                    kokoroVoice: KokoroVoices.resolve(bot: botVoice),
                    speed: SettingsStore.shared.speechSpeed)
                factory = { engine }
                engineLabel = "On this device"
            }
        case .legacy:
            return
        }
        sessionOptions = options
        let client = VoiceSessionClient(factory: factory)
        client.onEvent = { [weak self] event in self?.handleSession(event) }
        sessionClient = client
        do {
            try await client.start(options: options)
        } catch {
            sessionClient = nil
            engineLabel = nil
            throw error
        }
        guard isActive else { client.end(); return }
        statusLine = nil
        state = .listening
    }

    /// Starts the language's pack download, and waits for it only when nothing
    /// else on this phone can listen in that language. Throws instead of
    /// listening in another one.
    private func ensureListening(in language: RecognitionLanguage, listening: ListeningPreference) async throws {
        let packs = SpeechPacks.shared
        packs.fetch(language, asking: true)
        if packs.paths(language) != nil { return }
        if listening == .automatic, await AppleSpeech.supports(language.locale) { return }
        if language.baseCode == "en", VoicePackManager.moonshine() != nil { return }
        guard language.packId != nil else {
            throw VoiceClientError.server(code: "language_unavailable", message: ListeningProblem.unavailable(language))
        }
        statusLine = "Downloading \(language.name) speech…"
        defer { statusLine = nil }
        while isActive, !Task.isCancelled {
            if case .downloading(let progress) = packs.state(language) {
                modelProgress = progress
            } else if !packs.isAsking {
                break
            }
            try? await Task.sleep(for: .milliseconds(250))
        }
        guard packs.paths(language) != nil else {
            throw VoiceClientError.server(code: "pack", message: ListeningProblem.notReady(language))
        }
    }

    private static func ensureMicPermission() async -> Bool {
        switch AVAudioApplication.shared.recordPermission {
        case .granted: return true
        case .denied: return false
        default: return await AVAudioApplication.requestRecordPermission()
        }
    }

    /// X button: tears down audio and returns the session length in seconds
    /// for the feed's "Voice chat ended · Ns" card.
    func endSession() -> Int {
        isActive = false
        stopLiveWatch()
        chatViewModel.pendingLiveResults = liveRun?.results ?? []
        startTask?.cancel()
        sessionClient?.end()
        sessionClient = nil
        packRemoval = nil
        suppressNextDictationEnd = true
        dictation?.stop()
        speaker?.stop()
        if let observer = interruptionObserver {
            NotificationCenter.default.removeObserver(observer)
            interruptionObserver = nil
        }
        try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
        return max(1, Int(Date().timeIntervalSince(startedAt)))
    }

    // MARK: - Controls

    /// Mic tap toggles mute. Muting mid-turn discards any in-flight
    /// recognition; unmuting in hands-free resumes listening.
    func toggleMute() {
        Haptics.light()
        isMuted.toggle()
        if isMuted { guideNext = false }
        if inSession {
            sessionClient?.setMuted(isMuted)
            if isMuted {
                liveTranscript = ""
                sessionClient?.cancelSpeech(id: currentSpeakId)
                if state == .listening { state = .idle }
            } else if state == .idle {
                state = .listening
            }
            return
        }
        if isMuted {
            suppressNextDictationEnd = true
            liveTranscript = ""
            dictation?.stop()
            speaker?.stop()
            if state == .listening || state == .speaking {
                state = .idle
            }
        } else if isActive, state == .idle, interactionMode == .handsFree {
            startListening()
        }
    }

    /// True while a tap on the reply area interrupts (thinking/speaking).
    var canInterrupt: Bool {
        state == .thinking || state == .speaking
    }

    /// Tap-to-interrupt — neither Claude's nor OpenAI's voice mode has
    /// barge-in, so this puts us ahead: speaking stops the TTS playback,
    /// thinking aborts the stream (the partial reply stays in the feed);
    /// either way the next turn starts (hands-free re-listens, PTT idles).
    func interrupt() {
        guard isActive else { return }
        if inSession {
            guard state == .thinking || state == .speaking else { return }
            Haptics.medium()
            sessionClient?.cancelSpeech(id: currentSpeakId)
            abortTurn()
            return
        }
        switch state {
        case .speaking:
            Haptics.medium()
            speaker?.stop()
            replyMessageId = nil
            advanceAfterSpeech()
        case .thinking:
            Haptics.medium()
            chatViewModel.stopStreaming()
            replyMessageId = nil
            advanceAfterSpeech()
        case .idle, .listening:
            break
        }
    }

    /// Push-to-talk: the mic button's hold gesture began.
    func pressBegan() {
        guard isActive, interactionMode == .pushToTalk, !isMuted else { return }
        guard state == .idle || state == .listening else { return }
        startListening()
    }

    /// Push-to-talk: released — stop recognition; the isRecording-false
    /// change forwards the transcript as a turn.
    func pressEnded() {
        guard isActive, interactionMode == .pushToTalk else { return }
        Task { [dictation] in await dictation?.finish() }
    }

    // MARK: - Dictation events (wired by the view's onChange)

    /// DictationController stopped recording (silence, end tap, PTT release,
    /// error). A non-empty transcript becomes the next turn.
    func dictationEnded() {
        guard isActive, !inSession else { return }
        if suppressNextDictationEnd {
            suppressNextDictationEnd = false
            return
        }
        let transcript = dictation?.transcript.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        if transcript.isEmpty {
            // Silence with nothing said: hands-free re-arms; PTT stays idle.
            if interactionMode == .handsFree, !isMuted, state == .listening {
                startListening()
            } else if state == .listening {
                state = .idle
            }
            return
        }
        sendTurn(transcript)
    }

    func dictationFailed(_ message: String) {
        guard isActive, !inSession else { return }
        statusLine = message
        state = .idle
    }

    // MARK: - Streaming reply (wired by the view's onChange)

    /// The chat feed changed — track the current reply's text and drive the
    /// thinking → speaking transition.
    func replyUpdated(_ messages: [MessageRecord]) {
        guard isActive, let replyMessageId,
              let reply = messages.first(where: { $0.id == replyMessageId }) else { return }
        guard state == .thinking || state == .speaking else { return }

        replyText = reply.content
        applyVoiceControlParts(of: reply)

        if inSession {
            sessionReplyUpdated(reply)
            return
        }

        if let error = reply.error {
            statusLine = error.title
            speaker?.stop()
            state = .idle
            self.replyMessageId = nil
            return
        }

        guard !reply.isStreaming, state == .thinking else { return }

        // Stream finished: read the reply sentence-chunked, then take the
        // next turn when the speaker drains (speakerFinished below).
        self.replyMessageId = nil
        if isMuted || reply.content.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            advanceAfterSpeech()
            return
        }
        state = .speaking
        // Dictation's teardown deactivated the audio session — re-apply the
        // playback configuration before queueing utterances.
        configurePlaybackSession()
        speakSentenceChunks(of: reply.content)
        // A reply whose chunks were all empty never starts the synthesizer —
        // don't park in .speaking waiting for a finish that never comes.
        if speaker?.isSpeaking != true {
            advanceAfterSpeech()
        }
    }

    /// SpeechSpeaker drained its queue (wired from `speaker.isSpeaking`).
    func speakerFinished() {
        guard isActive, !inSession, state == .speaking else { return }
        advanceAfterSpeech()
    }

    // MARK: - Voice Session events

    private func handleSession(_ event: VoiceSessionClientEvent) {
        guard isActive else { return }
        switch event {
        case .state(let connection):
            switch connection {
            case .reconnecting(let attempt):
                statusLine = "Reconnecting… (\(attempt)/\(VoiceSessionClient.maxReconnectAttempts))"
            case .ready:
                if statusLine?.hasPrefix("Reconnecting") == true { statusLine = nil }
            case .failed(let message):
                sessionClient = nil
                statusLine = message
                state = .idle
            case .idle, .connecting, .ended:
                break
            }
        case .reconnected:
            // Speech in flight was lost with the old connection.
            currentSpeakId = nil
            if state == .speaking { state = .listening }
        case .server(let server):
            handleServer(server)
        }
    }

    private func handleServer(_ event: VoiceServerEvent) {
        switch event {
        case .speechStarted:
            if state == .idle || state == .listening { state = .listening }
        case .transcriptDelta(_, let text), .transcriptFinal(_, let text):
            liveTranscript = text
        case .turnEnded(let text, _):
            let transcript = text.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !transcript.isEmpty, !isMuted else { return }
            sendTurn(transcript)
        case .speakStarted(let id):
            currentSpeakId = id
            if replyMessageId != nil || state == .thinking { state = .speaking }
        case .speakEnded(let id):
            guard id == currentSpeakId || currentSpeakId == nil else { return }
            currentSpeakId = nil
            // The reply may still be streaming more sentences; only go back
            // to listening once it is complete.
            if replyMessageId == nil, state == .speaking { state = .listening }
            if replyMessageId == nil { finishPendingEndCall() }
        case .speakInterrupted:
            // Barge-in: the engine stopped; stop the agent's turn too.
            abortTurn()
        case .error(let code, let message, let fatal):
            if code == "turn_unavailable" { return }
            if fatal { statusLine = message } else if code != "bad_message" { statusLine = message }
        case .ready, .speechStopped:
            break
        }
    }

    // MARK: - voice_control

    /// Applies `{language?, speed?, reply_mode?, end_call?}` from a `control`
    /// stream event or a completed `voice_control` tool part.
    func applyControl(_ control: AgentChatEvent.VoiceControl) {
        guard isActive else { return }
        if let language = control.language?.trimmingCharacters(in: .whitespacesAndNewlines), !language.isEmpty {
            if let known = SpeechLanguage.matching(language) { SettingsStore.shared.speechLanguage = known }
            sessionOptions.language = language
            sessionClient?.updateOptions(sessionOptions)
        }
        if let speed = control.speed, speed > 0 {
            // New utterances read this; the engine's live rate follows on the next session.
            SettingsStore.shared.speechSpeed = min(max(speed, 0.5), 2.0)
        }
        if let mode = control.replyMode {
            repliesAreText = (mode == "text")
        }
        if control.endCall { pendingEndCall = true }
    }

    /// Ends the call after the current speech, when `end_call` asked for it.
    private func finishPendingEndCall() {
        guard pendingEndCall, isActive else { return }
        pendingEndCall = false
        if let onEndCall { onEndCall() } else { _ = endSession() }
    }

    private func applyVoiceControlParts(of reply: MessageRecord) {
        for call in reply.toolCalls where call.toolName == GapToolMetadata.voiceControl {
            guard let gap = call.gap, gap.ok != false, !appliedControlParts.contains(call.id) else { continue }
            appliedControlParts.insert(call.id)
            applyControl(.init(language: gap.language, speed: gap.speed, replyMode: gap.replyMode,
                               endCall: gap.action == "end_call"))
        }
    }

    /// Ends the current reply (tap-to-interrupt or barge-in): aborts the
    /// agent stream, keeps the partial reply in the thread, back to listening.
    private func abortTurn() {
        chatViewModel.stopStreaming()
        replyMessageId = nil
        currentSpeakId = nil
        state = isMuted ? .idle : .listening
    }

    /// Streams the reply's new text to the engine as it arrives.
    private func sessionReplyUpdated(_ reply: MessageRecord) {
        applyVoiceControlParts(of: reply)
        if let error = reply.error {
            statusLine = error.title
            sessionClient?.cancelSpeech(id: currentSpeakId)
            replyMessageId = nil
            state = isMuted ? .idle : .listening
            return
        }
        let content = reply.content
        if !isMuted, !repliesAreText, content.count > spokenLength {
            let delta = String(content.dropFirst(spokenLength))
            spokenLength = content.count
            sessionClient?.speakDelta(id: utteranceId, text: delta)
        }
        guard !reply.isStreaming else { return }
        replyMessageId = nil
        if isMuted || repliesAreText || content.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            state = isMuted ? .idle : .listening
            finishPendingEndCall()
            return
        }
        sessionClient?.speakDone(id: utteranceId)
        // speak.ended returns the state to listening; if nothing is playing
        // (engine had no speakable text) it still sends started+ended.
    }

    // MARK: - Turns

    private func startListening() {
        guard !isMuted, let dictation else { return }
        statusLine = nil
        liveTranscript = ""
        state = .listening
        Task { await dictation.start() }
    }

    private func sendTurn(_ transcript: String) {
        liveTranscript = ""
        replyText = ""
        statusLine = nil
        state = .thinking
        utteranceId = UUID().uuidString
        spokenLength = 0
        currentSpeakId = nil
        // A final turn during a non-terminal run steers it; it is not a new run.
        if let run = liveRun, !run.isTerminal {
            steerRun(run, text: transcript)
            return
        }
        let message = guideNext ? "Guide me on the selected screen. Point out the control if available and explain it aloud. Do not act for me or request more access. " + transcript : transcript
        guideNext = false
        chatViewModel.sendMessage(message, runtimeModelId: runtimeModelId, effort: effort)
        // sendMessage appends the user bubble + streaming assistant
        // placeholder synchronously — the placeholder is the reply.
        replyMessageId = chatViewModel.messages.last(where: { $0.role == "assistant" })?.id
        if replyMessageId == nil {
            // Never happens with the current send path, but degrade instead
            // of parking in .thinking forever.
            statusLine = "Couldn't start the reply stream."
            state = .idle
        }
    }

    // MARK: - Allternit Live

    /// Keeps `liveRun` current while the call is up: the run for this chat
    /// thread, else the first active run. The phone has no new transport, so
    /// it reads the run the computer builds (`GET live/runs?active=1`).
    private func startLiveWatch() {
        liveTask?.cancel()
        liveTask = Task { [weak self] in
            while !Task.isCancelled {
                await self?.refreshLiveRun()
                try? await Task.sleep(nanoseconds: 2_000_000_000)
            }
        }
        editObserver = NotificationCenter.default.addObserver(forName: .liveRunEditRequested, object: nil, queue: .main) { [weak self] note in
            let runId = note.userInfo?["runId"] as? String
            Task { @MainActor in
                guard let self, runId == nil || runId == self.liveRun?.runId else { return }
                self.editingAskId = self.liveRun?.needsYou.first?.id
            }
        }
    }

    private func stopLiveWatch() {
        liveTask?.cancel()
        liveTask = nil
        if let editObserver { NotificationCenter.default.removeObserver(editObserver) }
        editObserver = nil
    }

    private func refreshLiveRun() async {
        guard isActive else { return }
        do {
            let runs = try await LiveRunClient().activeRuns()
            let pick = runs.first { $0.runId == liveRun?.runId } ?? runs.first
            // A finished run stays on the deck until the next one starts.
            if let pick { liveRun = pick } else if liveRun?.isTerminal == false { liveRun = nil }
        } catch {
            // Offline or no computer: the call still works as a plain voice chat.
        }
    }

    private func steerRun(_ run: LiveRunSnapshot, text: String) {
        statusLine = nil
        toolLine = "+ On it."
        Task { [weak self] in
            do {
                let updated = try await LiveRunClient().command(runId: run.runId, ["command": "steer", "text": text])
                await MainActor.run { if let updated { self?.liveRun = updated } }
            } catch {
                await MainActor.run { self?.statusLine = (error as? IntentFailure)?.dialog ?? CalmCopy.fallback }
            }
            await MainActor.run {
                guard let self, self.isActive else { return }
                self.state = .idle
                self.advanceAfterSpeech()
            }
        }
    }

    /// Stop on the deck: every actor stops (`stop` command, no actorId).
    func stopRun() {
        guard let run = liveRun, !run.isTerminal else { return }
        Haptics.medium()
        Task { [weak self] in
            if let updated = try? await LiveRunClient().command(runId: run.runId, ["command": "stop"]) {
                await MainActor.run { self?.liveRun = updated }
            }
        }
    }

    /// Send (approve) or Not yet on an open ask; `edit` carries the new text.
    func answer(_ ask: LiveRunSnapshot.Ask, action: String, text: String? = nil) {
        guard let run = liveRun else { return }
        Haptics.selection()
        var body: [String: String] = ["command": "answer", "needsYouId": ask.id, "action": action]
        if let text, !text.isEmpty { body["text"] = text }
        Task { [weak self] in
            do {
                if let updated = try await LiveRunClient().command(runId: run.runId, body) {
                    await MainActor.run { self?.liveRun = updated; self?.editingAskId = nil }
                }
            } catch {
                await MainActor.run { self?.statusLine = (error as? IntentFailure)?.dialog ?? CalmCopy.fallback }
            }
        }
    }

    /// A result card button (`result_action`: send, edit, open).
    func resultAction(_ result: LiveRunSnapshot.Result, action: String) {
        guard let run = liveRun else { return }
        Haptics.selection()
        Task { [weak self] in
            if let updated = try? await LiveRunClient().command(
                runId: run.runId, ["command": "result_action", "resultId": result.id, "action": action]) {
                await MainActor.run { self?.liveRun = updated }
            }
        }
    }

    /// Next turn after a spoken reply: hands-free re-listens, PTT idles.
    private func advanceAfterSpeech() {
        guard isActive else { return }
        if interactionMode == .handsFree, !isMuted {
            // Back to record mode for the next turn.
            startListening()
        } else {
            state = .idle
        }
    }

    /// Splits the reply into sentences and queues them on SpeechSpeaker so
    /// prosody pauses land naturally (one utterance per sentence).
    private func speakSentenceChunks(of text: String) {
        for sentence in Self.sentences(in: text) {
            speaker?.speakChunk(sentence)
        }
    }

    /// Sentence splitter: breaks after ., !, ?, or a newline, keeping the
    /// terminator. Good enough for speech chunking — abbreviations just
    /// produce shorter chunks, not wrong words.
    nonisolated static func sentences(in text: String) -> [String] {
        var sentences: [String] = []
        var current = ""
        for character in text {
            current.append(character)
            if character == "." || character == "!" || character == "?" || character == "\n" {
                let trimmed = current.trimmingCharacters(in: .whitespacesAndNewlines)
                if !trimmed.isEmpty { sentences.append(trimmed) }
                current = ""
            }
        }
        let trimmed = current.trimmingCharacters(in: .whitespacesAndNewlines)
        if !trimmed.isEmpty { sentences.append(trimmed) }
        return sentences
    }

    // MARK: - Audio session

    /// `.playAndRecord` with duck-others so a reply reads through the
    /// speaker while the session can flip back to recording for the next
    /// turn without a category change. DictationController reconfigures to
    /// `.record` while it runs; this is re-applied before playback.
    private func configurePlaybackSession() {
        let session = AVAudioSession.sharedInstance()
        try? session.setCategory(.playAndRecord, mode: .default, options: [.duckOthers, .defaultToSpeaker])
        try? session.setActive(true, options: .notifyOthersOnDeactivation)
    }

    /// Phone-call / Siri interruptions: pause in place; resume hands-free
    /// listening when the system says we may.
    private func installInterruptionObserver() {
        interruptionObserver = NotificationCenter.default.addObserver(
            forName: AVAudioSession.interruptionNotification,
            object: nil,
            queue: .main
        ) { [weak self] notification in
            // Extract Sendable values before hopping to the MainActor — the
            // notification's userInfo dictionary isn't Sendable.
            guard let info = notification.userInfo,
                  let rawType = info[AVAudioSessionInterruptionTypeKey] as? UInt,
                  let type = AVAudioSession.InterruptionType(rawValue: rawType) else { return }
            let rawOptions = info[AVAudioSessionInterruptionOptionKey] as? UInt ?? 0
            Task { @MainActor in
                guard let self, self.isActive else { return }
                switch type {
                case .began:
                    self.suppressNextDictationEnd = true
                    self.dictation?.stop()
                    self.speaker?.stop()
                    self.statusLine = "Paused — audio interrupted"
                    self.state = .idle
                case .ended:
                    let options = AVAudioSession.InterruptionOptions(rawValue: rawOptions)
                    if options.contains(.shouldResume), self.interactionMode == .handsFree, !self.isMuted {
                        self.startListening()
                    }
                @unknown default:
                    break
                }
            }
        }
    }

    // MARK: - DEBUG fixtures

    #if DEBUG
    /// `-voice-state listening|thinking|speaking` (DEBUG only): pins the
    /// takeover in one gradient state with fixture text for screenshot
    /// verification — the simulator has no real microphone. Returns true
    /// when a fixture was applied (real audio is skipped entirely).
    private func applyForcedStateIfAny() -> Bool {
        guard let raw = UserDefaults.standard.string(forKey: "voice-state") else { return false }
        switch raw {
        case "idle":
            state = .idle
        case "listening":
            state = .listening
            liveTranscript = "So the deploy should run before the…"
        case "thinking":
            state = .thinking
        case "speaking":
            state = .speaking
            replyText = "Good thought — running the deploy first keeps the migration reversible. I'd stage it behind the feature flag, watch error rates for ten minutes, then roll it out to everyone."
        default:
            return false
        }
        return true
    }
    #endif
}


// MARK: - Allternit Live run (live_run.v1)

/// What the phone reads from a `LiveRun` (CONTRACT section 2). The phone
/// only needs the call view's fields; unknown fields are ignored, as the
/// contract requires of readers.
struct LiveRunSnapshot: Equatable, Sendable {
    struct Ask: Equatable, Sendable, Identifiable {
        var id: String
        var kind: String
        var title: String
        var detail: String?
        var appName: String?
        var actions: [String]
    }

    struct Row: Equatable, Sendable {
        var label: String
        var value: String
    }

    struct Result: Equatable, Sendable, Identifiable {
        var id: String
        var status: String
        var title: String
        var value: String?
        var detail: String?
        var appName: String?
        var rows: [Row]
        var actions: [String]
    }

    var runId: String
    var state: String
    var actorCount: Int
    var needsYou: [Ask]
    var results: [Result]
    var summary: String?
    /// This device can show "Their screen, live" (local preview only).
    var previewAvailable: Bool
    var displayMode: String

    var isTerminal: Bool { state == "done" || state == "stopped" || state == "error" }

    init?(_ json: [String: Any]) {
        guard let runId = json["runId"] as? String, let state = json["state"] as? String else { return nil }
        self.runId = runId
        self.state = state
        actorCount = (json["actors"] as? [[String: Any]])?.count ?? 0
        summary = json["summary"] as? String
        let display = json["display"] as? [String: Any]
        previewAvailable = display?["previewAvailable"] as? Bool ?? false
        displayMode = display?["mode"] as? String ?? "here"
        needsYou = (json["needsYou"] as? [[String: Any]] ?? []).compactMap { o in
            guard let id = o["id"] as? String, let title = o["title"] as? String else { return nil }
            return Ask(id: id, kind: o["kind"] as? String ?? "other", title: title,
                       detail: o["detail"] as? String,
                       appName: (o["app"] as? [String: Any])?["name"] as? String,
                       actions: o["actions"] as? [String] ?? [])
        }
        results = (json["results"] as? [[String: Any]] ?? []).compactMap { o in
            guard let id = o["id"] as? String, let title = o["title"] as? String else { return nil }
            let rows = (o["rows"] as? [[String: Any]] ?? []).compactMap { r -> Row? in
                guard let l = r["label"] as? String, let v = r["value"] as? String else { return nil }
                return Row(label: l, value: v)
            }
            return Result(id: id, status: o["status"] as? String ?? "done", title: title,
                          value: o["value"] as? String, detail: o["detail"] as? String,
                          appName: (o["app"] as? [String: Any])?["name"] as? String,
                          rows: rows, actions: o["actions"] as? [String] ?? [])
        }
    }

    /// Island words for the in-app bar and the deck header.
    var label: String {
        switch state {
        case "listening": return "Listening"
        case "needs_you": return needsYou.first?.appName.map { "\($0) needs you" } ?? "Needs you"
        case "done": return "Done"
        case "stopped": return "Stopped"
        case "error": return "Something went wrong"
        case "away": return "On their own computer"
        default: return actorCount <= 1 ? "Working" : "\(actorCount) working"
        }
    }
}

/// The Live run routes on the user's computer (CONTRACT section 3), reached
/// the way the bar reaches `bar/...` (`BarWire.call`).
struct LiveRunClient: Sendable {
    private var api: APIClient { .shared }

    func activeRuns() async throws -> [LiveRunSnapshot] {
        let json = try await BarWire.call(api, "GET", "live/runs?active=1")
        return (json["runs"] as? [[String: Any]] ?? []).compactMap(LiveRunSnapshot.init)
    }

    func run(_ runId: String) async throws -> LiveRunSnapshot? {
        LiveRunSnapshot(try await BarWire.call(api, "GET", "live/runs/\(BarWire.escape(runId))"))
    }

    /// `POST live/runs/{runId}/commands`; the body carries `command` and its fields.
    func command(runId: String, _ body: [String: Any]) async throws -> LiveRunSnapshot? {
        var body = body
        body["runId"] = runId
        return LiveRunSnapshot(try await BarWire.call(api, "POST", "live/runs/\(BarWire.escape(runId))/commands", body: body,
                                                      personProof: body["action"] as? String == "approve" || body["action"] as? String == "send"))
    }
}

/// The app's side of the Live Activity Send button: `answer` with
/// `approve` on the run's oldest open ask. The title must still match what
/// the activity showed; otherwise the person reviews it in the app.
extension AppLiveActivityActions {
    func answerNeedsYou(runId: String, expectedTitle: String?, approve: Bool) async -> LiveActivityActionOutcome {
        let assertion = await BackgroundAssertion.begin(name: "live-activity-answer")
        let outcome = await Self.answer(runId: runId, expectedTitle: expectedTitle, approve: approve)
        await assertion.end()
        return outcome
    }

    private static func answer(runId: String, expectedTitle: String?, approve: Bool) async -> LiveActivityActionOutcome {
        do {
            let client = LiveRunClient()
            guard let run = try await client.run(runId), let ask = run.needsYou.first else { return .done }
            if let expectedTitle, !expectedTitle.isEmpty, expectedTitle != ask.title { return .changed }
            _ = try await client.command(runId: runId, ["command": "answer", "needsYouId": ask.id,
                                                       "action": approve ? "approve" : "not_yet"])
            return .done
        } catch let failure as IntentFailure {
            switch failure {
            case .signedOut: return .signedOut
            case .offline, .noComputer: return .offline
            default: return .failed
            }
        } catch {
            return .failed
        }
    }
}
