import Combine
import CryptoKit
import SwiftUI

@MainActor
final class InterpretStore: ObservableObject {
  static let shared = InterpretStore()
  @Published var presented = false
  @Published var showingSetup = false
  @Published private(set) var guestLink: InterpretGuestInvite?
  @Published private(set) var live: InterpretLiveTrack?
  @Published private(set) var historyCursor: String?
  @Published private(set) var invitation: InterpretInvitation?
  @Published private(set) var activeTrack = "a"
  @Published private(set) var sharedSource: URL?
  @Published private(set) var accountScope = UUID()
  @Published private(set) var language: InterpretLanguage = .so
  @Published private(set) var capabilities: InterpretCapabilities?
  @Published private(set) var session: InterpretSession?
  @Published private(set) var contexts: [InterpretContext] = []
  @Published private(set) var turns: [InterpretTurn] = []
  @Published private(set) var localSource: URL?
  @Published private(set) var busy = false
  @Published private(set) var notice: String?
  @Published private(set) var failure: InterpretFailure?
  @Published private(set) var pendingRecovery = false
  @Published private(set) var pause: InterpretPauseReason?
  private var resumeListening = false
  let audio = InterpretAudio()
  private var owner: String?
  private var client: InterpretClient?
  private var task: Task<Void, Never>?
  private var outputTask: Task<Void, Never>?
  private var generation = UUID()
  private var outputGeneration = UUID()
  private var pending: Pending?
  private var cachedSpeech: [String: URL] = [:]
  private var activeTurn: InterpretTurn?
  private var expiryTask: Task<Void, Never>?
  private var liveObservation: AnyCancellable?
  private var liveConnectTask: Task<Void, Never>?
  private var liveSubmitTask: Task<Void, Never>?
  private var liveFinals: [String] = []
  private var replayExpired = false
  private var recoverySeq = 0
  private var recoveryWaiting: [String] = []
  private struct LiveCheckpoint: Codable {
    let sessionID: String
    let track: String
    let afterSeq: Int
    let waiting: [String]
    let finals: [String]
  }
  private func liveJournalURL() throws -> URL { try journalURL().appendingPathExtension("live") }
  private func persistLive() throws {
    guard let session else { return }
    let value = LiveCheckpoint(
      sessionID: session.id, track: activeTrack, afterSeq: recoverySeq,
      waiting: recoveryWaiting, finals: liveFinals)
    try JSONEncoder().encode(value).write(
      to: liveJournalURL(), options: [.atomic, .completeFileProtection])
  }
  private var streams: [String: InterpretSpeechStream] = [:]
  private var downloadingTurnID: String?
  private var queuedFinalPlayback: [InterpretTurn] = []
  private var recipientTurnID: String?
  private var recipientQueue: [String] = []
  private var queuedSpeech: [String: [Data]] = [:]
  private var queuedMime: [String: String] = [:]
  private var finishedSpeech = Set<String>()
  private var queuedSpeechBytes = 0
  private var streamedTurns = Set<String>()
  private var speechSequences: [String: Int] = [:]
  private var liveGeneration = UUID()
  private var mutedTurns = Set<String>()
  private var playingTurnID: String?
  private var captureTask: Task<Void, Never>?
  private var pendingJoin: InterpretInvitation?
  private var fallbackTasks: [String: Task<Void, Never>] = [:]
  private var autoPlayedTurns = Set<String>()
  private var entrySessionID: String?
  private struct RetainedRecording {
    let url: URL
    let duration: Int
    let language: InterpretLanguage
    var sessionID: String?
  }
  private var lastRecording: RetainedRecording?
  private struct Pending: Codable {
    let path: String
    let body: Data
    let key: String
    let revision: Int?
    let kind: String
  }
  private init() {
    audio.playbackFinished = { [weak self] in
      guard let self else { return }
      let token = self.liveGeneration
      Task { await self.advanceRecipient(token: token) }
    }
    audio.finished = { [weak self] url, duration in self?.submitRecording(url, duration: duration) }
    audio.pauseRequested = { [weak self] reason in self?.pauseForAudio(reason) }
    audio.remoteToggle = { [weak self] in
      guard let self else { return }
      if self.pause != nil { self.resume() } else { self.talk() }
    }
    audio.remotePlay = { [weak self] in
      guard let self else { return }
      if self.pause != nil { self.resume() } else if self.live?.listening != true { self.talk() }
    }
    audio.remotePause = { [weak self] in
      if self?.live?.listening == true { self?.stopLive() }
    }
    audio.interrupted = { [weak self] in
      self?.suspend()
      self?.notice =
        "Audio was interrupted or the route changed. Check your headphones, then tap Talk or Listen again."
    }
  }
  var signedIn: Bool { accountID != nil }
  private var accountID: String? {
    let auth = AuthManager.shared
    guard auth.isClerkConfigured, auth.isSignedIn else { return nil }
    return auth.currentUserId
  }
  private var admissionAvailable: Bool {
    capabilities?.usage.allowed == true || session?.agencyId != nil || (session?.mode == "two_person" && activeTrack == "b")
  }
  var humanPaused: Bool { ["human", "ending"].contains(session?.assistance?.state ?? "") }
  var canTalk: Bool { !humanPaused && ready("stt") && ready("text") && admissionAvailable && !pendingRecovery }
  var canAsk: Bool { !humanPaused && ready("text") && admissionAvailable && !busy && !pendingRecovery }
  func ready(_ operation: String) -> Bool {
    capabilities?.languages[language.rawValue]?[operation]?.ready == true
  }
  private func preference(_ suffix: String) -> String {
    "interpret.\(owner ?? "signed-out").\(suffix)"
  }
  private func journalURL() throws -> URL {
    guard let owner else { throw CancellationError() }
    let hash = SHA256.hash(data: Data(owner.utf8)).map { String(format: "%02x", $0) }.joined()
    let dir = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
      .appendingPathComponent("Interpret", isDirectory: true)
    try FileManager.default.createDirectory(
      at: dir, withIntermediateDirectories: true,
      attributes: [.protectionKey: FileProtectionType.complete])
    return dir.appendingPathComponent(hash + ".json")
  }
  private func savePending(_ value: Pending?) throws {
    let url = try journalURL()
    if let value {
      try JSONEncoder().encode(value).write(to: url, options: [.atomic, .completeFileProtection])
    } else if FileManager.default.fileExists(atPath: url.path) {
      try FileManager.default.removeItem(at: url)
    }
    pending = value
    pendingRecovery = value != nil
  }
  private static func date(_ value: String) -> Date? {
    let formatter = ISO8601DateFormatter()
    formatter.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
    return formatter.date(from: value) ?? ISO8601DateFormatter().date(from: value)
  }
  private func clearMedia() {
    InterpretMedia.clear()
    localSource = nil
    cachedSpeech = [:]
    lastRecording = nil
    sharedSource = nil
    if let owner {
      client?.cancel()
      client = InterpretClient(owner: owner)
    }
  }
  func resetAccount(preserveUnboundShare: Bool = false) {
    expiryTask?.cancel()
    expiryTask = nil
    showingSetup = false
    guestLink = nil
    accountScope = UUID()
    suspend()
    if let url = try? liveJournalURL() { try? FileManager.default.removeItem(at: url) }
    recoverySeq = 0
    recoveryWaiting = []
    if let url = try? journalURL() { try? FileManager.default.removeItem(at: url) }
    if owner != nil { UserDefaults.standard.removeObject(forKey: preference("session")) }
    if owner != nil || !preserveUnboundShare {
      InterpretShareInbox.clear()
      pendingJoin = nil
    }
    client?.cancel()
    client = nil
    owner = nil
    session = nil
    contexts = []
    turns = []
    capabilities = nil
    localSource = nil
    cachedSpeech = [:]
    lastRecording = nil
    sharedSource = nil
    pending = nil
    pendingRecovery = false
    failure = nil
    notice = nil
    mutedTurns = []
    playingTurnID = nil
    activeTurn = nil
    activeTrack = "a"
    invitation = nil
    streamedTurns = []
    speechSequences = [:]
    InterpretMedia.clear()
  }
  func bindAccount() {
    let next = accountID
    guard next != owner else { return }
    resetAccount(preserveUnboundShare: owner == nil)
    owner = next
    InterpretShareInbox.bind(next)
    guard let next else { return }
    client = InterpretClient(owner: next)
    language =
      UserDefaults.standard.string(forKey: preference("language")).flatMap(
        InterpretLanguage.init(rawValue:)) ?? .so
    if let url = try? journalURL(), let data = try? Data(contentsOf: url) {
      pending = try? JSONDecoder().decode(Pending.self, from: data)
      pendingRecovery = pending != nil
    }
  }
  func open(sessionID: String? = nil) {
    bindAccount()
    presented = true
    if let pendingJoin, signedIn {
      self.pendingJoin = nil
      join(pendingJoin)
      return
    }
    if let sessionID, UUID(uuidString: sessionID) != nil { entrySessionID = sessionID }
    if let id = entrySessionID, owner != nil {
      UserDefaults.standard.set(id, forKey: preference("session"))
      entrySessionID = nil
      session = nil
      contexts = []
      turns = []
      localSource = nil
    }
    refresh()
  }
  func chooseLanguage(_ value: InterpretLanguage) {
    guard language != value else { return }
    suspend()
    language = value
    UserDefaults.standard.set(value.rawValue, forKey: preference("language"))
    // Existing sessions retain their admitted track language. A new session
    // prevents recorded source language being mislabeled after a change.
    session = nil
    contexts = []
    turns = []
    localSource = nil
    UserDefaults.standard.removeObject(forKey: preference("session"))
    notice = "Language saved. Start a new conversation in \(value.label)."
  }
  private func run(_ operation: @escaping @MainActor (InterpretClient, UUID) async throws -> Void) {
    guard let client else {
      notice = "Sign in to Allternit to use translation."
      return
    }
    task?.cancel()
    generation = UUID()
    let token = generation
    busy = true
    failure = nil
    task = Task { [weak self] in
      guard let self else { return }
      do { try await operation(client, token) } catch is CancellationError {} catch {
        guard self.valid(token) else { return }
        self.failure =
          error as? InterpretFailure ?? .local("connection-unavailable", error.localizedDescription)
        if self.pending != nil {
          self.notice =
            "The request may have been accepted. Recover the same request; do not send it again."
        }
      }
      if self.valid(token) {
        self.busy = false
      }
    }
  }
  private func valid(_ token: UUID) -> Bool { generation == token && owner == accountID }
  private func check(_ token: UUID) throws {
    guard valid(token) else { throw CancellationError() }
    try Task.checkCancellation()
  }
  func refresh() {
    bindAccount()
    run { [self] client, token in
      let caps: InterpretCapabilities = try await client.call("interpret/capabilities")
      try check(token)
      guard caps.version == 1 else {
        throw InterpretFailure.local(
          "provider-protocol-error", "Update Allternit to use this service version.")
      }
      capabilities = caps
      if session == nil && UserDefaults.standard.string(forKey: preference("session")) == nil && !pendingRecovery {
        if let profile = try? await client.getProfile() {
          try check(token)
          showingSetup = profile.consentVersion != "interpret-consent-2026-12" || profile.onboardedAt == nil
          if !showingSetup, let first = profile.languages.first { language = first }
        }
      }
      if let id = UserDefaults.standard.string(forKey: preference("session")),
        UUID(uuidString: id) != nil
      {
        do {
          let restored: InterpretSession = try await client.call("interpret/sessions/\(id)")
          try check(token)
          try accept(restored)
          try await loadHistory(client, token: token)
          if replayExpired {
            // Explicit replay-expired recovery uses the fetched session/history,
            // never an initial WS confirmation, to establish a new baseline.
            live?.stop()
            live = nil
            recoverySeq = restored.lastSeq
            try persistLive()
            replayExpired = false
            notice =
              recoveryWaiting.isEmpty
              ? "History recovered. Tap Talk to reconnect."
              : "History recovered. An earlier phrase is still unresolved; it will not be replayed."
          }
        } catch let error as InterpretFailure
          where ["not-found", "context-expired"].contains(error.code)
        {
          try check(token)
          clearMedia()
          session = nil
          contexts = []
          turns = []
          UserDefaults.standard.removeObject(forKey: preference("session"))
          notice = "This conversation expired. Start a new one."
        }
      }
      try check(token)
      if !caps.usage.allowed {
        notice =
          "Translation is unavailable for this account (\(caps.usage.reason ?? "usage-cap-reached"))."
      }
      if pendingRecovery {
        notice = "An earlier request needs recovery. Recover it before sending another request."
      }
    }
  }
  private func accept(_ value: InterpretSession) throws {
    if session?.id != value.id { guestLink = nil }
    try InterpretWire.validate(value)
    if let expiry = Self.date(value.expiresAt), expiry <= Date() {
      clearMedia()
      throw InterpretFailure.local("context-expired", "This conversation expired.")
    }
    guard UUID(uuidString: value.id) != nil, value.state == "open",
      ["single", "two_person"].contains(value.mode)
    else {
      throw InterpretFailure.local(
        "device-capability-required",
        "This phone supports a single-person translation conversation. Two-person audio is not verified on this device."
      )
    }
    if ["human", "ending"].contains(value.assistance?.state ?? "") { suspend() }
    session = value
    scheduleExpiry(value)
    activeTrack = UserDefaults.standard.string(forKey: preference("track.\(value.id)")) ?? "a"
    language =
      value.tracks.first(where: { $0.track == activeTrack })?.sourceLanguage
      ?? value.preferredLanguage
    UserDefaults.standard.set(value.id, forKey: preference("session"))
  }
  private func scheduleExpiry(_ session: InterpretSession) {
    expiryTask?.cancel()
    guard let expiry = Self.date(session.expiresAt) else { return }
    let delay = max(0, expiry.timeIntervalSinceNow)
    let scope = accountScope
    expiryTask = Task { [weak self] in
      do { try await Task.sleep(for: .seconds(delay)) } catch { return }
      guard let self, scope == self.accountScope, self.session?.id == session.id else { return }
      self.suspend()
      self.clearMedia()
      self.session = nil
      self.contexts = []
      self.turns = []
      self.failure = .local("context-expired", "This conversation expired. Start a new one.")
    }
  }
  private func loadHistory(_ client: InterpretClient, token: UUID) async throws {
    guard let session else { return }
    var loaded: [InterpretContext] = []
    for id in session.contextIds.prefix(20) {
      guard UUID(uuidString: id) != nil else { throw URLError(.cannotParseResponse) }
      let context: InterpretContext = try await client.call(
        "interpret/sessions/\(session.id)/contexts/\(id)")
      try check(token)
      loaded.append(context)
    }
    contexts = loaded
    let page: InterpretPage<InterpretTurn> = try await client.call(
      "interpret/sessions/\(session.id)/turns?limit=5")
    try check(token)
    turns = page.items.reversed()
    historyCursor = page.nextCursor
    if let current = turns.last(where: { !$0.terminal || $0.result?.speech.state == "pending" }) {
      try await poll(current, client: client, token: token)
    }
  }
  private func performPending<T: Decodable>(_ value: Pending, client: InterpretClient) async throws
    -> T
  {
    do {
      return try await client.call(
        value.path, method: "POST", body: value.body, key: value.key, revision: value.revision)
    } catch let error as InterpretFailure {
      guard owner == client.owner else { throw CancellationError() }
      // These are definite admission rejections. Unknown provider/storage
      // outcomes retain the identical body/key for recovery.
      if [
        "invalid-request", "language-unsupported", "media-invalid", "media-too-large",
        "media-not-ready",
        "revision-conflict", "context-expired", "not-found", "forbidden", "unauthorized",
        "credits_required", "credits_exhausted", "usage-cap-reached", "provider-unconfigured",
        "capability-unverified", "policy-unconfigured", "device-capability-required",
      ].contains(error.code) {
        try savePending(nil)
      }
      throw error
    }
  }
  private func write<T: Decodable, B: Encodable>(
    _ path: String, body: B, kind: String, client: InterpretClient, token: UUID,
    revision: Int? = nil
  ) async throws -> T {
    guard pending == nil else {
      throw InterpretFailure.local("operation-in-progress", "Recover the previous request first.")
    }
    let value = Pending(
      path: path, body: try JSONEncoder().encode(body), key: UUID().uuidString, revision: revision,
      kind: kind)
    try savePending(value)
    let result: T = try await performPending(value, client: client)
    try check(token)
    if kind == "turn" { try finishLiveSubmission(value.body) }
    try savePending(nil)
    return result
  }
  private func finishLiveSubmission(_ body: Data) throws {
    guard let sent = try? JSONDecoder().decode(InterpretCreateTurn.self, from: body),
      sent.input?.kind == "live", let id = sent.input?.utteranceId
    else { return }
    liveFinals.removeAll { $0 == id }
    recoveryWaiting.removeAll { $0 == id }
    try persistLive()
  }
  private func ensureSession(_ client: InterpretClient, token: UUID) async throws
    -> InterpretSession
  {
    if let session { return session }
    let body = InterpretCreateSession(
      preferredLanguage: language,
      tracks: [.init(track: "a", sourceLanguage: language, targetLanguage: language)])
    let created: InterpretSession = try await write(
      "interpret/sessions", body: body, kind: "session", client: client, token: token)
    try accept(created)
    return created
  }
  func recover() {
    guard let value = pending else {
      refresh()
      return
    }
    run { [self] client, token in
      switch value.kind {
      case "session":
        let result: InterpretSession = try await performPending(value, client: client)
        try check(token)
        try accept(result)
        try savePending(nil)
      case "context":
        let result: InterpretContext = try await performPending(value, client: client)
        try check(token)
        try savePending(nil)
        if !contexts.contains(where: { $0.id == result.id }) { contexts.append(result) }
      case "invite":
        let result: InterpretInvitation = try await performPending(value, client: client)
        try check(token)
        invitation = result
        try savePending(nil)
      case "join":
        let result: InterpretSession = try await performPending(value, client: client)
        try check(token)
        UserDefaults.standard.set("b", forKey: preference("track.\(result.id)"))
        try accept(result)
        try savePending(nil)
        try await loadHistory(client, token: token)
      case "turn":
        let result: InterpretTurn = try await performPending(value, client: client)
        try check(token)
        try finishLiveSubmission(value.body)
        try savePending(nil)
        try await poll(result, client: client, token: token)
      default:
        throw InterpretFailure.local(
          "outcome-unknown", "The previous request needs support. No new request was sent.")
      }
    }
  }
  func attachText(_ value: String) {
    guard let data = value.data(using: .utf8), !value.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty, data.count <= 8000 else {
      failure = .local("media-too-large", "Select nonempty text under 8,000 bytes.")
      return
    }
    do {
      let file = try InterpretMedia.scratch().appendingPathComponent(UUID().uuidString + ".txt")
      try data.write(to: file, options: [.atomic, .completeFileProtection])
      attach(file)
    } catch { failure = .local("media-invalid", "The selected text could not be attached.") }
  }
  func attach(_ url: URL) {
    guard activeTrack == "a", ready("vision"), !busy, !pendingRecovery else {
      notice = "Vision is unavailable for this language, or a request needs recovery."
      return
    }
    run { [self] client, token in
      let retained = try InterpretMedia.retain(url)
      localSource = retained
      notice = "Preparing your source…"
      let prepared = try await InterpretMedia.prepare(
        retained,
        frameCap: min(24, capabilities?.limits["framesPerVideo"] ?? 24),
        imageLongEdge: min(2048, capabilities?.limits["imageLongEdgePx"] ?? 2048))
      defer {
        for frame in prepared.frames { try? FileManager.default.removeItem(at: frame.url) }
        if let audio = prepared.audio { try? FileManager.default.removeItem(at: audio) }
        if prepared.original != retained {
          try? FileManager.default.removeItem(at: prepared.original)
        }
      }
      try check(token)
      let session = try await ensureSession(client, token: token)
      guard contexts.count < min(4, capabilities?.limits["contextsPerTurn"] ?? 4) else {
        throw InterpretFailure.local(
          "media-too-large", "This conversation has reached its source limit.")
      }
      // Refresh the revision before attaching. Never auto-retry a conflict.
      let current: InterpretSession = try await client.call("interpret/sessions/\(session.id)")
      try check(token)
      try accept(current)
      let fileID = try await client.upload(
        prepared.original, mime: prepared.mime,
        maxBytes: prepared.mime == "application/pdf" ? 20_971_520 : prepared.mime == "text/plain" ? 8000 : prepared.durationMs == nil ? 10_485_760 : 104_857_600, purpose: .original)
      try check(token)
      var source = InterpretContextSource(
        kind: prepared.mime == "application/pdf" ? "document" : prepared.mime == "text/plain" ? "text" : prepared.durationMs == nil ? "image" : "video", fileId: fileID)
      if let duration = prepared.durationMs {
        guard prepared.frames.count <= (capabilities?.limits["framesPerVideo"] ?? 24),
          duration <= (capabilities?.limits["videoDurationMs"] ?? 120000)
        else {
          throw InterpretFailure.local(
            "media-too-large", "This video exceeds the service limits. Choose a shorter clip.")
        }
        source.durationMs = duration
        var frames: [InterpretFrame] = []
        for frame in prepared.frames {
          let id = try await client.upload(
            frame.url, mime: "image/jpeg", maxBytes: 10_485_760,
            purpose: .derivative(sessionID: session.id))
          try check(token)
          frames.append(.init(fileId: id, atMs: frame.atMs))
        }
        source.frames = frames
        if let audio = prepared.audio {
          let id = try await client.upload(
            audio, mime: "audio/wav", maxBytes: 8_388_608,
            purpose: .derivative(sessionID: session.id))
          try check(token)
          source.audio = .init(
            state: "present", fileId: id, startMs: prepared.audioStartMs ?? 0,
            durationMs: prepared.audioDurationMs ?? duration, language: language)
        } else {
          source.audio = .init(state: prepared.audioState)
        }
      }
      let added: InterpretContext = try await write(
        "interpret/sessions/\(session.id)/contexts", body: source,
        kind: "context", client: client, token: token, revision: current.revision)
      contexts.append(added)
      localSource = retained
      notice =
        added.coverage != "frames_and_audio" && added.coverage != "sampled_frames"
        ? "Source attached. Talk, Read or Explain."
        : "Sampled video frames attached. Audio: \(source.audio?.state ?? "unavailable"). Events between frames may be missed."
    }
  }
  func recordedTalk() {
    stopLive()
    if audio.recording {
      audio.finishCapture()
      return
    }
    guard canTalk else {
      notice =
        "Speech input is unavailable for \(language.label). Check service status or type your question."
      return
    }
    captureTask?.cancel()
    captureTask = Task { [weak self] in
      guard let self else { return }
      do {
        try await self.audio.capture(
          maxDurationMs: min(30000, self.capabilities?.limits["utteranceMs"] ?? 30000))
      } catch is CancellationError {} catch {
        self.failure =
          error as? InterpretFailure
          ?? .local("device-capability-required", error.localizedDescription)
      }
    }
  }
  private func submitRecording(_ url: URL, duration: Int, recovery: RetainedRecording? = nil) {
    let recording =
      recovery
      ?? RetainedRecording(url: url, duration: duration, language: language, sessionID: session?.id)
    guard recording.language == language,
      recording.sessionID == nil || recording.sessionID == session?.id
    else {
      failure = .local(
        "context-expired",
        "This recording belongs to a different conversation or language. Record a new phrase.")
      return
    }
    if let previous = lastRecording?.url, previous != url {
      try? FileManager.default.removeItem(at: previous)
    }
    lastRecording = recording
    run { [self] client, token in
      let current = try await ensureSession(client, token: token)
      try check(token)
      guard recording.sessionID == nil || recording.sessionID == current.id else {
        throw InterpretFailure.local(
          "context-expired", "This recording's conversation is no longer available.")
      }
      lastRecording = RetainedRecording(
        url: url, duration: duration, language: recording.language, sessionID: current.id)
      let id = try await client.upload(
        url, mime: "audio/wav", maxBytes: 4_194_304,
        purpose: .capture(sessionID: current.id))
      try check(token)
      try await send(
        "assist",
        input: .init(kind: "audio", fileId: id, language: recording.language, durationMs: duration),
        client: client, token: token)
      try? FileManager.default.removeItem(at: url)
      lastRecording = nil
    }
  }
  func retryRecording() {
    if let recording = lastRecording, pending == nil {
      submitRecording(recording.url, duration: recording.duration, recovery: recording)
    }
  }
  func submit(_ text: String = "", operation: String = "assist") {
    guard canAsk else { return }
    guard text.count <= min(8000, capabilities?.limits["textChars"] ?? 8000) else {
      notice = "Please ask a shorter question."
      return
    }
    let input = text.trimmingCharacters(in: .whitespacesAndNewlines)
    guard !input.isEmpty || !contexts.isEmpty else {
      notice = "Talk, type a question, or show a source first."
      return
    }
    run { [self] client, token in
      try await send(
        operation, input: input.isEmpty ? nil : .init(kind: "text", text: input), client: client,
        token: token)
    }
  }
  private func send(
    _ operation: String, input: InterpretInput?, client: InterpretClient, token: UUID
  ) async throws {
    guard ["assist", "read", "translate", "explain", "follow_up"].contains(operation) else {
      throw URLError(.badURL)
    }
    let session = try await ensureSession(client, token: token)
    // Poll every retained source before use; failed/processing sources never silently disappear.
    var refreshed: [InterpretContext] = []
    for context in contexts {
      let value: InterpretContext = try await client.call(
        "interpret/sessions/\(session.id)/contexts/\(context.id)")
      try check(token)
      refreshed.append(value)
    }
    contexts = refreshed
    guard contexts.allSatisfy({ $0.state == "ready" }) else {
      throw InterpretFailure.local(
        "media-not-ready",
        "The source is still processing or failed. Refresh before asking about it.")
    }
    guard contexts.count <= min(4, capabilities?.limits["contextsPerTurn"] ?? 4) else {
      throw InterpretFailure.local(
        "invalid-request", "Use a new conversation for more than four sources.")
    }
    let body = InterpretCreateTurn(
      operation: operation, track: activeTrack, targetLanguage: targetLanguage,
      contextIds: contexts.map(\.id), input: input,
      parentTurnId: turns.last(where: { $0.status == "completed" })?.id,
      speech: capabilities?.languages[targetLanguage.rawValue]?["tts"]?.ready == true
        ? "if_available" : "off")
    let turn: InterpretTurn = try await write(
      "interpret/sessions/\(session.id)/turns", body: body, kind: "turn", client: client,
      token: token)
    try await poll(turn, client: client, token: token)
  }
  private func update(_ turn: InterpretTurn) {
    if let index = turns.firstIndex(where: { $0.id == turn.id }) {
      turns[index] = turn
    } else {
      turns.append(turn)
    }
    activeTurn = turn
    if turns.count > 100 {
      turns = Array(turns.suffix(100))
      let retained = Set(turns.map(\.id))
      mutedTurns.formIntersection(retained)
      autoPlayedTurns.formIntersection(retained)
      finishedSpeech.formIntersection(retained)
      streamedTurns.formIntersection(retained)
      speechSequences = speechSequences.filter { retained.contains($0.key) }
    }
  }
  private func poll(_ initial: InterpretTurn, client: InterpretClient, token: UUID) async throws {
    guard UUID(uuidString: initial.id) != nil, UUID(uuidString: initial.sessionId) != nil else {
      throw URLError(.cannotParseResponse)
    }
    var turn = initial
    update(turn)
    for _ in 0..<180 {
      try check(token)
      if turn.terminal && turn.result?.speech.state != "pending" { break }
      try await Task.sleep(for: .seconds(1))
      turn = try await client.call("interpret/sessions/\(initial.sessionId)/turns/\(initial.id)")
      try check(token)
      update(turn)
    }
    if !turn.terminal || turn.result?.speech.state == "pending" {
      notice = "Still processing. Refresh to recover the existing answer; no new turn will be sent."
      return
    }
    if let error = turn.error { failure = error }
    if let result = turn.result {
      guard
        result.language
          == (session?.tracks.first(where: { $0.track == turn.track })?.targetLanguage ?? language)
      else {
        throw InterpretFailure.local(
          "language-unsupported", "The service returned a different language. Speech was stopped.")
      }
      notice = result.uncertainty == "needs_better_source" ? "Please show a clearer source." : nil
      if result.speech.state == "ready" {
        listen(turn, automatic: true)
      } else {
        notice =
          "Speech is \(result.speech.state) (\(result.speech.reason ?? "unavailable")). The written answer is retained."
      }
    }
  }
  func listen(_ turn: InterpretTurn, slow: Bool = false, automatic: Bool = false) {
    guard canPlay(turn), owner == accountID else { return }
    if automatic && (mutedTurns.contains(turn.id) || autoPlayedTurns.contains(turn.id)) { return }
    if automatic && (recipientTurnID != nil || audio.playing || outputTask != nil) {
      if queuedFinalPlayback.count < 2 && !queuedFinalPlayback.contains(where: { $0.id == turn.id })
      {
        queuedFinalPlayback.append(turn)
      }
      return
    }
    if automatic { autoPlayedTurns.insert(turn.id) }
    if !automatic {
      stopOutput()
      mutedTurns.remove(turn.id)
    }
    guard let client, let result = turn.result, result.language == language,
      result.speech.state == "ready"
    else { return }
    outputTask?.cancel()
    outputGeneration = UUID()
    let token = outputGeneration
    downloadingTurnID = turn.id
    outputTask = Task { [weak self] in
      guard let self else { return }
      do {
        let url: URL
        if let cached = self.cachedSpeech[turn.id] {
          url = cached
        } else {
          let (download, _) = try await client.audio(session: turn.sessionId, turn: turn.id)
          url = download
        }
        try Task.checkCancellation()
        guard token == self.outputGeneration, self.owner == self.accountID else {
          throw CancellationError()
        }
        if self.cachedSpeech.count >= 8, self.cachedSpeech[turn.id] == nil,
          let evicted = self.cachedSpeech.keys.first
        {
          if let old = self.cachedSpeech.removeValue(forKey: evicted) {
            try? FileManager.default.removeItem(at: old)
          }
        }
        self.cachedSpeech[turn.id] = url
        self.playingTurnID = turn.id
        try self.audio.play(url, slow: slow)
        self.outputTask = nil
        self.downloadingTurnID = nil
      } catch is CancellationError {} catch {
        if token == self.outputGeneration {
          self.outputTask = nil
          self.downloadingTurnID = nil
          self.notice = "Speech could not play. Tap Listen to try the saved audio again."
        }
      }
    }
  }
  func stopOutput() {
    for (id, stream) in streams {
      mutedTurns.insert(id)
      stream.stop()
    }
    streams = [:]
    for id in recipientQueue { mutedTurns.insert(id) }
    for turn in queuedFinalPlayback { mutedTurns.insert(turn.id) }
    queuedFinalPlayback = []
    downloadingTurnID = nil
    recipientTurnID = nil
    recipientQueue = []
    queuedSpeech = [:]
    queuedMime = [:]
    queuedSpeechBytes = 0
    for task in fallbackTasks.values { task.cancel() }
    fallbackTasks = [:]
    if let id = playingTurnID { mutedTurns.insert(id) }
    if let turn = activeTurn { mutedTurns.insert(turn.id) }
    outputGeneration = UUID()
    outputTask?.cancel()
    outputTask = nil
    audio.stopPlayback()
    guard session?.mode != "two_person", let turn = activeTurn, turn.track == activeTrack,
      let client,
      !turn.terminal || turn.result?.speech.state == "pending"
    else { return }
    // A targeted interrupt, independent of capture. No new generation request.
    if let live { Task { await live.interrupt(turn: turn) } }
    Task {
      struct Interrupt: Encodable { let epoch: Int }
      do {
        let _: InterpretTurn = try await client.post(
          "interpret/sessions/\(turn.sessionId)/turns/\(turn.id)/interrupt",
          Interrupt(epoch: turn.epoch), key: UUID().uuidString)
      } catch {
        // Local output remains muted. Refresh recovers server state.
      }
    }
  }
  var canRetryRecording: Bool { lastRecording != nil && !busy && !pendingRecovery }
  func viewSource(_ context: InterpretContext) {
    guard let session else { return }
    run { [self] client, token in
      let url = try await client.content(session: session.id, context: context)
      try check(token)
      localSource = url
    }
  }
  func cancelInput() {
    captureTask?.cancel()
    audio.cancelCapture()
    task?.cancel()
    generation = UUID()
    busy = false
  }
  /// Route change, call or Siri: stop audio but keep the conversation, and wait for Resume.
  private func pauseForAudio(_ reason: InterpretPauseReason) {
    if pause != nil { return }
    let active = live != nil || audio.recording || audio.playing || !streams.isEmpty
    guard active else { return }
    resumeListening = live?.listening == true || audio.recording
    suspend(keepRemote: true)
    pause = reason
    refreshRemote()
  }
  func resume() {
    guard pause != nil else { return }
    pause = nil
    notice = nil
    refreshRemote()
    if resumeListening {
      resumeListening = false
      talk()
    }
  }
  private func refreshRemote() {
    audio.beginRemote(
      pair: "\(InterpretLanguage.en.label) / \(language.label)", paused: pause != nil)
  }
  func suspend(keepRemote: Bool = false) {
    if !keepRemote {
      pause = nil
      resumeListening = false
      audio.endRemote()
    }
    liveGeneration = UUID()
    liveConnectTask?.cancel()
    liveSubmitTask?.cancel()
    liveSubmitTask = nil
    live?.stop()
    live = nil
    liveFinals = []
    cancelInput()
    stopOutput()
    audio.stop(keepSession: keepRemote)
  }
  func shouldPlayTrack(_ track: String) -> Bool {
    track
      == InterpretPlaybackPolicy.recipientTrack(
        mode: session?.mode ?? "single", localTrack: activeTrack)
  }
  func canPlay(_ turn: InterpretTurn) -> Bool {
    shouldPlayTrack(turn.track) && turn.result?.language == language
  }
  func loadEarlier() {
    guard let cursor = historyCursor, cursor.utf8.count <= 1024, let session else { return }
    var parts = URLComponents()
    parts.queryItems = [
      URLQueryItem(name: "cursor", value: cursor), URLQueryItem(name: "limit", value: "5"),
    ]
    run { [self] client, token in
      let page: InterpretPage<InterpretTurn> = try await client.call(
        "interpret/sessions/\(session.id)/turns?\(parts.percentEncodedQuery ?? "")")
      try check(token)
      let existing = Set(turns.map(\.id))
      turns = Array(
        (page.items.reversed().filter { !existing.contains($0.id) } + turns).suffix(100))
      historyCursor = turns.count >= 100 ? nil : page.nextCursor
    }
  }
  func openJoin(_ invitation: InterpretInvitation) {
    pendingJoin = invitation
    open()
  }
  var targetLanguage: InterpretLanguage {
    session?.tracks.first(where: { $0.track == activeTrack })?.targetLanguage ?? language
  }
  var hasLiveConnection: Bool { live != nil }
  func attachSharedSource() {
    if let url = sharedSource {
      sharedSource = nil
      attach(url)
    }
  }
  func talk() {
    if live?.listening == true {
      stopLive()
      return
    }
    guard canTalk else {
      notice = "Speech input is unavailable. Check service status."
      return
    }
    pause = nil
    refreshRemote()
    liveConnectTask?.cancel()
    liveConnectTask = Task { [weak self] in
      guard let self, let client = self.client else { return }
      let token = self.generation
      do {
        let session = try await self.ensureSession(client, token: token)
        try self.check(token)
        if let live = self.live {
          try await live.connect()
          return
        }
        if let url = try? self.liveJournalURL(), let data = try? Data(contentsOf: url),
          let checkpoint = try? JSONDecoder().decode(LiveCheckpoint.self, from: data),
          checkpoint.sessionID == session.id, checkpoint.track == self.activeTrack
        {
          self.recoverySeq = checkpoint.afterSeq
          self.recoveryWaiting = checkpoint.waiting.filter(InterpretWire.uuid)
          self.liveFinals = checkpoint.finals.filter(InterpretWire.uuid)
        } else {
          self.recoverySeq = 0
          self.recoveryWaiting = []
          self.liveFinals = []
        }
        let live = InterpretLiveTrack(
          client: client, session: session, track: self.activeTrack,
          supportsPartials: self.ready("liveStt"),
          maxUtteranceMs: self.capabilities?.limits["utteranceMs"] ?? 30000,
          afterSeq: self.recoverySeq, waiting: self.recoveryWaiting)
        self.live = live
        self.liveObservation = live.objectWillChange.sink { [weak self] _ in
          Task { @MainActor [weak self] in self?.objectWillChange.send() }
        }
        self.liveGeneration = UUID()
        let liveToken = self.liveGeneration
        live.onEvent = { [weak self] event in await self?.receiveLive(event, token: liveToken) }
        live.onFinal = { [weak self] id in self?.enqueueLive(id, token: liveToken) }
        live.onCheckpoint = { [weak self] seq, waiting in
          guard let self, liveToken == self.liveGeneration else { return }
          self.recoverySeq = seq
          self.recoveryWaiting = waiting
          do { try self.persistLive() } catch {
            self.stopLive()
            self.failure = .local(
              "storage-unavailable", "Voice recovery could not be saved. Capture stopped.")
          }
        }
        live.onFailure = { [weak self] error in
          guard let self, liveToken == self.liveGeneration else { return }
          if (error as? InterpretFailure)?.code == "replay-expired" { self.replayExpired = true }
          self.failure =
            error as? InterpretFailure
            ?? .local("connection-unavailable", error.localizedDescription)
          if let error = error as? InterpretFailure,
            ["forbidden", "not-found", "context-expired"].contains(error.code)
          {
            self.suspend()
            self.clearMedia()
            self.contexts = []
            self.turns = []
          }
          self.notice =
            "Live voice paused. Reconnect to recover the existing work. Recorded fallback is in Details."
        }
        try await live.connect()
        if let first = self.liveFinals.first { self.enqueueLive(first, token: liveToken) }
      } catch is CancellationError {} catch {
        guard token == self.generation, self.owner == client.owner else { return }
        self.failure =
          error as? InterpretFailure ?? .local("connection-unavailable", error.localizedDescription)
      }
    }
  }
  func takeOverLiveTrack() {
    guard let live else { return }
    let scope = accountScope
    liveConnectTask?.cancel()
    liveConnectTask = Task { [weak self] in
      do { try await live.connect(takeOver: true) } catch {
        guard let self, self.accountScope == scope else { return }
        self.failure =
          error as? InterpretFailure ?? .local("connection-unavailable", error.localizedDescription)
      }
    }
  }
  func stopLive() {
    live?.stopCapture()
    if let live {
      Task { [weak self] in
        do { try await live.finishUtterance() } catch {
          self?.notice = "The last phrase needs recovery. No audio was replayed."
        }
      }
    }
  }
  private func enqueueLive(_ id: String, token: UUID) {
    guard token == liveGeneration, owner == accountID, UUID(uuidString: id) != nil else { return }
    guard liveFinals.contains(id) || liveFinals.count < 2 else {
      stopLive()
      return
    }
    if !liveFinals.contains(id) { liveFinals.append(id) }
    do { try persistLive() } catch {
      stopLive()
      failure = .local("storage-unavailable", "Voice recovery could not be saved.")
      return
    }
    guard liveSubmitTask == nil else { return }
    liveSubmitTask = Task { [weak self] in
      guard let self else { return }
      defer { if token == self.liveGeneration { self.liveSubmitTask = nil } }
      do {
        while !self.liveFinals.isEmpty, token == self.liveGeneration {
          guard let client = self.client, let session = self.session else { return }
          let id = self.liveFinals[0]
          guard self.pending == nil else {
            self.stopLive()
            self.pendingRecovery = true
            return
          }
          let body = InterpretCreateTurn(
            operation: "assist", track: self.activeTrack, targetLanguage: self.targetLanguage,
            contextIds: self.contexts.filter { $0.state == "ready" }.map(\.id),
            input: .init(kind: "live", utteranceId: id),
            parentTurnId: self.turns.last(where: {
              $0.status == "completed" && $0.track == self.activeTrack
            })?.id,
            speech: self.capabilities?.languages[self.targetLanguage.rawValue]?["tts"]?.ready
              == true ? "if_available" : "off")
          guard body.contextIds.count == self.contexts.count, body.contextIds.count <= 4 else {
            throw InterpretFailure.local(
              "media-not-ready", "Wait for the source to finish processing.")
          }
          let turn: InterpretTurn = try await self.write(
            "interpret/sessions/\(session.id)/turns", body: body,
            kind: "turn", client: client, token: self.generation)
          guard token == self.liveGeneration else { return }
          self.update(turn)
          if self.liveFinals.first == id { self.liveFinals.removeFirst() }
          try self.persistLive()
        }
      } catch is CancellationError {} catch {
        guard token == self.liveGeneration else { return }
        self.stopLive()
        self.failure =
          error as? InterpretFailure
          ?? .local("outcome-unknown", "Recover the previous request before continuing.")
      }
    }
  }
  private func receiveLive(_ event: InterpretEvent, token: UUID) async {
    guard token == liveGeneration, owner == accountID, event.sessionId == session?.id else {
      return
    }
    switch event.body.type {
    case "session.updated":
      if let value = event.body.session {
        if let expiry = Self.date(value.expiresAt), expiry <= Date() {
          suspend()
          clearMedia()
          return
        }
        if ["human", "ending"].contains(value.assistance?.state ?? "") { suspend() }
        session = value
      }
    case "context.updated":
      if let context = event.body.context,
        let index = contexts.firstIndex(where: { $0.id == context.id })
      {
        contexts[index] = context
      }
    case "usage.updated":
      if event.body.usage?.allowed == false {
        stopLive()
        notice = "The account's voice allowance is unavailable. Check Details."
      }
    case "turn.updated":
      guard let turn = event.body.turn, UUID(uuidString: turn.id) != nil else { return }
      guard turn.epoch == session?.tracks.first(where: { $0.track == turn.track })?.epoch,
        event.epoch == nil || event.epoch == turn.epoch
      else { return }
      update(turn)
      if turn.status == "interrupted" {
        mutedTurns.insert(turn.id)
        streams.removeValue(forKey: turn.id)?.stop()
        if recipientTurnID == turn.id { await advanceRecipient(token: token) }
      }
      if turn.terminal, turn.result?.speech.state == "ready" {
        finishedSpeech.insert(turn.id)
        streams[turn.id]?.finish()
      }
      if let result = turn.result, turn.terminal, result.speech.state == "ready", canPlay(turn),
        !streamedTurns.contains(turn.id), !mutedTurns.contains(turn.id),
        fallbackTasks[turn.id] == nil
      {
        fallbackTasks[turn.id] = Task { [weak self] in
          try? await Task.sleep(for: .milliseconds(500))
          guard let self, !Task.isCancelled, token == self.liveGeneration else { return }
          self.fallbackTasks[turn.id] = nil
          if !self.streamedTurns.contains(turn.id) { self.listen(turn, automatic: true) }
        }
      }
    case "speech.chunk":
      guard let id = event.body.turnId, UUID(uuidString: id) != nil, !mutedTurns.contains(id),
        let speaker = event.track ?? turns.first(where: { $0.id == id })?.track,
        shouldPlayTrack(speaker),
        event.epoch == nil
          || event.epoch == session?.tracks.first(where: { $0.track == speaker })?.epoch,
        let number = event.body.chunkSeq, number >= 0,
        let mime = event.body.mime, ["audio/mpeg", "audio/wav"].contains(mime),
        let encoded = event.body.audio, encoded.utf8.count <= 87384,
        let data = Data(base64Encoded: encoded), data.count <= 65536
      else { return }
      let expected = (speechSequences[id] ?? -1) + 1
      if number < expected { return }
      guard number == expected else {
        streams.removeValue(forKey: id)?.stop()
        mutedTurns.insert(id)
        if recipientTurnID == id { await advanceRecipient(token: token) }
        notice = "Speech was interrupted. Listen to the saved answer to recover."
        return
      }
      speechSequences[id] = number
      fallbackTasks.removeValue(forKey: id)?.cancel()
      if downloadingTurnID == id {
        outputTask?.cancel()
        outputTask = nil
        downloadingTurnID = nil
      }
      if playingTurnID == id { audio.stopPlayback() }
      streamedTurns.insert(id)
      if streamedTurns.count > 100 { streamedTurns = Set(turns.suffix(50).map(\.id)) }
      do {
        if recipientTurnID == nil && !audio.playing && outputTask == nil {
          recipientTurnID = id
          streams[id] = makeStream(id, mime: mime, token: token)
        }
        if recipientTurnID == id {
          try await streams[id]?.append(data)
        } else {
          guard recipientQueue.contains(id) || recipientQueue.count < 2,
            queuedSpeechBytes + data.count <= 2 * 1_048_576
          else {
            throw InterpretFailure.local(
              "media-too-large", "The playback queue is full. Listen to saved answers to recover.")
          }
          if !recipientQueue.contains(id) {
            recipientQueue.append(id)
            queuedMime[id] = mime
          }
          queuedSpeech[id, default: []].append(data)
          queuedSpeechBytes += data.count
        }
      } catch {
        guard token == liveGeneration else { return }
        streams.removeValue(forKey: id)?.stop()
        mutedTurns.insert(id)
        if recipientTurnID == id { await advanceRecipient(token: token) }
        notice = "Streaming speech paused. Listen to the saved answer to recover."
      }
    default: break
    }
  }
  private func makeStream(_ id: String, mime: String, token: UUID) -> InterpretSpeechStream {
    InterpretSpeechStream(mime: mime) { [weak self] in
      Task { @MainActor [weak self] in
        guard let self, token == self.liveGeneration, self.recipientTurnID == id else { return }
        await self.advanceRecipient(token: token)
      }
    }
  }
  private func advanceRecipient(token: UUID) async {
    guard token == liveGeneration else { return }
    if let id = recipientTurnID { streams.removeValue(forKey: id)?.stop() }
    recipientTurnID = nil
    guard !audio.playing && outputTask == nil else { return }
    while !recipientQueue.isEmpty {
      let next = recipientQueue.removeFirst()
      let chunks = queuedSpeech.removeValue(forKey: next) ?? []
      let mime = queuedMime.removeValue(forKey: next) ?? "audio/mpeg"
      queuedSpeechBytes = max(0, queuedSpeechBytes - chunks.reduce(0) { $0 + $1.count })
      if mutedTurns.contains(next) { continue }
      recipientTurnID = next
      streams[next] = makeStream(next, mime: mime, token: token)
      do {
        for chunk in chunks {
          guard token == liveGeneration, recipientTurnID == next else { return }
          try await streams[next]?.append(chunk)
        }
        if finishedSpeech.contains(next) { streams[next]?.finish() }
        return
      } catch {
        streams.removeValue(forKey: next)?.stop()
        mutedTurns.insert(next)
        recipientTurnID = nil
      }
    }
    if !queuedFinalPlayback.isEmpty {
      let next = queuedFinalPlayback.removeFirst()
      listen(next, automatic: true)
    }
  }
  func saveSetup(_ first: InterpretLanguage, _ second: InterpretLanguage, device: InterpretDeviceProfile?) {
    let now = ISO8601DateFormatter().string(from: Date())
    run { [self] client, token in
      _ = try await client.putProfile(InterpretProfile(languages: [first, second],
        consentVersion: "interpret-consent-2026-12", consentAt: now, onboardedAt: now, deviceProfile: device))
      try check(token)
      language = first
      UserDefaults.standard.set(first.rawValue, forKey: preference("language"))
      showingSetup = false
    }
  }
  func manageGuest(revoke: String? = nil) {
    guard let session, session.mode == "two_person", session.agencyId != nil, activeTrack == "a" else { return }
    run { [self] client, token in
      if let revoke {
        try await client.revokeGuest(session: session.id, guest: revoke)
        try check(token)
        guestLink = nil
      } else {
        let invite = try await client.createGuestInvite(session: session.id)
        try check(token)
        guestLink = invite
      }
    }
  }
  func createInvitation(otherLanguage: InterpretLanguage) {
    guard capabilities?.twoPerson.ready == true else {
      notice = "Two-person interpretation is not currently ready for this account."
      return
    }
    suspend()
    run { [self] client, token in
      let body = InterpretCreateSession(
        mode: "two_person", preferredLanguage: language,
        tracks: [
          .init(track: "a", sourceLanguage: language, targetLanguage: otherLanguage),
          .init(track: "b", sourceLanguage: otherLanguage, targetLanguage: language),
        ])
      let created: InterpretSession = try await write(
        "interpret/sessions", body: body, kind: "session", client: client, token: token)
      try accept(created)
      contexts = []
      turns = []
      localSource = nil
      struct Invite: Encodable { let track = "b" }
      invitation = try await write(
        "interpret/sessions/\(created.id)/invites", body: Invite(), kind: "invite", client: client,
        token: token)
    }
  }
  func join(_ invitation: InterpretInvitation) {
    bindAccount()
    run { [self] client, token in
      let joined: InterpretSession = try await write(
        "interpret/join",
        body: InterpretJoin(inviteId: invitation.inviteId, secret: invitation.secret),
        kind: "join", client: client, token: token)
      UserDefaults.standard.set("b", forKey: preference("track.\(joined.id)"))
      try accept(joined)
      contexts = []
      turns = []
      try await loadHistory(client, token: token)
      presented = true
    }
  }
  func deleteOrLeave() {
    suspend()
    run { [self] client, token in
      guard let session else { return }
      if activeTrack == "a" {
        try await client.delete("interpret/sessions/\(session.id)")
      } else if let person = session.tracks.first(where: { $0.track == activeTrack })?
        .participantId, InterpretWire.uuid(person)
      {
        try await client.delete("interpret/sessions/\(session.id)/participants/\(person)")
      } else {
        throw InterpretFailure.local("forbidden", "This participant is not available.")
      }
      try check(token)
      clearMedia()
      self.session = nil
      contexts = []
      turns = []
      UserDefaults.standard.removeObject(forKey: preference("session"))
    }
  }
  func close() {
    suspend()
    presented = false
  }
  func importShared() {
    bindAccount()
    do {
      if let url = try InterpretShareInbox.consume(owner: owner) {
        sharedSource = try InterpretMedia.retain(url)
        localSource = sharedSource
        try? FileManager.default.removeItem(at: url)
        open()
      }
    } catch { notice = error.localizedDescription }
  }
}
