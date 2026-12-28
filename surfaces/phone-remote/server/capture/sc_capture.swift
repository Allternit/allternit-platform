// sc_capture — ScreenCaptureKit → length-prefixed JPEG frames on stdout.
//
// Usage:
//   sc_capture --check-permission
//       Prints "granted" or "denied" for Screen Recording (TCC) and exits.
//   sc_capture [--fps N] [--quality 0.0-1.0] [--scale 0.0-1.0]
//       Captures the main display and writes frames to stdout as:
//         [4-byte big-endian length][JPEG bytes]...
//   sc_capture --codec h264 [--fps N] [--scale 0.0-2.0]
//       Same framing, one H.264 Annex-B access unit per frame. Every keyframe
//       starts with its SPS and PPS, so a viewer can join at any keyframe.
//       --scale 2 captures a Retina display at its full pixels (the long side
//       is capped at 2560). A "k" byte on stdin asks for a keyframe now.
//       "b<kbps>\n" on stdin changes the bitrate; "b0\n" restores the default.
//       A still screen repeats its last picture once a second.
//       Status/errors go to stderr as single JSON lines.
//
// Protocol contract with the Node server (server/lib/capture.mjs):
//   - First stdout frame may be preceded at any time by a stderr JSON line
//     {"type":"display","width":W,"height":H} announcing the capture size.
//   - Exit code 3 = Screen Recording permission denied (TCC).

import Foundation
import ScreenCaptureKit
import CoreGraphics
import AppKit
import VideoToolbox
import CoreMedia
import CoreVideo

struct Config {
    var fps: Int = 10
    var quality: CGFloat = 0.6
    var scale: CGFloat = 0.5
    var codec: String = "jpeg" // jpeg | h264
}

func parseArgs() -> Config? {
    var cfg = Config()
    var it = CommandLine.arguments.dropFirst().makeIterator()
    while let arg = it.next() {
        switch arg {
        case "--fps":
            guard let v = it.next(), let n = Int(v), n >= 1, n <= 60 else { return nil }
            cfg.fps = n
        case "--quality":
            guard let v = it.next(), let q = Double(v), q > 0, q <= 1 else { return nil }
            cfg.quality = CGFloat(q)
        case "--scale":
            guard let v = it.next(), let s = Double(v), s > 0, s <= 2 else { return nil }
            cfg.scale = CGFloat(s)
        case "--codec":
            guard let v = it.next(), v == "jpeg" || v == "h264" else { return nil }
            cfg.codec = v
        default:
            return nil
        }
    }
    // JPEG consumers size their images from a scale of at most 1.
    if cfg.codec == "jpeg", cfg.scale > 1 { return nil }
    return cfg
}

func status(_ dict: [String: Any]) {
    if let data = try? JSONSerialization.data(withJSONObject: dict),
       let line = String(data: data, encoding: .utf8) {
        FileHandle.standardError.write(Data((line + "\n").utf8))
    }
}

// --check-permission: CGPreflightScreenCaptureAccess() is the authoritative
// preflight for Screen Recording on macOS 14 — it never prompts, just reports.
if CommandLine.arguments.contains("--check-permission") {
    print(CGPreflightScreenCaptureAccess() ? "granted" : "denied")
    exit(CGPreflightScreenCaptureAccess() ? 0 : 3)
}

guard let cfg = parseArgs() else {
    status(["type": "error", "error": "usage: sc_capture [--fps N] [--quality Q] [--scale S] | --check-permission"])
    exit(64)
}

guard CGPreflightScreenCaptureAccess() else {
    status(["type": "error", "error": "screen-recording-permission-denied",
            "fix": "System Settings → Privacy & Security → Screen Recording → enable the terminal app that launched this process, then restart it"])
    exit(3)
}

let out = FileHandle.standardOutput

func writePrefixed(_ data: Data) {
    var len = UInt32(data.count).bigEndian
    out.write(Data(bytes: &len, count: 4))
    out.write(data)
}

/// ScreenCaptureKit pixel buffers in, length-prefixed Annex-B access units out.
/// Encoder settings follow AllternitScreen/H264Encoder.swift (iOS): Main
/// profile, no B-frames, an IDR at least every 2 s, a hard rate ceiling.
final class H264Writer: NSObject, SCStreamOutput {
    static let maxLongSide = 2560
    /// Frames the encoder may hold. More than this means it (or the reader of
    /// stdout) is behind, and a live view wants the newest picture instead.
    private static let maxInFlight = 3
    private static let startCode = Data([0, 0, 0, 1])

