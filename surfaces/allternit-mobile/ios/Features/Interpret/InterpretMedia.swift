@preconcurrency import AVFoundation
import CoreTransferable
import Foundation
import ImageIO
import UIKit
import UniformTypeIdentifiers

struct InterpretPickedMovie: Transferable {
  let url: URL
  static var transferRepresentation: some TransferRepresentation {
    FileRepresentation(importedContentType: .movie) { received in
      let copy = try InterpretMedia.scratch().appendingPathComponent(
        UUID().uuidString + "." + received.file.pathExtension)
      let size = try received.file.resourceValues(forKeys: [.fileSizeKey]).fileSize ?? 0
      guard size > 0, size <= 104_857_600 else { throw URLError(.dataLengthExceedsMaximum) }
      try FileManager.default.copyItem(at: received.file, to: copy)
      try FileManager.default.setAttributes(
        [.protectionKey: FileProtectionType.complete], ofItemAtPath: copy.path)
      return Self(url: copy)
    }
  }
}
struct InterpretPreparedMedia: Sendable {
  let original: URL
  let mime: String
  let durationMs: Int?
  let frames: [(url: URL, atMs: Int)]
  let audio: URL?
  let audioState: String
  var audioStartMs: Int? = nil
  var audioDurationMs: Int? = nil
}

