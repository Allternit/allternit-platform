@preconcurrency import AVFoundation
import Foundation

/// Recorded-utterance transport, explicitly not a verified duplex connection.
/// Capture and finalized MP3/WAV playback have independent lifetimes.
@MainActor
final class InterpretAudio: NSObject, ObservableObject, AVAudioRecorderDelegate,
  AVAudioPlayerDelegate
{
  @Published private(set) var recording = false
  @Published private(set) var playing = false
  var finished: ((URL, Int) -> Void)?
  var interrupted: (() -> Void)?
  var playbackFinished: (() -> Void)?
  private var recorder: AVAudioRecorder?
  private var player: AVAudioPlayer?
  private var recordingURL: URL?
  private let observations = InterpretAudioObservations()
  override init() {
    super.init()
    for name in [
      AVAudioSession.interruptionNotification, AVAudioSession.routeChangeNotification,
      AVAudioSession.mediaServicesWereResetNotification,
    ] {
      observations.tokens.append(
        NotificationCenter.default.addObserver(forName: name, object: nil, queue: .main) {
          [weak self] note in
          // Any interruption or route transition stops safely. Never restart a
          // microphone, replay a recording or resume output without user action.
          if name == AVAudioSession.routeChangeNotification,
            let raw = note.userInfo?[AVAudioSessionRouteChangeReasonKey] as? UInt,
            raw == AVAudioSession.RouteChangeReason.categoryChange.rawValue
          {
            return
          }
          Task { @MainActor [weak self] in
            self?.stop()
            self?.interrupted?()
          }
        })
    }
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
  func stop() {
    cancelCapture()
    stopPlayback()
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
