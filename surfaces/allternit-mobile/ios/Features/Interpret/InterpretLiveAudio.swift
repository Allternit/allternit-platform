@preconcurrency import AVFoundation
import AudioToolbox
import Foundation

/// Half-duplex gate: on speaker-like routes the microphone sends silence while
/// translated audio plays, and resumes 300 ms after it ends. Headsets stay full duplex.
final class InterpretMuteGate: @unchecked Sendable {
  private let lock = NSLock()
  private var flag = false
  var muted: Bool {
    get { lock.lock(); defer { lock.unlock() }; return flag }
    set { lock.lock(); flag = newValue; lock.unlock() }
  }
}

final class InterpretDuplex: @unchecked Sendable {
  static let shared = InterpretDuplex()
  private let lock = NSLock()
  private var playing = 0
  private var generation = 0
  private weak var gate: InterpretMuteGate?
  func attach(_ gate: InterpretMuteGate?) {
    lock.lock()
    self.gate = gate
    lock.unlock()
  }
  static var headsetRoute: Bool {
    AVAudioSession.sharedInstance().currentRoute.outputs.contains {
      [.headphones, .bluetoothA2DP, .bluetoothHFP, .bluetoothLE, .usbAudio].contains($0.portType)
    }
  }
  func playbackBegan() {
    guard !Self.headsetRoute else { return }
    lock.lock()
    playing += 1
    generation += 1
    gate?.muted = true
    lock.unlock()
  }
  func playbackEnded() {
    lock.lock()
    playing = max(0, playing - 1)
    generation += 1
    let mine = generation
    lock.unlock()
    DispatchQueue.global().asyncAfter(deadline: .now() + 0.3) { [self] in
      lock.lock()
      if playing == 0, generation == mine { gate?.muted = false }
      lock.unlock()
    }
  }
}

/// One device's independently owned microphone. No local speech model or English
/// recognizer. Input voice processing must start successfully or capture fails.
@MainActor
final class InterpretLiveCapture {
  private let engine = AVAudioEngine()
  private var installed = false
  private var conversion: InterpretCaptureConversion?
  private let gate = InterpretMuteGate()
  func start(emit: @escaping @Sendable (Data) -> Void) async throws {
    let allowed = await withCheckedContinuation { continuation in
      AVAudioSession.sharedInstance().requestRecordPermission { continuation.resume(returning: $0) }
    }
    try Task.checkCancellation()
    guard allowed else {
      throw InterpretFailure.local(
        "device-capability-required", "Allow Microphone in iPhone Settings to talk live.")
    }
    let session = AVAudioSession.sharedInstance()
    try session.setCategory(
      .playAndRecord, mode: .voiceChat, options: [.allowBluetooth, .defaultToSpeaker])
    try session.setActive(true)
    let input = engine.inputNode
    do {
      try input.setVoiceProcessingEnabled(true)
      let hardware = input.outputFormat(forBus: 0)
      guard hardware.sampleRate > 0, hardware.channelCount > 0,
        let target = AVAudioFormat(
          commonFormat: .pcmFormatFloat32, sampleRate: 16000, channels: 1, interleaved: false),
        let converter = AVAudioConverter(from: hardware, to: target)
      else { throw VoiceAudioError.noInput }
      let conversion = InterpretCaptureConversion(
        converter: converter, target: target, gate: gate, emit: emit)
      self.conversion = conversion
      InterpretDuplex.shared.attach(gate)
      input.installTap(onBus: 0, bufferSize: 1024, format: hardware) { buffer, _ in
        conversion.accept(buffer)
      }
      installed = true
      engine.prepare()
      try engine.start()
    } catch {
      stop()
      throw error
    }
  }
  func stop() {
    if installed {
      engine.inputNode.removeTap(onBus: 0)
      installed = false
    }
    engine.stop()
    conversion = nil
    gate.muted = false
    InterpretDuplex.shared.attach(nil)
  }
}
private final class InterpretCaptureConversion: @unchecked Sendable {
  let converter: AVAudioConverter
  let target: AVAudioFormat
  let emit: @Sendable (Data) -> Void
  let gate: InterpretMuteGate
  private var partial = Data()
  init(
    converter: AVAudioConverter, target: AVAudioFormat, gate: InterpretMuteGate,
    emit: @escaping @Sendable (Data) -> Void
  ) {
    self.converter = converter
    self.target = target
    self.gate = gate
    self.emit = emit
  }
  // Audio tap calls are serial. Convert once, then emit exactly 100 ms PCM16 LE.
  func accept(_ input: AVAudioPCMBuffer) {
    let capacity =
      AVAudioFrameCount(ceil(Double(input.frameLength) * 16000 / input.format.sampleRate)) + 32
    guard let output = AVAudioPCMBuffer(pcmFormat: target, frameCapacity: capacity) else { return }
    nonisolated(unsafe) var supplied = false
    var failure: NSError?
    converter.convert(to: output, error: &failure) { _, status in
      if supplied {
        status.pointee = .noDataNow
        return nil
      }
      supplied = true
      status.pointee = .haveData
      return input
    }
    guard failure == nil, let samples = output.floatChannelData?[0] else { return }
    partial.append(
      VoicePCM.encode(Array(UnsafeBufferPointer(start: samples, count: Int(output.frameLength)))))
    while partial.count >= 3200 {
      emit(gate.muted ? Data(count: 3200) : Data(partial.prefix(3200)))
      partial.removeFirst(3200)
    }
  }
}