enum InterpretMedia {
  private static let storage = InterpretMediaStorage()
  static func scratch() throws -> URL { try storage.directory() }
  static func clear() { storage.clear() }
  static func retain(_ url: URL) throws -> URL {
    let access = url.startAccessingSecurityScopedResource()
    defer { if access { url.stopAccessingSecurityScopedResource() } }
    let size = try url.resourceValues(forKeys: [.fileSizeKey]).fileSize ?? 0
    guard size > 0, size <= 104_857_600 else {
      throw InterpretFailure.local("media-too-large", "Choose a file under 100 MiB.")
    }
    let copy = try scratch().appendingPathComponent(UUID().uuidString).appendingPathExtension(
      url.pathExtension)
    try FileManager.default.copyItem(at: url, to: copy)
    try FileManager.default.setAttributes(
      [.protectionKey: FileProtectionType.complete], ofItemAtPath: copy.path)
    return copy
  }
  static func image(_ image: UIImage, longEdge: Int = 2048, directory: URL? = nil) throws -> URL {
    guard image.size.width > 0, image.size.height > 0 else {
      throw InterpretFailure.local("media-invalid", "Choose another image.")
    }
    let scale = min(
      1, CGFloat(min(2048, max(1, longEdge))) / max(image.size.width, image.size.height))
    let size = CGSize(width: image.size.width * scale, height: image.size.height * scale)
    let format = UIGraphicsImageRendererFormat()
    format.scale = 1
    format.opaque = true
    let normalized = UIGraphicsImageRenderer(size: size, format: format).image { _ in
      image.draw(in: CGRect(origin: .zero, size: size))
    }
    guard let data = normalized.jpegData(compressionQuality: 0.88), data.count <= 10_485_760 else {
      throw InterpretFailure.local("media-too-large", "Choose a smaller image.")
    }
    let url = try (directory ?? scratch()).appendingPathComponent(UUID().uuidString + ".jpg")
    try data.write(to: url, options: [.atomic, .completeFileProtection])
    return url
  }
  static func prepare(_ url: URL, frameCap: Int, imageLongEdge: Int) async throws
    -> InterpretPreparedMedia
  {
    try Task.checkCancellation()
    let directory = url.deletingLastPathComponent()
    let type = UTType(filenameExtension: url.pathExtension)
    if type?.conforms(to: .pdf) == true || type?.conforms(to: .plainText) == true {
      let size = try url.resourceValues(forKeys: [.fileSizeKey]).fileSize ?? 0
      let pdf = type?.conforms(to: .pdf) == true
      guard size > 0, size <= (pdf ? 20_971_520 : 8000) else {
        throw InterpretFailure.local("media-too-large", pdf ? "Choose a PDF under 20 MiB, with at most four pages." : "Choose text under 8,000 bytes.")
      }
      return .init(original: url, mime: pdf ? "application/pdf" : "text/plain", durationMs: nil, frames: [], audio: nil, audioState: "absent")
    }
    if type?.conforms(to: .image) == true {
      // Decode budget checked before UIImage allocates pixels.
      let properties = CGImageSourceCreateWithURL(url as CFURL, nil).flatMap {
        CGImageSourceCopyPropertiesAtIndex($0, 0, nil) as? [CFString: Any]
      }
      guard let w = properties?[kCGImagePropertyPixelWidth] as? Int,
        let h = properties?[kCGImagePropertyPixelHeight] as? Int,
        w > 0, h > 0, w <= 20_000, h <= 20_000, w * h <= 80_000_000,
        let image = UIImage(contentsOfFile: url.path)
      else {
        throw InterpretFailure.local(
          "media-invalid", "This image cannot be read. Choose a smaller JPEG, PNG or WebP.")
      }
      let normalized = try self.image(image, longEdge: imageLongEdge, directory: directory)
      return .init(
        original: normalized, mime: "image/jpeg", durationMs: nil, frames: [], audio: nil,
        audioState: "absent")
    }
    guard
      type?.conforms(to: .movie) == true
        || ["mp4", "webm"].contains(url.pathExtension.lowercased())
    else {
      throw InterpretFailure.local("media-invalid", "Choose a photo or an MP4/WebM video.")
    }
    let asset = AVURLAsset(url: url)
    let duration = try await asset.load(.duration)
    let seconds = CMTimeGetSeconds(duration)
    guard seconds.isFinite, seconds > 0, seconds <= 120 else {
      throw InterpretFailure.local("media-too-large", "Choose a video up to two minutes long.")
    }
    let ms = Int(seconds * 1000)
    var original = url
    if !["mp4", "webm"].contains(url.pathExtension.lowercased()) {
      original = try await exportMP4(asset, directory: directory)
    }
    let generator = AVAssetImageGenerator(asset: asset)
    generator.appliesPreferredTrackTransform = true
    generator.maximumSize = CGSize(
      width: CGFloat(min(2048, imageLongEdge)), height: CGFloat(min(2048, imageLongEdge)))
    generator.requestedTimeToleranceBefore = .zero
    generator.requestedTimeToleranceAfter = CMTime(seconds: 0.1, preferredTimescale: 600)
    defer { generator.cancelAllCGImageGeneration() }
    var frames: [(URL, Int)] = []
    var seenTimes = Set<Int>()
    guard frameCap >= 2 else {
      throw InterpretFailure.local(
        "media-not-ready", "Video sampling is unavailable with the current service limits.")
    }
    let count = min(24, frameCap, max(2, Int(ceil(seconds / 5)) + 1))
    for index in 0..<count {
      try Task.checkCancellation()
      // Last decodable frame, rather than the timestamp just after the movie ends.
      let at = max(0, Int(Double(ms - min(ms, 50)) * Double(index) / Double(count - 1)))
      let result = try await generator.image(at: CMTime(value: Int64(at), timescale: 1000))
      let actual = CMTimeGetSeconds(result.actualTime)
      guard actual.isFinite else {
        throw InterpretFailure.local("media-invalid", "This video has invalid frame timing.")
      }
      let actualMs = Int(actual * 1000)
      guard actualMs >= 0, actualMs < ms, seenTimes.insert(actualMs).inserted else { continue }
      frames.append(
        (
          try image(UIImage(cgImage: result.image), longEdge: imageLongEdge, directory: directory),
          actualMs
        ))
    }
    guard !frames.isEmpty else {
      throw InterpretFailure.local("media-invalid", "No readable frames were found.")
    }
    let tracks = try await asset.loadTracks(withMediaType: .audio)
    var audio: URL?
    var audioStart: Int?
    var audioDuration: Int?
    var state = "absent"
    if !tracks.isEmpty {
      // Missing/unsupported audio must remain visible; cancellation must propagate.
      do {
        let extracted = try await extractAudio(asset, directory: directory, durationMs: ms)
        audio = extracted.url
        audioStart = extracted.start
        audioDuration = extracted.duration
        state = "present"
      } catch is CancellationError { throw CancellationError() } catch { state = "unavailable" }
    }
    return .init(
      original: original,
      mime: original.pathExtension.lowercased() == "webm" ? "video/webm" : "video/mp4",
      durationMs: ms, frames: frames, audio: audio, audioState: state, audioStartMs: audioStart,
      audioDurationMs: audioDuration)
  }
  private static func extractAudio(_ asset: AVAsset, directory: URL, durationMs: Int) async throws
    -> (
      url: URL, start: Int, duration: Int
    )
  {
    let tracks = try await asset.loadTracks(withMediaType: .audio)
    guard let track = tracks.first else {
      throw InterpretFailure.local("media-invalid", "No audio track.")
    }
    let reader = try AVAssetReader(asset: asset)
    let output = AVAssetReaderTrackOutput(
      track: track,
      outputSettings: [
        AVFormatIDKey: kAudioFormatLinearPCM, AVSampleRateKey: 16000,
        AVNumberOfChannelsKey: 1, AVLinearPCMBitDepthKey: 16,
        AVLinearPCMIsFloatKey: false, AVLinearPCMIsBigEndianKey: false,
        AVLinearPCMIsNonInterleaved: false,
      ])
    guard reader.canAdd(output) else { throw VoiceAudioError.formatUnavailable }
    reader.add(output)
    guard reader.startReading() else { throw reader.error ?? VoiceAudioError.formatUnavailable }
    defer { reader.cancelReading() }
    var pcm = Data()
    var startMs: Int?
    while let sample = output.copyNextSampleBuffer() {
      try Task.checkCancellation()
      if let buffer = CMSampleBufferGetDataBuffer(sample) {
        if startMs == nil {
          let seconds = CMTimeGetSeconds(CMSampleBufferGetPresentationTimeStamp(sample))
          guard seconds.isFinite else { throw VoiceAudioError.formatUnavailable }
          startMs = max(0, Int(seconds * 1000))
        }
        let length = CMBlockBufferGetDataLength(buffer)
        guard pcm.count + length <= 3_840_000 else {
          throw InterpretFailure.local("media-too-large", "Video audio exceeds two minutes.")
        }
        var bytes = Data(count: length)
        let status = bytes.withUnsafeMutableBytes {
          CMBlockBufferCopyDataBytes(
            buffer, atOffset: 0, dataLength: length, destination: $0.baseAddress!)
        }
        guard status == kCMBlockBufferNoErr else { throw VoiceAudioError.formatUnavailable }
        let permitted = max(0, (durationMs - (startMs ?? 0)) * 32 - pcm.count)
        pcm.append(bytes.prefix(permitted))
      }
    }
    guard reader.status == .completed, !pcm.isEmpty else {
      throw reader.error ?? VoiceAudioError.formatUnavailable
    }
    let url = directory.appendingPathComponent(UUID().uuidString + ".wav")
    try wav(pcm).write(to: url, options: [.atomic, .completeFileProtection])
    return (url, startMs ?? 0, pcm.count * 1000 / 32000)
  }
  private static func exportMP4(_ asset: AVAsset, directory: URL) async throws -> URL {
    guard
      let exporter = AVAssetExportSession(
        asset: asset, presetName: AVAssetExportPresetHighestQuality),
      exporter.supportedFileTypes.contains(.mp4)
    else { throw InterpretFailure.local("media-invalid", "This video cannot be converted to MP4.") }
    let url = directory.appendingPathComponent(UUID().uuidString + ".mp4")
    exporter.outputURL = url
    exporter.outputFileType = .mp4
    let job = InterpretVideoExport(exporter)
    try await withTaskCancellationHandler {
      await withCheckedContinuation { continuation in
        exporter.exportAsynchronously { continuation.resume() }
      }
      try Task.checkCancellation()
      guard exporter.status == .completed else {
        throw exporter.error ?? VoiceAudioError.formatUnavailable
      }
    } onCancel: {
      job.cancel()
    }
    return url
  }
  private static func wav(_ pcm: Data) -> Data {
    var data = Data("RIFF".utf8)
    func word<T: FixedWidthInteger>(_ n: T) {
      var v = n.littleEndian
      withUnsafeBytes(of: &v) { data.append(contentsOf: $0) }
    }
    word(UInt32(pcm.count + 36))
    data.append(Data("WAVEfmt ".utf8))
    word(UInt32(16))
    word(UInt16(1))
    word(UInt16(1))
    word(UInt32(16000))
    word(UInt32(32000))
    word(UInt16(2))
    word(UInt16(16))
    data.append(Data("data".utf8))
    word(UInt32(pcm.count))
    data.append(pcm)
    return data
  }
}