    /// Capture callbacks, the still-screen timer and keyframe requests all run here.
    let queue = DispatchQueue(label: "sc_capture.frames", qos: .userInteractive)
    private let session: VTCompressionSession
    private let defaultBitrate: Int
    private let inFlight = DispatchSemaphore(value: H264Writer.maxInFlight)
    private var lastBuffer: CVPixelBuffer?
    private var lastPTS = CMTime.invalid
    private var lastSubmit = DispatchTime(uptimeNanoseconds: 0)
    private var wantsKeyframe = true
    private var wroteDisplayInfo = false
    private var timer: DispatchSourceTimer?

    /// Even numbers: 4:2:0 can't encode an odd edge.
    static func size(points: CGSize, pixelsPerPoint: CGFloat, scale: CGFloat) -> (width: Int, height: Int) {
        let factor = min(scale, pixelsPerPoint)
        let long = max(points.width, points.height) * factor
        let fit = factor * min(1, CGFloat(maxLongSide) / long)
        return (Int(points.width * fit) & ~1, Int(points.height * fit) & ~1)
    }

    init?(width: Int, height: Int, fps: Int) {
        var created: VTCompressionSession?
        let result = VTCompressionSessionCreate(
            allocator: nil, width: Int32(width), height: Int32(height),
            codecType: kCMVideoCodecType_H264, encoderSpecification: nil,
            imageBufferAttributes: nil, compressedDataAllocator: nil,
            outputCallback: nil, refcon: nil, compressionSessionOut: &created)
        guard result == noErr, let created else { return nil }
        session = created
        // About 0.1 bit per pixel: 1920x1200 at 60 fps is near 14 Mbit/s.
        let bitrate = min(20_000_000, max(2_000_000, width * height * fps / 10))
        defaultBitrate = bitrate
        let props: [CFString: Any] = [
            kVTCompressionPropertyKey_RealTime: true,
            kVTCompressionPropertyKey_ProfileLevel: kVTProfileLevel_H264_Main_AutoLevel,
            kVTCompressionPropertyKey_AllowFrameReordering: false,
            kVTCompressionPropertyKey_ExpectedFrameRate: fps,
            kVTCompressionPropertyKey_MaxKeyFrameInterval: fps * 2,
            kVTCompressionPropertyKey_MaxKeyFrameIntervalDuration: 2,
            kVTCompressionPropertyKey_AverageBitRate: bitrate,
            // [bytes, seconds]: twice the average, so a keyframe still fits.
            kVTCompressionPropertyKey_DataRateLimits: [bitrate / 4, 1],
        ]
        for (key, value) in props { VTSessionSetProperty(created, key: key, value: value as CFTypeRef) }
        VTCompressionSessionPrepareToEncodeFrames(created)
        super.init()

        // ScreenCaptureKit sends no pixels while nothing changes. Repeating the
        // last picture lets a late viewer start and shows the stream is alive.
        let t = DispatchSource.makeTimerSource(queue: queue)
        t.schedule(deadline: .now() + 1, repeating: 0.25)
        t.setEventHandler { [weak self] in
            guard let self, let buffer = self.lastBuffer,
                  self.wantsKeyframe || DispatchTime.now() > self.lastSubmit + 1 else { return }
            self.encode(buffer, at: CMClockGetTime(CMClockGetHostTimeClock()))
        }
        t.resume()
        timer = t
    }

    /// Never above the default; 0 goes back to it.
    func setBitrate(kbps: Int) {
        queue.async {
            let asked = min(kbps, 1_000_000) * 1000
            let bitrate = kbps > 0 ? min(self.defaultBitrate, max(250_000, asked)) : self.defaultBitrate
            VTSessionSetProperty(self.session, key: kVTCompressionPropertyKey_AverageBitRate,
                                 value: bitrate as CFTypeRef)
            VTSessionSetProperty(self.session, key: kVTCompressionPropertyKey_DataRateLimits,
                                 value: [bitrate / 4, 1] as CFTypeRef)
        }
    }

