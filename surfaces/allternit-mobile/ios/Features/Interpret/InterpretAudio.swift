@preconcurrency import AVFoundation
import Foundation
import MediaPlayer

/// Recorded-utterance transport, explicitly not a verified duplex connection.
/// Capture and finalized MP3/WAV playback have independent lifetimes.
@MainActor
final class InterpretAudio: NSObject, ObservableObject, AVAudioRecorderDelegate,
  AVAudioPlayerDelegate
{
  @Published private(set) var recording = false
  @Published private(set) var playing = false
  var finished: ((URL, Int) -> Void)?
  @Published private(set) var routeLabel = ""
  var interrupted: (() -> Void)?
  var pauseRequested: ((InterpretPauseReason) -> Void)?
  var remoteToggle: (() -> Void)?
  var remotePlay: (() -> Void)?
  var remotePause: (() -> Void)?
  private var remoteTargets: [(MPRemoteCommand, Any)] = []
  var playbackFinished: (() -> Void)?
  private var recorder: AVAudioRecorder?
  private var player: AVAudioPlayer?
  private var recordingURL: URL?
  private let observations = InterpretAudioObservations()
  override init() {
    super.init()
    refreshRoute()
    observations.tokens.append(
      NotificationCenter.default.addObserver(
        forName: AVAudioSession.interruptionNotification, object: nil, queue: .main
      ) { [weak self] note in
        // Began: pause. Ended (even with shouldResume): stay paused until the user acts.
        let raw = note.userInfo?[AVAudioSessionInterruptionTypeKey] as? UInt
        guard raw == AVAudioSession.InterruptionType.began.rawValue else { return }
        Task { @MainActor [weak self] in self?.pauseRequested?(.interruption) }
      })
    observations.tokens.append(
      NotificationCenter.default.addObserver(
        forName: AVAudioSession.routeChangeNotification, object: nil, queue: .main
      ) { [weak self] note in
        let raw = note.userInfo?[AVAudioSessionRouteChangeReasonKey] as? UInt ?? 0
        let reason = AVAudioSession.RouteChangeReason(rawValue: raw)
        Task { @MainActor [weak self] in
          self?.refreshRoute()
          // Headset removed pauses; a new device only updates the label. Never auto-resume.
          if reason == .oldDeviceUnavailable { self?.pauseRequested?(.headsetDisconnected) }
        }
      })
    observations.tokens.append(
      NotificationCenter.default.addObserver(
        forName: AVAudioSession.mediaServicesWereResetNotification, object: nil, queue: .main
      ) { [weak self] _ in
        // Engines and sessions are rebuilt on the next Resume; stay paused.
        Task { @MainActor [weak self] in
          self?.refreshRoute()
          self?.pauseRequested?(.mediaReset)
        }
      })
  }
  func refreshRoute() {
    let out = AVAudioSession.sharedInstance().currentRoute.outputs.first
    routeLabel = out?.portName ?? ""
  }
  // MARK: Lock screen / headset buttons
  func beginRemote(pair: String, paused: Bool) {
    let center = MPRemoteCommandCenter.shared()
    if remoteTargets.isEmpty {
      let wire: [(MPRemoteCommand, () -> Void)] = [
        (center.togglePlayPauseCommand, { [weak self] in self?.remoteToggle?() }),
        (center.playCommand, { [weak self] in self?.remotePlay?() }),
        (center.pauseCommand, { [weak self] in self?.remotePause?() }),
      ]
      for (command, action) in wire {
        command.isEnabled = true
        let token = command.addTarget { _ in
          Task { @MainActor in action() }
          return .success
        }
        remoteTargets.append((command, token))
      }
    }
    MPNowPlayingInfoCenter.default().nowPlayingInfo = [
      MPMediaItemPropertyTitle: "Translation",
      MPMediaItemPropertyArtist: pair,
      MPNowPlayingInfoPropertyPlaybackRate: paused ? 0.0 : 1.0,
    ]
  }
  func endRemote() {
    for (command, token) in remoteTargets { command.removeTarget(token) }
    remoteTargets = []
    MPNowPlayingInfoCenter.default().nowPlayingInfo = nil
  }
  private func activate() throws {
    let session = AVAudioSession.sharedInstance()
    try session.setCategory(
      .playAndRecord, mode: .voiceChat, options: [.defaultToSpeaker, .allowBluetooth])
    try session.setActive(true)
    guard !(session.availableInputs ?? []).isEmpty else { throw VoiceAudioError.noInput }
  }
  func capture(maxDurationMs: Int) async throws {
    let granted = await withCheckedContinuation { continuation in
      AVAudioSession.sharedInstance().requestRecordPermission { continuation.resume(returning: $0) }
    }
    try Task.checkCancellation()
    guard granted else {
      throw InterpretFailure.local(
        "device-capability-required",
        "Allow Microphone in iPhone Settings to talk. You can still type or show a source.")
    }
    try activate()
    let url = try InterpretMedia.scratch().appendingPathComponent(UUID().uuidString + ".wav")
    let rec = try AVAudioRecorder(
      url: url,
      settings: [
        AVFormatIDKey: kAudioFormatLinearPCM, AVSampleRateKey: 16000,
        AVNumberOfChannelsKey: 1, AVLinearPCMBitDepthKey: 16,
        AVLinearPCMIsFloatKey: false, AVLinearPCMIsBigEndianKey: false,
      ])
    rec.delegate = self
    guard rec.record(forDuration: Double(max(1, maxDurationMs)) / 1000) else {
      throw VoiceAudioError.noInput
    }
    recorder = rec
    recordingURL = url
    recording = true
  }
  func finishCapture() {
    guard let recorder, recording else { return }
    let capturedTime = recorder.currentTime
    let url = recordingURL
    recording = false
    recorder.stop()
    self.recorder = nil
    recordingURL = nil
    let file = url.flatMap { try? AVAudioFile(forReading: $0) }
    let seconds = file.map { Double($0.length) / $0.processingFormat.sampleRate } ?? capturedTime
    let duration = min(30000, Int(seconds * 1000))
    if let url, duration > 100 { finished?(url, duration) }
  }
  func cancelCapture() {
    recording = false
    recorder?.delegate = nil
    recorder?.stop()
    recorder = nil
    if let url = recordingURL { try? FileManager.default.removeItem(at: url) }
    recordingURL = nil
  }
  func play(_ url: URL, slow: Bool) throws {
    stopPlayback()
    try activate()
    let next = try AVAudioPlayer(contentsOf: url)
    next.delegate = self
    next.enableRate = true
    next.rate = slow ? 0.8 : 1
    guard next.prepareToPlay(), next.play() else { throw VoiceAudioError.formatUnavailable }
    player = next
    playing = true
  }
  func stopPlayback() {
    player?.stop()
    player = nil
    playing = false
  }
  func stop(keepSession: Bool = false) {
    cancelCapture()
    stopPlayback()
    if keepSession { return }
    try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
  }
  nonisolated func audioRecorderDidFinishRecording(
    _ recorder: AVAudioRecorder, successfully flag: Bool
  ) {
    let identity = ObjectIdentifier(recorder)
    Task { @MainActor [weak self] in
      guard let self, self.recorder.map(ObjectIdentifier.init) == identity else { return }
      if flag {
        self.finishCapture()
      } else {
        self.stop()
        self.interrupted?()
      }
    }
  }
  nonisolated func audioPlayerDidFinishPlaying(_ player: AVAudioPlayer, successfully flag: Bool) {
    let identity = ObjectIdentifier(player)
    Task { @MainActor [weak self] in
      guard let self, self.player.map(ObjectIdentifier.init) == identity else { return }
      self.stopPlayback()
      self.playbackFinished?()
      if !flag { self.interrupted?() }
    }
  }
  nonisolated func audioRecorderEncodeErrorDidOccur(_ recorder: AVAudioRecorder, error: Error?) {
    Task { @MainActor [weak self] in
      self?.stop()
      self?.interrupted?()
    }
  }
  nonisolated func audioPlayerDecodeErrorDidOccur(_ player: AVAudioPlayer, error: Error?) {
    Task { @MainActor [weak self] in
      self?.stopPlayback()
      self?.interrupted?()
    }
  }
}

private final class InterpretAudioObservations: @unchecked Sendable {
  var tokens: [NSObjectProtocol] = []
  deinit { for token in tokens { NotificationCenter.default.removeObserver(token) } }
}

/// Why the interpreter is paused. Resuming always needs a user action.
enum InterpretPauseReason: Equatable {
  case headsetDisconnected, interruption, mediaReset
  var title: String {
    switch self {
    case .headsetDisconnected: return "Headset disconnected"
    case .interruption: return "Audio interrupted"
    case .mediaReset: return "Audio restarted"
    }
  }
  var icon: String {
    switch self {
    case .headsetDisconnected: return "headphones"
    case .interruption: return "phone.down.fill"
    case .mediaReset: return "arrow.triangle.2.circlepath"
    }
  }
}