/// AVAssetExportSession.cancelExport is thread-safe; the operation itself remains
/// on its owning task. This box only carries cancellation across executors.
private final class InterpretVideoExport: @unchecked Sendable {
  let session: AVAssetExportSession
  init(_ session: AVAssetExportSession) { self.session = session }
  func cancel() { session.cancelExport() }
}

struct InterpretPickedImage: Transferable {
  let url: URL
  static var transferRepresentation: some TransferRepresentation {
    FileRepresentation(importedContentType: .image) { received in
      Self(url: try InterpretMedia.retain(received.file))
    }
  }
}

private final class InterpretMediaStorage: @unchecked Sendable {
  private let lock = NSLock()
  private var scope = UUID().uuidString
  private let root = FileManager.default.temporaryDirectory.appendingPathComponent(
    "AllternitInterpret", isDirectory: true)
  func directory() throws -> URL {
    try lock.withLock {
      let dir = root.appendingPathComponent(scope, isDirectory: true)
      try FileManager.default.createDirectory(
        at: dir, withIntermediateDirectories: true,
        attributes: [.protectionKey: FileProtectionType.complete])
      return dir
    }
  }
  func clear() {
    lock.withLock {
      try? FileManager.default.removeItem(at: root)
      scope = UUID().uuidString
    }
  }
}