    func requestKeyframe() {
        queue.async {
            self.wantsKeyframe = true
            if let buffer = self.lastBuffer { self.encode(buffer, at: CMClockGetTime(CMClockGetHostTimeClock())) }
        }
    }

    func stream(_ stream: SCStream, didOutputSampleBuffer sampleBuffer: CMSampleBuffer, of type: SCStreamOutputType) {
        guard type == .screen, let buffer = CMSampleBufferGetImageBuffer(sampleBuffer) else { return }
        if !wroteDisplayInfo {
            wroteDisplayInfo = true
            status(["type": "display", "width": CVPixelBufferGetWidth(buffer),
                    "height": CVPixelBufferGetHeight(buffer), "codec": "h264"])
        }
        lastBuffer = buffer
        encode(buffer, at: CMSampleBufferGetPresentationTimeStamp(sampleBuffer))
    }

    /// Always on `queue`.
    private func encode(_ buffer: CVPixelBuffer, at time: CMTime) {
        // Timestamps must rise; a repeated picture can race a captured one.
        if lastPTS.isValid, time <= lastPTS { return }
        guard inFlight.wait(timeout: .now()) == .success else { return }
        let key = wantsKeyframe
        let props = key ? [kVTEncodeFrameOptionKey_ForceKeyFrame: true] as CFDictionary : nil
        let result = VTCompressionSessionEncodeFrame(
            session, imageBuffer: buffer, presentationTimeStamp: time, duration: .invalid,
            frameProperties: props, infoFlagsOut: nil
        ) { [inFlight] _, _, encoded in
            // VideoToolbox calls back in decode order, one frame at a time.
            if let encoded, let unit = H264Writer.annexB(encoded) { writePrefixed(unit) }
            inFlight.signal()
        }
        guard result == noErr else { inFlight.signal(); return }
        if key { wantsKeyframe = false }
        lastPTS = time
        lastSubmit = .now()
    }

    /// VideoToolbox emits length-prefixed NAL units with the parameter sets
    /// kept apart. Decoders on the other end want start codes, and SPS and PPS
    /// in front of each keyframe.
    static func annexB(_ sample: CMSampleBuffer) -> Data? {
        guard let block = CMSampleBufferGetDataBuffer(sample),
              let format = CMSampleBufferGetFormatDescription(sample) else { return nil }
        let total = CMBlockBufferGetDataLength(block)
        var avcc = Data(count: total)
        let copied = avcc.withUnsafeMutableBytes {
            CMBlockBufferCopyDataBytes(block, atOffset: 0, dataLength: total, destination: $0.baseAddress!)
        }
        guard total > 0, copied == noErr else { return nil }

        var out = Data(capacity: total + 128)
        var count = 0
        var lengthSize: Int32 = 4
        guard CMVideoFormatDescriptionGetH264ParameterSetAtIndex(
            format, parameterSetIndex: 0, parameterSetPointerOut: nil, parameterSetSizeOut: nil,
            parameterSetCountOut: &count, nalUnitHeaderLengthOut: &lengthSize) == noErr else { return nil }
        let attachments = CMSampleBufferGetSampleAttachmentsArray(sample, createIfNecessary: false) as? [[CFString: Any]]
        if !(attachments?.first?[kCMSampleAttachmentKey_NotSync] as? Bool ?? false) {
            for index in 0..<count {
                var pointer: UnsafePointer<UInt8>?
                var size = 0
                guard CMVideoFormatDescriptionGetH264ParameterSetAtIndex(
                    format, parameterSetIndex: index, parameterSetPointerOut: &pointer, parameterSetSizeOut: &size,
                    parameterSetCountOut: nil, nalUnitHeaderLengthOut: nil) == noErr, let pointer else { return nil }
                out.append(startCode)
                out.append(pointer, count: size)
            }
        }
        var offset = 0
        let prefix = Int(lengthSize)
        while offset + prefix <= total {
            let size = avcc[offset..<offset + prefix].reduce(0) { $0 << 8 | Int($1) }
            offset += prefix
            guard size > 0, offset + size <= total else { return nil }
            out.append(startCode)
            out.append(avcc[offset..<offset + size])
            offset += size
        }
        return out
    }
}

/// stdin commands: a "k" byte, or "b<kbps>\n". A read may split a command.
/// Only the stdin readability handler touches it.
final class StdinCommands: @unchecked Sendable {
    private var kbps: Int?

