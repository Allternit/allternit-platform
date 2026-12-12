import Foundation

/// A single participant/track's socket, utterance queue, ACK window and epoch.
/// Each device owns only its own microphone; a second participant uses their
/// own signed-in device. No speaker inference masquerades as a second input.
@MainActor
final class InterpretLiveTrack: ObservableObject {
  @Published private(set) var listening = false
  @Published private(set) var state = "idle"
  @Published private(set) var partial = ""
  var onEvent: ((InterpretEvent) async -> Void)?
  var onFinal: ((String) -> Void)?
  var onFailure: ((Error) -> Void)?
  var onCheckpoint: ((Int, [String]) -> Void)?
  private let client: InterpretClient
  private let sessionID: String
  let track: String
  private let supportsPartials: Bool
  private var socket: URLSessionWebSocketTask?
  private var capture: InterpretLiveCapture?
  private var receiver: Task<Void, Never>?
  private var sender: Task<Void, Never>?
  private var heartbeat: Task<Void, Never>?
  private var deadline: Task<Void, Never>?
  private var epoch = 0
  private var cursor: InterpretReplayCursor
  private var generation = UUID()
  private var authenticated = false
  private var desiredListening = false
  private var utterance: String?
  private var sequence = 0
  private var sentFrames = 0
  private var silenceMs = 0
  private var preroll: [Data] = []
  private var unacknowledged: [String: Int] = [:]
  private var waitingFinal = Set<String>()
  private var finishedUtterances = Set<String>()
  private var lastReceipt = ProcessInfo.processInfo.systemUptime
  private let maxUtteranceMs: Int
  init(
    client: InterpretClient, session: InterpretSession, track: String, supportsPartials: Bool,
    maxUtteranceMs: Int, afterSeq: Int, waiting: [String]
  ) {
    self.client = client
    sessionID = session.id
    self.track = track
    self.supportsPartials = supportsPartials
    self.maxUtteranceMs = min(30000, max(100, maxUtteranceMs))
    cursor = InterpretReplayCursor(afterSeq: afterSeq)
    waitingFinal = Set(waiting.prefix(2))
  }
  /// Fresh ticket for every connection. Reconnect requests never replay audio.
  func connect(takeOver: Bool = false) async throws {
    stop()
    cursor.beginConnection()
    generation = UUID()
    let token = generation
    desiredListening = true
    state = "connecting"
    let connection: InterpretConnection = try await client.post(
      "interpret/sessions/\(sessionID)/connections",
      InterpretConnectionRequest(track: track, afterSeq: cursor.afterSeq, takeOver: takeOver),
      key: UUID().uuidString)
    try Task.checkCancellation()
    guard token == generation else { throw CancellationError() }
    epoch = connection.epoch
    let socket = try client.socket(connection, session: sessionID)
    self.socket = socket
    socket.resume()
    try await send(["type": "authenticate", "ticket": connection.ticket])
    receiver = Task { [weak self] in await self?.receive(token: token) }
    deadline = Task { [weak self] in
      try? await Task.sleep(for: .seconds(10))
      guard let self, token == self.generation, !self.authenticated else { return }
      self.fail(
        InterpretFailure.local(
          "connection-unavailable",
          "Live connection timed out. Reconnect to recover the conversation."))
    }
    heartbeat = Task { [weak self] in
      while !Task.isCancelled {
        try? await Task.sleep(for: .seconds(10))
        guard let self, token == self.generation else { return }
        do {
          if ProcessInfo.processInfo.systemUptime - self.lastReceipt > 30 {
            throw InterpretFailure.local(
              "connection-unavailable",
              "The live connection stopped responding. Reconnect to recover it.")
          }
          try await self.send(["type": "ping"])
        } catch {
          self.fail(error)
          return
        }
      }
    }
  }
  private func receive(token: UUID) async {
    do {
      while !Task.isCancelled, let socket, token == generation {
        let message = try await socket.receive()
        try await client.checkOwner()
        guard token == generation else { return }
        let data: Data
        switch message {
        case .string(let text): data = Data(text.utf8)
        case .data(let bytes): data = bytes
        @unknown default: throw URLError(.cannotParseResponse)
        }
        guard data.count <= 131072 else { throw URLError(.dataLengthExceedsMaximum) }
        let event = try JSONDecoder().decode(InterpretEvent.self, from: data)
        try InterpretWire.validate(event)
        guard event.version == 1, event.sessionId == sessionID, event.seq >= 0 else {
          throw URLError(.cannotParseResponse)
        }
        lastReceipt = ProcessInfo.processInfo.systemUptime
        if let eventTrack = event.track, eventTrack == track, let eventEpoch = event.epoch,
          eventEpoch != epoch, !event.durable
        {
          // Old audio/partials cannot resume output. Durable finalized input can
          // still recover a known pre-disconnect utterance without replaying PCM.
          continue
        }
        // The first confirmation may have a new high seq above older durable
        // replay. It installs session/epoch without acknowledging unseen history.
        if cursor.accept(type: event.body.type, seq: event.seq) == .ignored { continue }
        switch event.body.type {
        case "session.updated":
          guard let value = event.body.session, value.state == "open",
            let own = value.tracks.first(where: { $0.track == track }), own.epoch == epoch
          else {
            throw InterpretFailure.local("forbidden", "This live track is no longer available.")
          }
          if !authenticated {
            authenticated = true
            deadline?.cancel()
            state = "ready"
            if waitingFinal.isEmpty {
              try await beginCapture(token: token)
            } else {
              state = "recovery_required"
            }
          }
        case "audio.ack":
          if let number = event.body.chunkSeq {
            unacknowledged.removeValue(forKey: "\(event.body.utteranceId ?? ""):\(number)")
          }
        case "transcript.partial":
          if supportsPartials && (event.track == nil || event.track == track) {
            partial = String((event.body.text ?? "").prefix(8000))
          }
        case "transcript.final":
          if let id = event.body.utteranceId, waitingFinal.remove(id) != nil,
            !finishedUtterances.contains(id)
          {
            finishedUtterances.insert(id)
            if finishedUtterances.count > 100 { finishedUtterances = [id] }
            partial = ""
            onFinal?(id)
            if desiredListening, capture == nil, waitingFinal.isEmpty {
              try await beginCapture(token: token)
            }
          }
        case "error":
          if let failure = event.body.error { throw failure }
        default: break
        }
        await onEvent?(event)
        if event.durable { onCheckpoint?(cursor.afterSeq, Array(waitingFinal)) }
      }
    } catch is CancellationError {} catch { if token == generation { fail(error) } }
  }
  private func beginCapture(token: UUID) async throws {
    let (stream, continuation) = AsyncStream.makeStream(
      of: Data.self, bufferingPolicy: .bufferingNewest(20))
    let overflow = InterpretCaptureOverflow { [weak self] in
      Task { @MainActor [weak self] in
        self?.fail(
          InterpretFailure.local(
            "audio-sequence-gap",
            "The connection cannot keep up. Capture stopped; reconnect before continuing."))
      }
    }
    let capture = InterpretLiveCapture()
    self.capture = capture
    try await capture.start { data in
      if case .dropped = continuation.yield(data) { overflow.stopOnce() }
    }
    guard token == generation else {
      capture.stop()
      continuation.finish()
      return
    }
    listening = true
    state = "listening"
    sender = Task { [weak self] in
      defer { continuation.finish() }
      do {
        for await pcm in stream {
          guard let self, token == self.generation else { return }
          try await self.consumePCM(pcm)
        }
      } catch is CancellationError {} catch { self?.fail(error) }
    }
  }
  private func consumePCM(_ data: Data) async throws {
    guard listening, authenticated, data.count == 3200 else { return }
    let samples = VoicePCM.decode(data)
    let rms = sqrt(samples.reduce(0.0) { $0 + Double($1 * $1) } / Double(max(1, samples.count)))
    let voiced = rms > 0.012
    if utterance == nil {
      preroll.append(data)
      if preroll.count > 3 { preroll.removeFirst() }
      guard voiced else { return }
      guard waitingFinal.count < 2 else {
        throw InterpretFailure.local(
          "operation-in-progress",
          "Two phrases are still being processed. Capture paused; recover before continuing.")
      }
      let id = UUID().uuidString
      utterance = id
      onCheckpoint?(cursor.afterSeq, Array(waitingFinal.union([id])))
      sequence = 0
      sentFrames = 0
      silenceMs = 0
      try await send(["type": "audio.start", "utteranceId": id, "epoch": epoch])
      let buffered = preroll.suffix(min(3, max(1, maxUtteranceMs / 100)))
      preroll = []
      for bytes in buffered { try await append(bytes, id: id) }
      if sentFrames * 100 >= maxUtteranceMs { try await finishUtterance() }
      return
    }
    guard let id = utterance else { return }
    try await append(data, id: id)
    silenceMs = voiced ? 0 : silenceMs + 100
    if silenceMs >= 700 || sentFrames * 100 >= maxUtteranceMs { try await finishUtterance() }
  }
  private func append(_ pcm: Data, id: String) async throws {
    guard unacknowledged.count < 20 else {
      throw InterpretFailure.local(
        "audio-sequence-gap",
        "Audio acknowledgements are delayed. Capture stopped without replaying your phrase.")
    }
    let seq = sequence
    sequence += 1
    sentFrames += 1
    unacknowledged["\(id):\(seq)"] = pcm.count
    try await send([
      "type": "audio.append", "utteranceId": id, "epoch": epoch, "chunkSeq": seq,
      "captureAtMs": Int(ProcessInfo.processInfo.systemUptime * 1000),
      "pcm16": pcm.base64EncodedString(),
    ])
  }
  func finishUtterance() async throws {
    guard let id = utterance else { return }
    waitingFinal.insert(id)
    onCheckpoint?(cursor.afterSeq, Array(waitingFinal))
    utterance = nil
    silenceMs = 0
    preroll = []
    try await send([
      "type": "audio.finish", "utteranceId": id, "epoch": epoch, "lastChunkSeq": sequence - 1,
    ])
  }
  func interrupt(turn: InterpretTurn) async {
    do { try await send(["type": "interrupt", "turnId": turn.id, "epoch": epoch]) } catch {
      onFailure?(error)
    }
  }
  private func send(_ value: [String: Any]) async throws {
    guard let socket else { throw URLError(.networkConnectionLost) }
    let data = try JSONSerialization.data(withJSONObject: value)
    guard data.count <= 131072, let string = String(data: data, encoding: .utf8) else {
      throw InterpretFailure.local(
        "invalid-request", "Voice data exceeds the stream encoding limit.")
    }
    try await socket.send(.string(string))
  }
  func stopCapture() {
    desiredListening = false
    listening = false
    capture?.stop()
    capture = nil
    sender?.cancel()
    sender = nil
  }
  func stop() {
    generation = UUID()
    stopCapture()
    receiver?.cancel()
    receiver = nil
    heartbeat?.cancel()
    heartbeat = nil
    deadline?.cancel()
    deadline = nil
    socket?.cancel(with: .normalClosure, reason: nil)
    socket = nil
    if let utterance { waitingFinal.insert(utterance) }
    authenticated = false
    utterance = nil
    preroll = []
    unacknowledged = [:]
    if !waitingFinal.isEmpty { state = "recovery_required" } else { state = "idle" }
  }
  private func fail(_ error: Error) {
    stop()
    state = "recovery_required"
    onFailure?(error)
  }
}
private final class InterpretCaptureOverflow: @unchecked Sendable {
  private let lock = NSLock()
  private var stopped = false
  private let action: @Sendable () -> Void
  init(_ action: @escaping @Sendable () -> Void) { self.action = action }
  func stopOnce() {
    let shouldStop = lock.withLock {
      if stopped { return false }
      stopped = true
      return true
    }
    if shouldStop { action() }
  }
}
