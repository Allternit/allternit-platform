import CoreGraphics
import CoreImage
import Foundation
import ImageIO
import UIKit
import UniformTypeIdentifiers

/// Whether wallpaper photos are copied to the account (Eoj has not decided).
/// false: photos stay on the device they were added on, nothing is uploaded,
/// downloaded or deleted on the account, and the rest of the look still syncs.
let lookPhotosSync = true

struct LookPhotoError: LocalizedError, Equatable {
    let message: String
    var errorDescription: String? { message }
}

/// A picked photo made small enough to store.
struct PreparedLookPhoto: Sendable {
    let jpeg: Data
    let w: Int
    let h: Int
    let tone: LookTone
}

enum LookPhotoPrep {
    /// Resizes to the photo limits as a new sRGB JPEG. Only the pixels are
    /// written, so location and camera data are left behind. Call off the main actor.
    static func prepare(_ data: Data) throws -> PreparedLookPhoto {
        let unreadable = LookPhotoError(message: "This photo could not be opened. Try a JPEG or PNG.")
        guard let source = CGImageSourceCreateWithData(data as CFData, nil),
              let full = decode(source, edge: LookLimits.photoEdge),
              let small = draw(full, 48, 30) else { throw unreadable }
        let tone = LookTone(pixels(small))
        var edge = LookLimits.photoEdge
        while edge >= 640 {
            let scale = min(1, Double(edge) / Double(max(full.width, full.height)))
            let w = max(1, Int((Double(full.width) * scale).rounded()))
            let h = max(1, Int((Double(full.height) * scale).rounded()))
            guard let image = draw(full, w, h)?.makeImage() else { throw unreadable }
            for quality in [0.88, 0.78, 0.66] {
                if let jpeg = encode(image, quality), jpeg.count <= LookLimits.photoBytes {
                    return PreparedLookPhoto(jpeg: jpeg, w: w, h: h, tone: tone)
                }
            }
            edge = Int((Double(edge) * 0.75).rounded())
        }
        throw LookPhotoError(message: "This photo could not be made small enough. Try another one.")
    }

    /// Upright, at most `edge` on the long side.
    private static func decode(_ source: CGImageSource, edge: Int) -> CGImage? {
        let options: [CFString: Any] = [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceShouldCacheImmediately: true,
            kCGImageSourceThumbnailMaxPixelSize: edge,
        ]
        return CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary)
    }

    /// The image on white (JPEG has no transparency), 4 bytes a pixel.
    private static func draw(_ image: CGImage, _ w: Int, _ h: Int) -> CGContext? {
        guard let space = CGColorSpace(name: CGColorSpace.sRGB),
              let context = CGContext(data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w * 4, space: space,
                                      bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue) else { return nil }
        let rect = CGRect(x: 0, y: 0, width: w, height: h)
        context.setFillColor(red: 1, green: 1, blue: 1, alpha: 1)
        context.fill(rect)
        context.interpolationQuality = .high
        context.draw(image, in: rect)
        return context
    }

    private static func pixels(_ context: CGContext) -> [LookRGB] {
        guard let base = context.data else { return [] }
        let count = context.width * context.height
        let bytes = base.bindMemory(to: UInt8.self, capacity: count * 4)
        return (0..<count).map { LookRGB(Double(bytes[$0 * 4]), Double(bytes[$0 * 4 + 1]), Double(bytes[$0 * 4 + 2])) }
    }

    private static func encode(_ image: CGImage, _ quality: Double) -> Data? {
        let out = NSMutableData()
        guard let destination = CGImageDestinationCreateWithData(out as CFMutableData, UTType.jpeg.identifier as CFString, 1, nil) else { return nil }
        CGImageDestinationAddImage(destination, image, [kCGImageDestinationLossyCompressionQuality: quality] as CFDictionary)
        return CGImageDestinationFinalize(destination) ? out as Data : nil
    }
}

/// The local photo copies: `LookPhotos/<owner>/<id>.jpg`. The owner is part of
/// the path and is always asked for, so a photo can never show in another
/// account even if clearing it failed.
struct LookPhotoFiles: Sendable {
    let root: URL