    func consume(_ bytes: Data, writer: H264Writer) {
        for byte in bytes {
            switch byte {
            case UInt8(ascii: "k"): writer.requestKeyframe()
            case UInt8(ascii: "b"): kbps = 0
            case UInt8(ascii: "0")...UInt8(ascii: "9"):
                if let value = kbps, value < 1_000_000 { kbps = value * 10 + Int(byte - UInt8(ascii: "0")) }
            case UInt8(ascii: "\n"):
                if let value = kbps { writer.setBitrate(kbps: value) }
                kbps = nil
            default: kbps = nil
            }
        }
    }
}

final class FrameWriter: NSObject, SCStreamOutput {
    let quality: CGFloat
    var wroteDisplayInfo = false

    init(quality: CGFloat) { self.quality = quality }

    func stream(_ stream: SCStream, didOutputSampleBuffer sampleBuffer: CMSampleBuffer, of type: SCStreamOutputType) {
        guard type == .screen,
              let pixelBuffer = CMSampleBufferGetImageBuffer(sampleBuffer) else { return }
        let ciImage = CIImage(cvPixelBuffer: pixelBuffer)
        let rep = NSBitmapImageRep(ciImage: ciImage)
        guard let jpeg = rep.representation(using: .jpeg, properties: [.compressionFactor: quality]) else { return }
        if !wroteDisplayInfo {
            wroteDisplayInfo = true
            status(["type": "display", "width": rep.pixelsWide, "height": rep.pixelsHigh])
        }
        writePrefixed(jpeg)
    }
}

let semaphore = DispatchSemaphore(value: 0)

// Strong globals: SCStream does not retain its outputs, and a stopped/dead
// stream fails silently (zero frames) — keep both alive for process lifetime.
var gStream: SCStream?
var gWriter: FrameWriter?
var gH264: H264Writer?

Task {
    do {
        let content = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: false)
        guard let display = content.displays.first else {
            status(["type": "error", "error": "no-display-found"])
            exit(4)
        }
        let filter = SCContentFilter(display: display, excludingWindows: [])
        let sc = SCStreamConfiguration()
        if cfg.codec == "h264" {
            let size = H264Writer.size(points: CGSize(width: display.width, height: display.height),
                                       pixelsPerPoint: CGFloat(filter.pointPixelScale), scale: cfg.scale)
            sc.width = size.width
            sc.height = size.height
        } else {
            sc.width = Int(CGFloat(display.width) * cfg.scale)
            sc.height = Int(CGFloat(display.height) * cfg.scale)
        }
        sc.minimumFrameInterval = CMTime(value: 1, timescale: CMTimeScale(cfg.fps))
        sc.pixelFormat = kCVPixelFormatType_32BGRA
        sc.showsCursor = true
        // H.264: one buffer stays with the writer (still screens), three may be
        // in the encoder, and capture needs some of its own.
        sc.queueDepth = cfg.codec == "h264" ? 6 : 3

        let stream = SCStream(filter: filter, configuration: sc, delegate: nil)
        if cfg.codec == "h264" {
            guard let writer = H264Writer(width: sc.width, height: sc.height, fps: cfg.fps) else {
                status(["type": "error", "error": "h264-encoder-unavailable"])
                exit(5)
            }
            try stream.addStreamOutput(writer, type: .screen, sampleHandlerQueue: writer.queue)
            gH264 = writer
            let commands = StdinCommands()
            FileHandle.standardInput.readabilityHandler = { handle in
                let bytes = handle.availableData
                if bytes.isEmpty { handle.readabilityHandler = nil; return }
                commands.consume(bytes, writer: writer)
            }
        } else {
            let writer = FrameWriter(quality: cfg.quality)
            try stream.addStreamOutput(writer, type: .screen, sampleHandlerQueue: DispatchQueue(label: "sc_capture.frames"))
            gWriter = writer
        }
        gStream = stream
        try await stream.startCapture()
        status(["type": "started", "fps": cfg.fps, "scale": Double(cfg.scale),
                "codec": cfg.codec, "captureWidth": sc.width, "captureHeight": sc.height])
    } catch {
        status(["type": "error", "error": String(describing: error)])
        exit(5)
    }
    semaphore.signal()
}

semaphore.wait()
RunLoop.main.run()