/// One continuous decoder/player per direction. AudioFileStream reads actual
/// MP3/WAV format and packet boundaries; AVAudioConverter produces PCM using
/// that format's sample rate. Chunks are never treated as standalone files.
final class InterpretSpeechStream: @unchecked Sendable {
  private let queue = DispatchQueue(label: "com.allternit.interpret.speech")
  private var parser: AudioFileStreamID?
  private var converter: AVAudioConverter?
  private var inputFormat: AVAudioFormat?
  private var outputFormat: AVAudioFormat?
  private let engine = AVAudioEngine()
  private let player = AVAudioPlayerNode()
  private var started = false
  private var stopped = false
  private var pendingFrames = 0
  private var failure: Error?
  private var compressedBytes = 0
  private var finished = false
  private var reportedDrain = false
  private var duplexOpen = false
  private let onDrained: @Sendable () -> Void
  private let mime: String
  init(mime: String, onDrained: @escaping @Sendable () -> Void) {
    self.mime = mime
    self.onDrained = onDrained
  }
  func append(_ data: Data) async throws {
    try await withCheckedThrowingContinuation { continuation in
      queue.async { [self] in
        do {
          guard !stopped else { throw CancellationError() }
          if let failure { throw failure }
          guard !data.isEmpty else { throw VoiceAudioError.formatUnavailable }
          guard data.count <= 65536, compressedBytes + data.count <= 16 * 1_048_576 else {
            throw InterpretFailure.local(
              "media-too-large",
              "Speech exceeded the playback buffer. Use the saved answer to listen again.")
          }
          compressedBytes += data.count
          if parser == nil {
            let hint = mime == "audio/mpeg" ? kAudioFileMP3Type : kAudioFileWAVEType
            let context = Unmanaged.passUnretained(self).toOpaque()
            let result = AudioFileStreamOpen(
              context,
              { context, stream, property, _ in
                Unmanaged<InterpretSpeechStream>.fromOpaque(context).takeUnretainedValue().property(
                  stream, id: property)
              },
              { context, bytes, packets, buffer, descriptions in
                Unmanaged<InterpretSpeechStream>.fromOpaque(context).takeUnretainedValue().packets(
                  bytes: bytes, count: packets, buffer: buffer, descriptions: descriptions)
              }, hint, &parser)
            guard result == noErr else { throw VoiceAudioError.formatUnavailable }
          }
          guard let parser else { throw VoiceAudioError.formatUnavailable }
          let result = data.withUnsafeBytes {
            AudioFileStreamParseBytes(parser, UInt32(data.count), $0.baseAddress!, [])
          }
          guard result == noErr else { throw VoiceAudioError.formatUnavailable }
          if let failure { throw failure }
          continuation.resume()
        } catch {
          failure = error
          continuation.resume(throwing: error)
        }
      }
    }
  }
  private func property(_ stream: AudioFileStreamID, id: AudioFileStreamPropertyID) {
    guard id == kAudioFileStreamProperty_DataFormat else { return }
    var description = AudioStreamBasicDescription()
    var size = UInt32(MemoryLayout<AudioStreamBasicDescription>.size)
    guard AudioFileStreamGetProperty(stream, id, &size, &description) == noErr,
      description.mSampleRate >= 8000, description.mSampleRate <= 96000,
      (1...2).contains(description.mChannelsPerFrame),
      let input = AVAudioFormat(streamDescription: &description),
      let output = AVAudioFormat(
        commonFormat: .pcmFormatFloat32, sampleRate: description.mSampleRate,
        channels: description.mChannelsPerFrame, interleaved: false),
      let converter = AVAudioConverter(from: input, to: output)
    else {
      failure = VoiceAudioError.formatUnavailable
      return
    }
    inputFormat = input
    outputFormat = output
    self.converter = converter
  }
  private func packets(
    bytes: UInt32, count: UInt32, buffer: UnsafeRawPointer,
    descriptions: UnsafeMutablePointer<AudioStreamPacketDescription>?
  ) {
    guard !stopped, failure == nil, let inputFormat, let outputFormat, let converter else { return }
    do {
      if !started {
        let session = AVAudioSession.sharedInstance()
        try session.setCategory(
          .playAndRecord, mode: .voiceChat, options: [.allowBluetooth, .defaultToSpeaker])
        try session.setActive(true)
        engine.attach(player)
        engine.connect(player, to: engine.mainMixerNode, format: outputFormat)
        engine.prepare()
        try engine.start()
        player.play()
        started = true
        duplexOpen = true
        InterpretDuplex.shared.playbackBegan()
      }
      guard count > 0, bytes <= 65536 else { throw VoiceAudioError.formatUnavailable }
      // WAV uses PCM input buffers; MP3 uses compressed packet descriptions.
      let source: AVAudioBuffer
      if inputFormat.streamDescription.pointee.mFormatID == kAudioFormatLinearPCM {
        let stride = inputFormat.streamDescription.pointee.mBytesPerFrame
        guard stride > 0,
          let pcm = AVAudioPCMBuffer(pcmFormat: inputFormat, frameCapacity: bytes / stride)
        else { throw VoiceAudioError.formatUnavailable }
        pcm.frameLength = bytes / stride
        let buffers = UnsafeMutableAudioBufferListPointer(pcm.mutableAudioBufferList)
        guard buffers.count == 1, let destination = buffers[0].mData else {
          throw VoiceAudioError.formatUnavailable
        }
        memcpy(destination, buffer, Int(bytes))
        source = pcm
      } else {
        let maxPacket =
          descriptions.map { pointer in
            (0..<Int(count)).map { Int(pointer[$0].mDataByteSize) }.max() ?? Int(bytes)
          } ?? Int(bytes)
        let compressed = AVAudioCompressedBuffer(
          format: inputFormat, packetCapacity: AVAudioPacketCount(count),
          maximumPacketSize: maxPacket)
        compressed.packetCount = count
        compressed.byteLength = bytes
        memcpy(compressed.data, buffer, Int(bytes))
        if let descriptions, let target = compressed.packetDescriptions {
          target.update(from: descriptions, count: Int(count))
        }
        source = compressed
      }
      nonisolated(unsafe) var supplied = false
      for _ in 0..<128 {
        guard let pcm = AVAudioPCMBuffer(pcmFormat: outputFormat, frameCapacity: 8192) else {
          throw VoiceAudioError.formatUnavailable
        }
        var error: NSError?
        let status = converter.convert(to: pcm, error: &error) { _, state in
          if supplied {
            state.pointee = .noDataNow
            return nil
          }
          supplied = true
          state.pointee = .haveData
          return source
        }
        if let error { throw error }
        if pcm.frameLength > 0 {
          let frames = Int(pcm.frameLength)
          guard pendingFrames + frames <= Int(outputFormat.sampleRate * 10) else {
            throw InterpretFailure.local(
              "media-too-large", "Playback is too far behind. Stop and listen to the saved answer.")
          }
          pendingFrames += frames
          player.scheduleBuffer(pcm, completionCallbackType: .dataPlayedBack) { [weak self] _ in
            guard let self else { return }
            self.queue.async {
              self.pendingFrames = max(0, self.pendingFrames - frames)
              self.reportDrain()
            }
          }
        }
        if status == .inputRanDry || status == .endOfStream || pcm.frameLength == 0 { break }
        if status == .error { throw VoiceAudioError.formatUnavailable }
      }
    } catch { failure = error }
  }
  /// A ready terminal turn is the contract's end-of-speech boundary.
  func finish() {
    queue.async { [self] in
      guard !stopped, !finished else { return }
      finished = true
      if let converter, let outputFormat {
        for _ in 0..<8 {
          guard let pcm = AVAudioPCMBuffer(pcmFormat: outputFormat, frameCapacity: 8192) else {
            break
          }
          var error: NSError?
          let status = converter.convert(to: pcm, error: &error) { _, state in
            state.pointee = .endOfStream
            return nil
          }
          if error != nil { break }
          let frames = Int(pcm.frameLength)
          if frames > 0 {
            pendingFrames += frames
            player.scheduleBuffer(pcm, completionCallbackType: .dataPlayedBack) { [weak self] _ in
              guard let self else { return }
              self.queue.async {
                self.pendingFrames = max(0, self.pendingFrames - frames)
                self.reportDrain()
              }
            }
          }
          if status == .endOfStream || frames == 0 { break }
        }
      }
      reportDrain()
    }
  }
  private func reportDrain() {
    guard finished, pendingFrames == 0, !reportedDrain, !stopped else { return }
    reportedDrain = true
    closeDuplex()
    onDrained()
  }
  private func closeDuplex() {
    guard duplexOpen else { return }
    duplexOpen = false
    InterpretDuplex.shared.playbackEnded()
  }
  func stop() {
    queue.async { [self] in
      stopped = true
      closeDuplex()
      player.stop()
      engine.stop()
      if started { engine.detach(player) }
      started = false
      if let parser {
        AudioFileStreamClose(parser)
        self.parser = nil
      }
      converter = nil
      pendingFrames = 0
    }
  }
  deinit { if let parser { AudioFileStreamClose(parser) } }
}