    static let standard = LookPhotoFiles(
        root: FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
            .appendingPathComponent("LookPhotos", isDirectory: true))

    private func folder(_ owner: String?) -> URL {
        // Hex, so an id can never name another folder.
        let name = owner.map { "u-" + $0.utf8.map { String(format: "%02x", $0) }.joined() } ?? "device"
        return root.appendingPathComponent(name, isDirectory: true)
    }

    /// nil for an id that is not a plain name (ids also arrive from the account).
    private func file(_ owner: String?, _ id: String) -> URL? {
        func plain(_ c: UInt8) -> Bool {
            (48...57).contains(c) || (65...90).contains(c) || (97...122).contains(c) || c == 45 || c == 95
        }
        guard !id.isEmpty, id.utf8.count <= 128, id.utf8.allSatisfy(plain) else { return nil }
        return folder(owner).appendingPathComponent(id + ".jpg")
    }

    func put(_ data: Data, owner: String?, id: String) throws {
        guard let url = file(owner, id) else { throw CocoaError(.fileWriteInvalidFileName) }
        try FileManager.default.createDirectory(at: folder(owner), withIntermediateDirectories: true)
        try data.write(to: url, options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
    }

    func get(owner: String?, id: String) -> Data? { file(owner, id).flatMap { try? Data(contentsOf: $0) } }

    func delete(owner: String?, ids: [String]) {
        for id in ids { if let url = file(owner, id) { try? FileManager.default.removeItem(at: url) } }
    }

    /// Gives a photo the id the account stored it under.
    func rename(owner: String?, from: String, to: String) {
        guard let a = file(owner, from), let b = file(owner, to) else { return }
        try? FileManager.default.removeItem(at: b)
        try? FileManager.default.moveItem(at: a, to: b)
    }

    /// Keeps only this owner's photos. With `adopt`, photos added while signed
    /// out become the owner's first.
    func keepOnly(owner: String?, adopt: Bool) {
        let files = FileManager.default
        if adopt, owner != nil, files.fileExists(atPath: folder(nil).path) {
            try? files.removeItem(at: folder(owner))
            try? files.moveItem(at: folder(nil), to: folder(owner))
        }
        let keep = folder(owner).lastPathComponent
        for name in (try? files.contentsOfDirectory(atPath: root.path)) ?? [] where name != keep {
            try? files.removeItem(at: root.appendingPathComponent(name))
        }
    }

    func clear() { try? FileManager.default.removeItem(at: root) }
}

/// Decodes and blurs a wallpaper once, off the main actor, so nothing is
/// blurred again on every frame.
actor LookPhotoRenderer {
    static let shared = LookPhotoRenderer()
    private let context = CIContext(options: [.cacheIntermediates: false])

    /// `blur` is 0–100; 100 is a 40-point blur at `size`, as on the web.
    func render(_ data: Data, size: CGSize, scale: Double, blur: Double) -> UIImage? {
        guard size.width > 0, size.height > 0, let source = CGImageSourceCreateWithData(data as CFData, nil),
              let info = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any],
              let w = info[kCGImagePropertyPixelWidth] as? Double, let h = info[kCGImagePropertyPixelHeight] as? Double,
              w > 0, h > 0 else { return nil }
        // Photo pixels shown per point once it fills the screen.
        let fill = 1 / max(Double(size.width) / w, Double(size.height) / h)
        var ratio = min(1, scale / fill)
        let sigma = blur * 0.4 * fill
        // A blurred photo has no fine detail: a small copy looks the same.
        if sigma * ratio > 6 { ratio = 6 / sigma }
        let edge = min(max(w, h), max(320, max(w, h) * ratio)).rounded()
        let options: [CFString: Any] = [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceShouldCacheImmediately: true,
            kCGImageSourceThumbnailMaxPixelSize: Int(edge),
        ]
        guard let image = CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary) else { return nil }
        let radius = sigma * edge / max(w, h)
        guard radius >= 0.3 else { return UIImage(cgImage: image) }
        let input = CIImage(cgImage: image)
        let output = input.clampedToExtent().applyingGaussianBlur(sigma: radius).cropped(to: input.extent)
        return context.createCGImage(output, from: input.extent).map { UIImage(cgImage: $0) }
    }
}
